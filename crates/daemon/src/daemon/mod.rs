pub(crate) mod accounts;
pub mod admission;
pub(crate) mod book;
pub(crate) mod cast;
pub(crate) mod ctx;
pub(crate) mod db;
mod detector;
pub(crate) mod downloads;
pub(crate) mod engine_port;
pub mod fake;
pub mod files;
pub(crate) mod gate;
pub(crate) mod history;
pub(crate) mod http;
pub(crate) mod indexers;
pub(crate) mod libtorrent;
pub(crate) mod magnet;
pub(crate) mod media;
pub(crate) mod metainfo;
pub(crate) mod metrics;
pub(crate) mod names;
pub(crate) mod owner;
pub(crate) mod playing;
pub(crate) mod prowlarr;
pub mod resolve;
pub(crate) mod resources;
pub(crate) mod search_port;
pub(crate) mod segment_port;
pub(crate) mod server;
pub(crate) mod shelf;
pub(crate) mod store;
pub(crate) mod subtitle_port;
pub(crate) mod switch;
pub(crate) mod titles;
pub(crate) mod web;

#[cfg(test)]
mod tests;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use torrential_core::protocol::WRITES_STOP_WITHIN;
use torrential_core::{Error, ErrorCode, Preferences};

use crate::config::Config;
use crate::disk::Disk;
use crate::env::{Env, TestHooks, hooks};
use crate::fsutil;
use crate::log::{log, persist};
use crate::paths::{self, Paths};
use crate::service;
use crate::wire::Access;
use ctx::{Ctx, OwnerHandle};
use db::Db;
use detector::Detector;
use engine_port::Engine;
pub use libtorrent::saved_listen_port;
use libtorrent::{Libtorrent, Network};
use metainfo::ParseTorrent;
use owner::{Ended, Owner, OwnerConfig};
use search_port::SearchPort;
use store::Store;

const SAVE_RESUME_EVERY: Duration = Duration::from_secs(5 * 60);
/// Longer than libtorrent's 15-minute DHT announce, so a new source gets a round of discovery.
const STALL_AFTER: Duration = Duration::from_secs(20 * 60);
pub const MAX_ACTIVE: usize = 3;

/// A future the daemon's ports return, boxed so a trait object can name it.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub struct Ports {
    pub engine: Box<dyn Engine>,
    /// Looks up web seeds for the torrents the engine downloads.
    pub web_seeds: torrential_search::WebSeeds,
    pub parse: ParseTorrent,
    pub search: Arc<dyn SearchPort>,
    pub disk: Box<dyn Disk>,
    pub machine: Arc<Detector>,
    /// The preferences in config.yaml now.
    pub preferences: Arc<dyn Fn() -> Preferences + Send + Sync>,
    /// ffmpeg and ffprobe, installed or fetched.
    pub ffmpeg: crate::ffmpeg::fetch::Ffmpeg,
    pub subtitles: Arc<dyn subtitle_port::SubtitlePort>,
    pub segments: Arc<dyn segment_port::SegmentPort>,
    pub catalog: Arc<dyn titles::catalog_port::CatalogPort>,
    /// Where searches for TVs go.
    pub tvs: cast::Find,
    /// config.yaml's indexers, which the engine checks and changes.
    pub indexers: indexers::Indexers,
    /// The trackers Prowlarr sends, which search uses after the indexers.
    pub prowlarr: prowlarr::Prowlarr,
}

impl Ports {
    fn from_env(env: &Env, paths: &Paths, settings: &Config, prowlarr: prowlarr::Prowlarr) -> Result<Self, Error> {
        let (config, search) = (paths.clone(), env.clone());
        let preferences: Arc<dyn Fn() -> Preferences + Send + Sync> = Arc::new(move || {
            let read = crate::config::preferences(&config);
            read.inspect_err(|e| log(&format!("using the default preferences, for {}", e.message))).unwrap_or_default()
        });
        let installed = Arc::new(move || crate::ffmpeg::Tools::find(&search));
        let fetch = crate::ffmpeg::fetch::Fetch::from_env(env, settings.ffmpeg.fetch);
        let ffmpeg = crate::ffmpeg::fetch::Ffmpeg::new(installed, crate::ffmpeg::fetch::root(&paths.state), fetch);
        let test = env.test();
        // The fake engine's subtitles and catalog are made up too, unless a test asks for the real ones.
        let fake = |real: &str| test.is_some_and(|test| test.fake_engine() && !test.live(real));
        let subtitles: Arc<dyn subtitle_port::SubtitlePort> = if fake(hooks::SUBTITLES) {
            Arc::new(subtitle_port::Fake::default())
        } else {
            Arc::new(torrential_search::subtitles::Online::new(&settings.subtitles)?)
        };
        let segments: Arc<dyn segment_port::SegmentPort> = match settings.segments {
            crate::config::SegmentSource::None => Arc::new(segment_port::Off),
            _ if fake(hooks::SEGMENTS) => Arc::new(segment_port::Fake::default()),
            crate::config::SegmentSource::Introdb => {
                Arc::new(torrential_search::segments::IntroDb::new(torrential_search::segments::INTRODB)?)
            }
        };
        let catalog: Arc<dyn titles::catalog_port::CatalogPort> = if fake(hooks::CATALOG) {
            Arc::new(titles::catalog_port::Fake::default())
        } else {
            let config = torrential_search::catalog::CatalogConfig {
                cache_dir: Some(paths.cache.join("catalog")),
                ..settings.catalog.clone()
            };
            Arc::new(titles::catalog_port::Live::new(&config)?)
        };
        let indexers = indexers::Indexers::new(paths.clone(), env.clone())?;
        let tvs = match test.map(|test| test.ssdp()).transpose()?.flatten() {
            Some(address) => cast::Find::At(address),
            None => cast::Find::Multicast,
        };
        if let Some(test) = test.filter(TestHooks::fake_engine) {
            let swarm = fake::fixture::swarm(test.fake_rate());
            // Torrents no peer sends a piece of, so a title play moves past them.
            for id in test.dead() {
                swarm.withhold(id, u32::MAX);
            }
            return Ok(Self {
                engine: Box::new(fake::Engine::new(swarm)),
                // The fake engine's torrents list no web seeds, so nothing is looked up.
                web_seeds: torrential_search::WebSeeds::new(&torrential_search::SearchConfig::default())?,
                parse: fake::parse,
                search: Arc::new(fake::fixture::search(torrential_core::time::now())),
                disk: Box::new(crate::disk::RoomyDisk),
                machine: Detector::start(env, settings.downloads_dir(paths), Arc::new(crate::disk::RoomyDisk)),
                preferences,
                ffmpeg,
                subtitles,
                segments,
                catalog,
                tvs,
                indexers,
                prowlarr,
            });
        }
        let network = match test.map(|test| test.loopback_peers()).transpose()?.flatten() {
            Some(peers) => Network::Loopback { peers },
            None => Network::Public,
        };
        let roomy = test.is_some_and(|test| test.roomy_disk());
        let disk = || -> Box<dyn Disk> {
            if roomy { Box::new(crate::disk::RoomyDisk) } else { Box::new(crate::disk::RealDisk) }
        };
        let search = torrential_search::SearchConfig {
            cache_dir: Some(paths.cache.join("search")),
            ..prowlarr.searched(&settings.search)?
        };
        let search = torrential_search::Search::new(&search, torrential_search::ResultCache::new())?;
        // The engine's web-seed lookups share the search's, so servers asked for with a `.torrent` are not asked again.
        let web_seeds = search.web_seeds();
        let search: Arc<dyn SearchPort> = Arc::new(search);
        let upload = match &settings.seeding {
            None => torrential_engine::UploadPolicy::Off,
            Some(seeding) => match seeding.upload_limit {
                Some(rate) => torrential_engine::UploadPolicy::Capped(rate),
                None => torrential_engine::UploadPolicy::Normal,
            },
        };
        Ok(Self {
            engine: Box::new(Libtorrent::start(
                &paths.state,
                network,
                settings.torrent_interface.clone(),
                settings.torrent_port.map(std::num::NonZeroU16::get),
                upload,
            )?),
            web_seeds,
            search,
            parse: libtorrent::parse,
            disk: disk(),
            machine: Detector::start(env, settings.downloads_dir(paths), Arc::from(disk())),
            preferences,
            ffmpeg,
            subtitles,
            segments,
            catalog,
            tvs,
            indexers,
            prowlarr,
        })
    }
}

/// How long a play no one streams keeps downloading: what config.yaml says, else the default. A
/// test engine may ask for less.
fn plays_idle(test: Option<TestHooks>, configured: Option<Duration>) -> Duration {
    test.and_then(|test| test.duration(hooks::PLAYS_IDLE)).or(configured).unwrap_or(owner::plays::IDLE_AFTER)
}

/// Where the files of a download in a folder the person chose go when they delete them. A test
/// engine never uses the person's Trash: `TRASH` names its own, or it keeps one beside its state.
fn trash(env: &Env, paths: &Paths) -> owner::trash::Trash {
    if let Some(test) = env.test() {
        let dir = test.path(hooks::TRASH).map_or_else(|| paths.state.join("trash"), Path::to_path_buf);
        return owner::trash::Trash::At(dir);
    }
    let home = || env.home().unwrap_or(Path::new("/")).join(".local/share");
    owner::trash::Trash::system(&env.var("XDG_DATA_HOME").map_or_else(home, PathBuf::from))
}

pub struct Running {
    pub ctx: Arc<Ctx>,
    pub owner: tokio::task::JoinHandle<Ended>,
    pub engine: std::thread::JoinHandle<()>,
    pub http: tokio::task::JoinHandle<()>,
    pub(crate) metrics: Option<metrics::Tasks>,
}

/// Where the engine listens: the first of `ports` that is free, else any. It writes the port it
/// takes and the token of this user's torrential to `access` before it answers anything there.
pub struct Listen<'a> {
    pub ports: &'a [u16],
    pub access: &'a Path,
    /// How devices outside the home reach the engine, from config.yaml.
    pub exposure: crate::config::Exposure,
    /// What the web app hears from the first request, such as the update that started this engine.
    pub news: Option<switch::News>,
    pub branding: crate::config::Branding,
    pub telemetry: crate::config::Telemetry,
    /// Whether TV discovery and casting are enabled.
    pub cast_enabled: bool,
    pub turnstile: Option<crate::env::Turnstile>,
    pub turnstile_appearance: crate::config::Appearance,
    /// How long a connection may take to send a whole request; tests shorten it.
    pub request_wait: Option<Duration>,
    /// Where the internal Prometheus endpoint listens, or `None` when it is off.
    pub metrics: Option<std::net::SocketAddr>,
}

pub fn start(
    runtime: &tokio::runtime::Handle,
    db: &Db,
    ports: Ports,
    config: OwnerConfig,
    timing: titles::Timing,
    version: String,
    listen: Listen,
) -> Result<Running, Error> {
    let store = Store::open(db)?;
    ports.search.restore(store.results(torrential_core::time::now())?);
    let news = switch::Board::default();
    news.post(listen.news);
    let accounts = accounts::Accounts::open(db)?;
    let turnstile = listen
        .turnstile
        .map(|keys| accounts::turnstile::Checker::new(keys, listen.turnstile_appearance))
        .transpose()?;
    let gate = Arc::new(gate::Gate::open(listen.exposure, accounts.any()?)?);
    // Taken before the bind, so a change while the engine starts reaches the accept loop.
    let mut reach = gate.reach();
    let players = http::bind(listen.ports, *reach.borrow_and_update())
        .and_then(|listener| {
            listener.set_nonblocking(true)?;
            let _entered = runtime.enter();
            tokio::net::TcpListener::from_std(listener)
        })
        .map_err(|e| Error::internal(format!("cannot listen for players and the web app: {e}")))?;
    let http_port =
        players.local_addr().map_err(|e| Error::internal(format!("cannot read the player port: {e}")))?.port();
    let request_wait = listen.request_wait.unwrap_or(http::REQUEST_WAIT);
    Access { port: http_port, token: gate.local_token() }
        .write(listen.access)
        .map_err(|e| Error::new(ErrorCode::StateCorrupt, format!("cannot write {}: {e}", listen.access.display())))?;
    let shelf = Arc::new(shelf::Shelf::open(db)?);
    let history = history::History::open(db)?;
    let scans = media::scan::Scans::open(db)?;
    let timings = media::Timings::open(db)?;
    let watch_time = Arc::new(titles::watch_time::WatchTime::open(db, listen.telemetry)?);
    runtime.spawn(watch_time.clone().run());
    let play_log = Arc::new(titles::play_log::PlayLog::open(db, listen.telemetry)?);
    runtime.spawn(play_log.clone().run());
    runtime.spawn(accounts.wrong_passwords().run());
    let (events_tx, events) = mpsc::unbounded_channel();
    let (engine, thread) = engine_port::spawn(ports.engine, events_tx);
    ports.search.set_dht(engine.dht());
    let playing = playing::Playing::new();
    let locators = ports.search.locators();
    let upload_limit =
        config.seeding.as_ref().and_then(|seeding| seeding.upload_limit).map_or(0, |rate| u64::from(rate.get()));
    let owner = Owner::new(
        store,
        shelf.clone(),
        engine.clone(),
        ports.web_seeds,
        locators,
        ports.parse,
        Arc::from(ports.disk),
        playing.clone(),
        config,
    )?;
    let (commands_tx, commands) = mpsc::unbounded_channel();
    let task = runtime.spawn(owner.run(commands, events));
    let ctx = Arc::new_cyclic(|ctx| Ctx {
        owner: OwnerHandle(commands_tx),
        search: ports.search,
        machine: ports.machine,
        engine,
        parse: ports.parse,
        version,
        preferences: ports.preferences,
        http_port,
        request_wait,
        web: web::State::new(ports.subtitles, ports.segments),
        media: media::State::new(ports.ffmpeg, scans, timings),
        titles: titles::Titles::new(ports.catalog, shelf, watch_time, play_log, timing, ctx.clone()),
        playing,
        news,
        gate,
        accounts,
        turnstile,
        casts: cast::Casts::new(ctx.clone(), ports.tvs, listen.cast_enabled),
        indexers: ports.indexers,
        prowlarr: ports.prowlarr,
        branding: listen.branding,
        history,
    });
    ctx.titles.play_log.names_from(Arc::downgrade(&ctx));
    if ctx.prowlarr.on() {
        runtime.spawn(prowlarr::resolve_privacy(ctx.clone()));
    }
    let http = runtime.spawn(http::accept(ctx.clone(), players, reach));
    let metrics = metrics::spawn(runtime, listen.metrics);
    torrential_core::metrics::upload_limit(upload_limit);
    Ok(Running { ctx, owner: task, engine: thread, http, metrics })
}

/// Runs the engine until `torrential engine stop`, a signal, or, when `service` says launchd,
/// systemd or Task Scheduler started it, a switch to an installed update. `server` runs it as a
/// server whatever config.yaml says.
pub fn run(env: &Env, service: bool, http_port: Option<u16>, server: bool) -> u8 {
    let paths = match Paths::from_process(env) {
        Ok(paths) => paths,
        Err(e) => return fail_start(None, &e),
    };
    match serve(env, &paths, service, http_port, server) {
        Ok(Ended::Restart) if service => {
            service::start_next(env, &paths);
            service::RESTART
        }
        Ok(_) => 0,
        // The other engine serves this home, so launchd and systemd have nothing to start again.
        Err(Startup::AlreadyRunning(message)) => {
            log(&message);
            0
        }
        Err(Startup::Failed(e)) => fail_start(Some(&paths), &e),
    }
}

enum Startup {
    AlreadyRunning(String),
    Failed(Error),
}

impl From<Error> for Startup {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

fn fail_start(paths: Option<&Paths>, error: &Error) -> u8 {
    log(&format!("engine failed to start: {error}"));
    if let Some(paths) = paths {
        paths.record_startup_error(error);
    }
    crate::exit::code(error.code)
}

fn serve(env: &Env, paths: &Paths, service: bool, http_port: Option<u16>, server: bool) -> Result<Ended, Startup> {
    let mut settings = Config::load(paths, env)?;
    settings.exposure.server |= server;
    match &settings.seeding {
        Some(seeding) => {
            let total = match seeding.upload_limit {
                Some(rate) => {
                    format!("at most {} in total", torrential_core::units::format_rate(u64::from(rate.get())))
                }
                None => "with no total limit".to_string(),
            };
            let watching = match seeding.upload_limit_watching {
                Some(rate) => format!(
                    "seeds at most {} while someone watches",
                    torrential_core::units::format_rate(u64::from(rate.get()))
                ),
                None => "seeds not slowed while someone watches".to_string(),
            };
            log(&format!("seeding is on, uploading {total}; {watching}"));
            if seeding.upload_is_low() {
                log("seeding.upload_limit is low, so downloads may be slower while uploading");
            }
        }
        None => {
            if settings.seeding_off {
                log("seeding is off");
            }
        }
    }
    let turnstile = env.turnstile()?;
    let io = |what: &str, e: std::io::Error| Error::new(ErrorCode::StateCorrupt, format!("cannot {what}: {e}"));
    paths.make_state().map_err(|e| io(&format!("create {}", paths.state.display()), e))?;
    paths::check_state_filesystem(&paths.state)?;
    let _lock = match OwnerLock::acquire(&paths.lock())? {
        Some(lock) => lock,
        None => return Err(Startup::AlreadyRunning(format!("another engine owns {}", paths.state.display()))),
    };
    persist(&format!("remove {}", paths.startup_error().display()), fsutil::remove(&paths.startup_error()));
    #[cfg(windows)]
    if let Ok(exe) = env.installed() {
        crate::update::release::remove_set_aside(&exe);
    }
    prepare_runtime_dir(&paths.runtime)?;
    match service::add_at_start(env, paths) {
        Ok(Some(unit)) => log(&format!("added a login service at {}, so the engine starts at login", unit.display())),
        Ok(None) => {}
        Err(e) => log(&format!("cannot add a login service: {}", e.message)),
    }
    let test = env.test();
    let seed = test.is_some_and(|test| test.fake_engine()) && !paths.database().exists();
    let db = db::connect(&paths.database())?;
    let default_dir = settings.downloads_dir(paths);
    if seed {
        fake::fixture::seed(&mut Store::open(&db)?, &default_dir, torrential_core::time::now())?;
    }
    let asked = |hook| test.and_then(|test| test.duration(hook));
    let timing = match asked(hooks::TITLE_WAIT) {
        Some(wait) => titles::Timing {
            file_list: wait,
            first_bytes: wait,
            prefetch_at: settings.prefetch_next,
            up_next_before: settings.up_next_before.unwrap_or(titles::Timing::default().up_next_before),
            ..titles::Timing::default()
        },
        None => {
            let default = titles::Timing::default();
            titles::Timing {
                file_list: settings.file_list_wait.unwrap_or(default.file_list),
                first_bytes: settings.first_bytes_wait.unwrap_or(default.first_bytes),
                budget: settings.play_wait.unwrap_or(default.budget),
                second: settings.second_source_wait.unwrap_or(default.second),
                quality: settings.picked_quality_wait.unwrap_or(default.quality),
                tries: settings.tries.unwrap_or(default.tries),
                prefetch_at: settings.prefetch_next,
                up_next_before: settings.up_next_before.unwrap_or(default.up_next_before),
                freeze: settings.freeze_wait.unwrap_or(default.freeze),
                ..default
            }
        }
    };
    let pause = |hook| test.map_or(Duration::ZERO, |test| test.pause(hook));
    let config = OwnerConfig {
        default_dir,
        probe_dir: paths.cache.join("probes"),
        max_active: MAX_ACTIVE,
        save_resume_every: asked(hooks::SAVE_RESUME_EVERY).unwrap_or(SAVE_RESUME_EVERY),
        stall_after: asked(hooks::STALL_AFTER).unwrap_or(STALL_AFTER),
        writes_stop_within: WRITES_STOP_WITHIN,
        plays: owner::plays::Plays {
            root: paths.plays(),
            max: settings.plays_max.0,
            idle_after: plays_idle(test, settings.plays_idle_after),
            keep_saved: !settings.exposure.server,
            refuse_oversized: settings.exposure.server,
        },
        trash: trash(env, paths),
        deletion_pause: pause(hooks::DELETION_PAUSE),
        trash_pause: owner::deleter::TrashPause::sleep(pause(hooks::TRASH_PAUSE)),
        seeding: settings.seeding.clone(),
        seed_retry: owner::SEED_RETRY,
        stream_idle: owner::STREAM_IDLE,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::internal(format!("cannot start the async runtime: {e}")))?;
    let version = env.version();
    let ports =
        Ports::from_env(env, paths, &settings, prowlarr::Prowlarr::new(db.clone(), settings.prowlarr.as_ref()))?;
    let (engine, ended) = runtime.block_on(async {
        let wanted = http_port.or(test.and_then(|test| test.http_port())).unwrap_or(http::PORT);
        // Open pages reconnect to the address they loaded from, so the engine serves where it last did.
        let last = std::fs::read_to_string(paths.http_port()).ok().and_then(|text| text.trim().parse().ok());
        let http_ports: Vec<u16> = last.into_iter().chain([wanted]).collect();
        let access = paths.engine_token();
        let news = switch::opening(env, paths);
        let listen = Listen {
            ports: &http_ports,
            access: &access,
            exposure: settings.exposure.clone(),
            news,
            branding: settings.branding.clone(),
            telemetry: settings.telemetry,
            cast_enabled: settings.cast.enabled,
            turnstile,
            turnstile_appearance: settings.turnstile.appearance,
            request_wait: test.and_then(|test| test.duration(hooks::REQUEST_WAIT)),
            metrics: settings.metrics.listen,
        };
        let running = start(&tokio::runtime::Handle::current(), &db, ports, config, timing, version.clone(), listen)?;
        let (pid, players) = (std::process::id(), running.ctx.http_port);
        if last != Some(players) {
            let written = fsutil::write_atomic(&paths.http_port(), players.to_string().as_bytes());
            persist(&format!("write {}", paths.http_port().display()), written);
        }
        log(&format!("engine {version} started, pid {pid}, web app and players http://127.0.0.1:{players}"));
        if settings.exposure.server {
            log(&format!("engine {version} runs as a server, on the network on port {players}"));
        }
        persist(&format!("remove {}", paths.switching().display()), fsutil::remove(&paths.switching()));
        let signals = tokio::spawn(stop_on_signal(running.ctx.owner.clone()));
        let updates = tokio::spawn(switch::follow_updates(env.clone(), paths.clone(), running.ctx.clone(), service));
        let ended = running.owner.await.unwrap_or(Ended::Stopped);
        if let Err(error) = running.ctx.titles.watch_time.flush() {
            log(&format!("cannot keep watch time: {error}"));
        }
        if let Err(error) = running.ctx.titles.play_log.flush() {
            log(&format!("cannot keep the play log: {error}"));
        }
        if let Err(error) = running.ctx.accounts.wrong_passwords().flush() {
            log(&format!("cannot keep wrong passwords: {error}"));
        }
        // Before the port stops answering, so a stop that finds it refusing waits for the next engine.
        if ended == Ended::Restart && service {
            service::leave_switching(paths, torrential_core::time::now());
        }
        running.http.abort();
        if let Some(metrics) = &running.metrics {
            metrics.abort();
        }
        signals.abort();
        updates.abort();
        // An engine that stops for a newer version leaves its token file, so a client following it
        // finds a port that refuses for a moment instead of none, and waits for the next engine.
        if ended == Ended::Stopped {
            persist(&format!("remove {}", access.display()), fsutil::remove(&access));
        }
        Ok::<_, Error>((running.engine, ended))
    })?;
    drop(runtime);
    let _ = engine.join();
    log("engine stopped");
    Ok(ended)
}

async fn stop_on_signal(owner: OwnerHandle) {
    crate::process::asked_to_stop().await;
    log("stopping on a signal");
    let (reply, _) = tokio::sync::oneshot::channel();
    owner.tell(owner::Command::Shutdown { reply });
}

fn prepare_runtime_dir(dir: &Path) -> Result<(), Error> {
    let refuse =
        |why: String| Error::new(ErrorCode::DaemonUnavailable, why).with_hint("remove it, or set XDG_RUNTIME_DIR");
    std::fs::create_dir_all(dir).map_err(|e| refuse(format!("cannot create {}: {e}", dir.display())))?;
    let meta = dir.symlink_metadata().map_err(|e| refuse(format!("cannot inspect {}: {e}", dir.display())))?;
    if !meta.is_dir() {
        return Err(refuse(format!("{} is not a directory", dir.display())));
    }
    // On Windows the folder is under the person's local app data folder, which is theirs alone.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.uid() != paths::uid() {
            return Err(refuse(format!("{} is not a directory owned by you", dir.display())));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| refuse(format!("cannot protect {}: {e}", dir.display())))?;
    }
    Ok(())
}

/// The lock that makes one engine the owner of a state folder. The engine's process ID is in the
/// lock file on Unix. Windows lets no other process read a locked file, so there it is beside it.
pub struct OwnerLock {
    _file: File,
}

impl OwnerLock {
    pub fn acquire(path: &Path) -> Result<Option<Self>, Error> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options
            .open(path)
            .map_err(|e| Error::new(ErrorCode::StateCorrupt, format!("cannot open {}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(Error::new(ErrorCode::StateCorrupt, format!("cannot lock {}: {e}", path.display())));
            }
        }
        let pid = std::process::id();
        if cfg!(windows) {
            let _ = std::fs::write(pid_file(path), format!("{pid}\n"));
        } else {
            let _ = file.set_len(0).and_then(|()| writeln!(file, "{pid}"));
        }
        Ok(Some(Self { _file: file }))
    }

    /// The process that holds the lock at `path`, which wrote its ID, when one does.
    pub fn holder(path: &Path) -> Option<u32> {
        let file = File::open(path).ok()?;
        match file.try_lock_shared() {
            Err(std::fs::TryLockError::WouldBlock) => {}
            _ => return None,
        }
        let written = if cfg!(windows) { pid_file(path) } else { path.to_path_buf() };
        std::fs::read_to_string(written).ok()?.trim().parse().ok()
    }
}

/// Where the engine that holds the lock at `lock` writes its process ID on Windows.
fn pid_file(lock: &Path) -> PathBuf {
    lock.with_extension("pid")
}
