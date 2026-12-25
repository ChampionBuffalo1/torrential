//! Play on TV. The engine finds the TVs on the home network with SSDP, and plays a film, an
//! episode, or a torrent's video on one over UPnP AV: it mints a cast grant for the file, tells
//! the TV its URL, and asks the TV where it is every second while it plays, which goes to the
//! watch history. The grant is dropped once the cast ends, and the TV can fetch nothing more.

pub mod didl;
mod ssdp;
mod upnp;
mod xml;

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc, oneshot, watch};
use torrential_core::filetype::extension;
use torrential_core::metrics::{self, CastOperation, CastOutcome};
use torrential_core::text::sanitize;
use torrential_core::time::now;
use torrential_core::title::Span;
use torrential_core::{
    AttemptEvent, Cast, CastAction, CastRequest, CastState, Container, Error, ErrorCode, Player, Plays, Quality,
    ReleaseId, Resolution, Target, TitleLink, TorrentId, Tv, TvList, VideoRef, Viewer, Watched,
};

use super::accounts::UserId;
use super::ctx::Ctx;
use super::downloads;
use super::media;
use super::names::Names;
use super::owner::plays::Destination;
use super::owner::{Command, Lease, MetaTarget, StreamFile};
use super::playing::Open;
use super::titles;
use super::titles::attempt::{self, Outcome, PlayTitle, Played};
use super::titles::play_log;
use super::titles::watch_time::Watch;
use super::titles::watching::{Screen, Watching};
use crate::log::log;
pub use ssdp::Find;
use ssdp::Heard;
use torrential_core::protocol::METADATA_WAIT;
use torrential_core::title::title_name;
use torrential_core::watching::{SAVE_EVERY, WORTH_SAVING};
use upnp::{Failed, Renderer, Service};

/// A search this recent answers a request for the TVs without searching again.
const FRESH: Duration = Duration::from_secs(30);
/// A TV that misses this many searches in a row leaves the list.
const MISSES: u8 = 2;
/// How long a device description may take to arrive.
const DESCRIBE_WITHIN: Duration = Duration::from_secs(4);
/// How many devices a search describes at once.
const DESCRIBING: usize = 4;
const POLL: Duration = Duration::from_secs(1);
/// How often a cast asks the TV its volume, in polls.
const VOLUME_EVERY: u32 = 5;
/// How long a TV may take to start playing once it has the URL. The first bytes are in by then.
const START_WITHIN: Duration = Duration::from_secs(45);
/// A TV that answers nothing for this long has gone.
const LOST_AFTER: Duration = Duration::from_secs(15);
/// A TV that answers but does not say what it does for this long has stopped playing the cast.
const FAILING_FOR: Duration = Duration::from_secs(60);
/// How long an ended cast stays listed, so whoever started it can see how it ended.
const ENDED_KEPT: Duration = Duration::from_secs(60);
/// How long a TV may take to start playing a source the person switched to, before the source it
/// played goes back on. Its first bytes are in by then.
const SWITCH_WITHIN: Duration = Duration::from_secs(45);
/// How long a TV that says it stopped may still be about to start the source it was switched to.
const SWITCH_STOPPED_FOR: Duration = Duration::from_secs(8);
/// How long a TV plays a source it was switched to before the one it played is let go. A TV that
/// cannot decode a file may show a second of it.
const SWITCHED_AFTER: Duration = Duration::from_secs(5);
/// How long the engine waits to be reachable on the home network before it gives up on a cast.
const REACHABLE_WITHIN: Duration = Duration::from_secs(5);
/// Where the engine answers with its word, for anyone who asks.
pub const HELLO: &str = "/.well-known/torrential";
/// Tries at the seek that resumes a video, since some TVs refuse one while they start.
const RESUME_TRIES: u32 = 3;
/// How long a TV that took the seek that resumes a video may take to get there. Until then the
/// cast shows where it resumes.
const RESUME_WITHIN: Duration = Duration::from_secs(30);
/// How often a cast that plays steadily reports its state to the play log.
const BEAT_EVERY: Duration = Duration::from_secs(10);

/// The TVs on the home network, and a cast for each TV that plays one.
pub struct Casts {
    ctx: Weak<Ctx>,
    find: Find,
    enabled: bool,
    http: reqwest::Client,
    /// A random word the engine answers at `HELLO`, so a cast can tell this engine from another
    /// program on the same port.
    hello: String,
    state: Mutex<State>,
    /// Held while a search runs, so requests that arrive meanwhile take its answer.
    searching: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    /// By ID, so a device that copies a TV's UDN from another address is another TV.
    tvs: BTreeMap<String, Known>,
    searched: Option<Instant>,
    /// By the TV's ID.
    casts: BTreeMap<String, Entry>,
    /// How each file a cast grant serves goes to the TV, by the grant's path.
    served: HashMap<String, Dlna>,
    next: u64,
}

struct Known {
    renderer: Arc<Renderer>,
    location: String,
    missed: u8,
}

impl State {
    /// Takes in the renderers one search found. A TV that misses `MISSES` searches in a row
    /// leaves the list, unless a cast plays on it, and one that missed the last search leaves to
    /// keep the list to `ssdp::MOST`.
    fn found(&mut self, seen: Vec<Known>) {
        let seen: BTreeMap<String, Known> = seen.into_iter().map(|k| (k.renderer.tv.id.clone(), k)).collect();
        let State { tvs, casts, .. } = self;
        for (id, known) in tvs.iter_mut() {
            if !seen.contains_key(id) {
                known.missed = known.missed.saturating_add(1);
            }
        }
        tvs.retain(|id, known| known.missed < MISSES || casts.contains_key(id));
        tvs.extend(seen);
        let mut missing: Vec<String> = tvs
            .iter()
            .filter(|(id, known)| known.missed > 0 && !casts.contains_key(*id))
            .map(|(id, _)| id.clone())
            .collect();
        while tvs.len() > ssdp::MOST
            && let Some(id) = missing.pop()
        {
            tvs.remove(&id);
        }
        self.searched = Some(Instant::now());
    }

    /// The TVs by name.
    fn tvs(&self) -> Vec<Tv> {
        let mut tvs: Vec<Tv> = self.tvs.values().map(|known| known.renderer.tv.clone()).collect();
        tvs.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        tvs
    }
}

/// A cast, and the way to its task.
struct Entry {
    id: u64,
    view: watch::Receiver<Cast>,
    control: mpsc::UnboundedSender<Control>,
}

enum Control {
    Act(CastAction, oneshot::Sender<Result<Cast, Error>>),
    /// Find this source of the video, and play it from where the TV is once it starts. `None`
    /// stops looking and plays on.
    Switch(Option<ReleaseId>, oneshot::Sender<Result<Cast, Error>>),
    /// Another cast takes the TV: keep the position, and end without stopping the TV.
    Leave,
}

/// How a file a cast grant serves goes to the TV: its type in the TV's spelling, and the DLNA
/// headers TVs look for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Dlna {
    pub mime: String,
    /// The subtitle's URL, which Samsung TVs read from a header of the video's answer.
    caption: Option<String>,
    video: bool,
}

impl Dlna {
    pub fn headers(&self) -> String {
        let mut headers = if self.video {
            format!("transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {}\r\n", didl::FEATURES)
        } else {
            "transferMode.dlna.org: Interactive\r\n".to_string()
        };
        if let Some(caption) = &self.caption {
            headers.push_str(&format!("CaptionInfo.sec: {caption}\r\n"));
        }
        headers
    }
}

impl Casts {
    pub fn new(ctx: Weak<Ctx>, find: Find, enabled: bool) -> Self {
        // A redirect could lead anywhere, and a TV has no use for one.
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .expect("a plain HTTP client builds");
        let mut word = [0u8; 16];
        getrandom::fill(&mut word).expect("the system gives random bytes");
        let hello = word.iter().map(|b| format!("{b:02x}")).collect();
        Self { ctx, find, enabled, http, hello, state: Mutex::default(), searching: tokio::sync::Mutex::new(()) }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn hello(&self) -> &str {
        &self.hello
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The TVs and the casts as known now.
    pub fn list(&self) -> Result<TvList, Error> {
        if !self.enabled {
            return Err(disabled());
        }
        let state = self.state();
        let mut casts: Vec<Cast> = state.casts.values().map(|entry| entry.view.borrow().clone()).collect();
        casts.sort_by_key(|cast| cast.started_at);
        Ok(TvList { tvs: state.tvs(), casts })
    }

    /// The TVs and the casts, after a search of the home network unless one ran in the last 30
    /// seconds and `fresh` is false.
    pub async fn search(&self, fresh: bool) -> Result<TvList, Error> {
        if !self.enabled {
            return Err(disabled());
        }
        let before = self.state().searched;
        let _searching = self.searching.lock().await;
        let searched = self.state().searched;
        let recent = searched.is_some_and(|at| at.elapsed() < FRESH);
        if searched != before || (recent && !fresh) {
            return self.list();
        }
        let answers = ssdp::search(self.find, &Names::read().lan).await.ok();
        let search_failed = answers.is_none();
        let answers: Vec<ssdp::Heard> = answers.unwrap_or_default().into_iter().collect();
        let heard_any = !answers.is_empty();
        let known: HashMap<String, Arc<Renderer>> = {
            let state = self.state();
            state.tvs.values().map(|k| (k.location.clone(), k.renderer.clone())).collect()
        };
        let mut found = tokio::task::JoinSet::new();
        let describing = Arc::new(tokio::sync::Semaphore::new(DESCRIBING));
        for heard in answers {
            let (http, known) = (self.http.clone(), known.get(heard.location.as_str()).cloned());
            let describing = describing.clone();
            found.spawn(async move {
                let _turn = describing.acquire_owned().await;
                let renderer = match known {
                    Some(renderer) => Some(renderer),
                    None => renderer(&http, &heard).await.map(Arc::new),
                };
                renderer.map(|renderer| (heard.location.to_string(), renderer))
            });
        }
        let mut seen = Vec::new();
        while let Some(answer) = found.join_next().await {
            if let Ok(Some((location, renderer))) = answer {
                seen.push(Known { renderer, location, missed: 0 });
            }
        }
        let outcome = if search_failed || (heard_any && seen.is_empty()) {
            CastOutcome::Error
        } else if seen.is_empty() {
            CastOutcome::Empty
        } else {
            CastOutcome::Ok
        };
        metrics::cast_operation(CastOperation::Search, outcome);
        self.state().found(seen);
        self.list()
    }

    /// Starts a cast in place of any on the same TV, unless the engine is stopping for an update.
    /// Returns the cast as it changes, and the steps of finding a title's source.
    /// `user` keeps the place it plays from and to, and the download it plays.
    pub async fn start(
        &self,
        request: CastRequest,
        user: Option<UserId>,
    ) -> Result<(watch::Receiver<Cast>, broadcast::Receiver<AttemptEvent>), Error> {
        if !self.enabled {
            return Err(disabled());
        }
        let result = self.start_cast(request, user).await;
        metrics::cast_operation(CastOperation::Start, error_outcome(&result));
        result
    }

    async fn start_cast(
        &self,
        request: CastRequest,
        user: Option<UserId>,
    ) -> Result<(watch::Receiver<Cast>, broadcast::Receiver<AttemptEvent>), Error> {
        let ctx = self.ctx.upgrade().ok_or_else(|| Error::internal("the engine is stopping"))?;
        if request.start_at.is_some_and(|at| !at.is_finite() || at < 0.0) {
            return Err(Error::new(ErrorCode::Usage, "start_at is not a time in a video"));
        }
        let playing = ctx.playing.open()?;
        let tv = match self.choose(request.tv.as_deref()) {
            Err(error) if error.code == ErrorCode::NotFound => {
                self.search(true).await?;
                self.choose(request.tv.as_deref())?
            }
            chosen => chosen?,
        };
        // A title's name comes once its lookup answers, and a torrent's once its file is chosen.
        let (name, state) = match &request.target {
            Target::Title(video) => (video.to_string(), CastState::Finding),
            _ => ("the video".to_string(), CastState::Loading),
        };
        let cast = Cast {
            tv: tv.tv.id.clone(),
            tv_name: tv.tv.name.clone(),
            name,
            video: None,
            download: None,
            file: None,
            subtitle: None,
            state,
            position: None,
            duration: None,
            volume: None,
            started_at: now(),
            switching: None,
            switch_error: None,
        };
        let (view_tx, view) = watch::channel(cast);
        let (steps_tx, steps) = broadcast::channel(64);
        let (control_tx, control) = mpsc::unbounded_channel();
        let (id, before) = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            let entry = Entry { id, view: view.clone(), control: control_tx };
            let before = state.casts.insert(tv.tv.id.clone(), entry).map(|old| {
                let _ = old.control.send(Control::Leave);
                old.view
            });
            (id, before)
        };
        let run = Run { ctx, tv, view: view_tx, id, before, user };
        tokio::spawn(run.cast(request, control, steps_tx, playing));
        Ok((view, steps))
    }

    /// Asks the cast on the TV `tv` names, or the only cast playing, to pause, resume, seek, stop,
    /// or set the volume, and returns it after.
    pub async fn control(&self, tv: Option<&str>, action: CastAction) -> Result<Cast, Error> {
        if !self.enabled {
            return Err(disabled());
        }
        let result = self.message(tv, |reply| Control::Act(action, reply)).await;
        metrics::cast_operation(CastOperation::Control, error_outcome(&result));
        result
    }

    /// Switches the film or episode on the TV `tv` names, or the only cast playing, to `source`,
    /// from where it is. It plays on until the new source starts, and goes back on when the TV does
    /// not play the new one. `None` gives up a switch under way. `Cast::switching` and
    /// `Cast::switch_error` say how it goes.
    pub async fn switch(&self, tv: Option<&str>, source: Option<ReleaseId>) -> Result<Cast, Error> {
        if !self.enabled {
            return Err(disabled());
        }
        let result = self.message(tv, |reply| Control::Switch(source, reply)).await;
        metrics::cast_operation(CastOperation::Switch, error_outcome(&result));
        result
    }

    /// The TV with this ID.
    pub fn tv(&self, id: &str) -> Result<Tv, Error> {
        if !self.enabled {
            return Err(disabled());
        }
        self.choose(Some(id)).map(|renderer| renderer.tv.clone())
    }

    async fn message(
        &self,
        tv: Option<&str>,
        message: impl FnOnce(oneshot::Sender<Result<Cast, Error>>) -> Control,
    ) -> Result<Cast, Error> {
        let control = {
            let state = self.state();
            let live: Vec<&Entry> = state.casts.values().filter(|entry| !entry.view.borrow().ended()).collect();
            let chosen = match tv {
                None => match live.as_slice() {
                    [one] => *one,
                    [] => return Err(nothing_plays()),
                    many => {
                        let names: Vec<String> = many
                            .iter()
                            .map(|e| {
                                let cast = e.view.borrow();
                                at_address(&cast.tv_name, &cast.tv)
                            })
                            .collect();
                        return Err(Error::new(
                            ErrorCode::AmbiguousRef,
                            format!("casts play on {} TVs: {}", names.len(), names.join(", ")),
                        )
                        .with_hint("name the TV with --tv"));
                    }
                },
                Some(wanted) => {
                    let matching: Vec<&Entry> = live
                        .iter()
                        .copied()
                        .filter(|e| {
                            let cast = e.view.borrow();
                            names_tv(wanted, &cast.tv, &cast.tv_name)
                        })
                        .collect();
                    match matching.as_slice() {
                        [one] => *one,
                        [] => return Err(nothing_plays()),
                        _ => {
                            return Err(Error::new(
                                ErrorCode::AmbiguousRef,
                                format!("{wanted} names more than one TV"),
                            ));
                        }
                    }
                }
            };
            chosen.control.clone()
        };
        let (reply, answer) = oneshot::channel();
        control.send(message(reply)).map_err(|_| nothing_plays())?;
        answer.await.map_err(|_| nothing_plays())?
    }

    /// How the file a cast grant serves at `path` goes to the TV.
    pub fn served(&self, path: &str) -> Option<Dlna> {
        self.state().served.get(path).cloned()
    }

    /// The TV `wanted` names by its ID or a part of its name, or the only TV on the network.
    fn choose(&self, wanted: Option<&str>) -> Result<Arc<Renderer>, Error> {
        let state = self.state();
        let tvs: Vec<&Arc<Renderer>> = match wanted {
            Some(wanted) => {
                state.tvs.values().map(|k| &k.renderer).filter(|r| names_tv(wanted, &r.tv.id, &r.tv.name)).collect()
            }
            None => state.tvs.values().map(|k| &k.renderer).collect(),
        };
        match (tvs.as_slice(), wanted) {
            ([one], _) => Ok((*one).clone()),
            ([], None) => Err(Error::new(ErrorCode::NotFound, "no TV answered on the home network").with_hint(
                "check that the TV is on and on the same network as the computer running torrential, and that its DLNA or media sharing setting is on",
            )),
            ([], Some(wanted)) => Err(Error::new(ErrorCode::NotFound, format!("no TV named {wanted} answered"))
                .with_hint("run torrential tv to list the TVs on the network")
                .with_next("torrential tv")),
            (many, _) => {
                let names: Vec<String> = many.iter().map(|r| at_address(&r.tv.name, &r.tv.id)).collect();
                Err(Error::new(ErrorCode::AmbiguousRef, format!("{} TVs answered: {}", names.len(), names.join(", ")))
                    .with_hint("name one with --tv, by its address if they share a name"))
            }
        }
    }

    /// Takes an ended cast off the list, unless another has taken its TV since.
    fn forget(&self, tv: &str, id: u64) {
        let mut state = self.state();
        if state.casts.get(tv).is_some_and(|entry| entry.id == id) {
            state.casts.remove(tv);
        }
    }
}

pub fn disabled() -> Error {
    Error::new(ErrorCode::NotFound, "TV casting is disabled")
        .with_hint("set cast.enabled: true in config.yaml and restart torrential")
}

fn outcome_of_code(code: ErrorCode) -> CastOutcome {
    match code {
        ErrorCode::NotFound => CastOutcome::Empty,
        ErrorCode::FetchFailed => CastOutcome::Refused,
        ErrorCode::NetworkUnavailable => CastOutcome::Lost,
        _ => CastOutcome::Error,
    }
}

fn error_outcome<T>(result: &Result<T, Error>) -> CastOutcome {
    match result {
        Ok(_) => CastOutcome::Ok,
        Err(error) => outcome_of_code(error.code),
    }
}

fn failed_outcome<T>(result: &Result<T, Failed>) -> CastOutcome {
    match result {
        Ok(_) => CastOutcome::Ok,
        Err(Failed::Refused(..)) => CastOutcome::Refused,
        Err(Failed::Timeout(_)) => CastOutcome::Timeout,
        Err(Failed::Gone(_)) => CastOutcome::Lost,
    }
}

/// Waits until the TV plays the cast, and returns it then. A cast that fails first fails with why.
pub async fn playing(view: &mut watch::Receiver<Cast>) -> Result<Cast, Error> {
    let started = |cast: &Cast| matches!(cast.state, CastState::Playing | CastState::Paused | CastState::Ended { .. });
    let cast = view.wait_for(started).await.map_err(|_| Error::internal("the cast stopped without ending"))?.clone();
    match cast.state {
        CastState::Ended { error: Some(error) } => Err(error),
        _ => Ok(cast),
    }
}

fn nothing_plays() -> Error {
    Error::new(ErrorCode::NotFound, "no cast is playing").with_hint("start one with torrential tv play")
}

/// Whether `wanted` is the TV's ID or address, or a part of its name in any case.
fn names_tv(wanted: &str, id: &str, name: &str) -> bool {
    let wanted = wanted.trim();
    !wanted.is_empty()
        && (id == wanted || address(id) == wanted || name.to_lowercase().contains(&wanted.to_lowercase()))
}

/// The address in a TV's ID, which is its UDN and its address.
fn address(id: &str) -> &str {
    id.rsplit_once('@').map_or("", |(_, address)| address)
}

/// A TV's name with its address, which tells apart two TVs of the same name.
fn at_address(name: &str, id: &str) -> String {
    format!("{name} at {}", address(id))
}

/// The renderer that answered a search, with what its ConnectionManager says it plays. `None` for
/// a device that is not one, or does not answer.
async fn renderer(http: &reqwest::Client, heard: &Heard) -> Option<Renderer> {
    let answer = http.get(heard.location.clone()).timeout(DESCRIBE_WITHIN).send().await.ok()?;
    if !answer.status().is_success() {
        return None;
    }
    let description = upnp::describe(&upnp::read(answer).await.ok()??, &heard.location, heard.from)?;
    let sink = match &description.connection {
        Some(connection) => upnp::call(http, connection, "GetProtocolInfo", &[], &description.name)
            .await
            .ok()
            .and_then(|answer| xml::text(&answer, "Sink"))
            .map(|sink| upnp::sink(&sink))
            .unwrap_or_default(),
        None => Vec::new(),
    };
    Some(Renderer::new(description, heard.from.to_string(), sink))
}

/// Who a title play for `tv` ranks for. A TV says what it decodes but not its screen, and 1080p
/// plays well on any TV.
pub fn player(tv: &Tv) -> Player {
    Player::Device(Viewer { screen: Resolution::P1080, playback: tv.decodes, decoders: None })
}

struct Found {
    id: TorrentId,
    file: u32,
    /// Relative to the torrent's folder, sanitized.
    path: String,
    size: u64,
    name: String,
    video: Option<VideoRef>,
    release: Option<ReleaseId>,
    /// Seconds, or `None` for the top.
    start_at: Option<f64>,
    subtitle: Option<(u32, String)>,
}

/// How the TV's play of one source ended.
enum Left {
    /// The cast is over.
    Over,
    /// The person switched to this source.
    For(Box<Found>),
    /// The person gave up the switch to this source before the TV showed that it plays.
    Back,
}

/// The source a switch goes back to until the TV plays the new one. It counts as streamed until
/// then, so its download stays in the plays folder.
struct Before {
    found: Box<Found>,
    streaming: (StreamFile, Lease),
}

/// The source a switch looks for, until it starts.
type Finding = Pin<Box<dyn Future<Output = Result<Found, Error>> + Send>>;

struct Run {
    ctx: Arc<Ctx>,
    tv: Arc<Renderer>,
    view: watch::Sender<Cast>,
    id: u64,
    /// The cast this one took the TV from, which may still be sending it a video.
    before: Option<watch::Receiver<Cast>>,
    user: Option<UserId>,
}

impl Run {
    /// Finds the video and plays it on the TV. The cast counts as playing from its start to its
    /// end, through finding a source and any pause on the TV, so an update waits for it.
    async fn cast(
        self,
        request: CastRequest,
        mut control: mpsc::UnboundedReceiver<Control>,
        steps: broadcast::Sender<AttemptEvent>,
        playing: Open,
    ) {
        let found = tokio::select! {
            found = find(&self.ctx, &self.tv, &request, self.user.as_ref(), &steps, &self.view) => Some(found),
            () = until_stopped(&mut control) => None,
        };
        drop(steps);
        let error = match found {
            None => None,
            Some(Err(error)) => {
                metrics::cast_operation(CastOperation::Play, outcome_of_code(error.code));
                Some(error)
            }
            Some(Ok(found)) => {
                let played = self.play_all(found, &mut control).await;
                metrics::cast_operation(CastOperation::Play, error_outcome(&played));
                played.err()
            }
        };
        if let Some(error) = &error {
            log(&format!("the cast to {} ended: {error}", self.tv.tv.name));
        }
        // A cast that takes the TV from this one waits for this end, so it must mean the cast
        // before has ended too.
        if let Some(before) = self.before.clone() {
            ended(before).await;
        }
        drop(playing);
        self.view.send_modify(|cast| {
            cast.state = CastState::Ended { error };
            cast.switching = None;
        });
        drop(control);
        tokio::time::sleep(ENDED_KEPT).await;
        self.ctx.casts.forget(&self.tv.tv.id, self.id);
    }

    /// Plays `found` on the TV, and then each source the person switches to, until the cast ends. A
    /// source the TV does not play gives way to the one it played before.
    async fn play_all(&self, found: Found, control: &mut mpsc::UnboundedReceiver<Control>) -> Result<(), Error> {
        let mut found = Box::new(found);
        let mut before: Option<Before> = None;
        // The stream of the source gone back to, which never ends in between.
        let mut resumed = None;
        loop {
            self.view.send_modify(|cast| {
                cast.name = found.name.clone();
                cast.video = found.video.clone();
                cast.download = Some(found.id.to_hex());
                cast.file = Some(found.file);
                cast.subtitle = found.subtitle.as_ref().map(|(_, path)| path.clone());
                cast.state = CastState::Loading;
            });
            // A TV asks for the file a range at a time and holds nothing open while it pauses, so the
            // cast streams the file until it ends, which keeps its download in the plays folder.
            let (id, index) = (found.id, found.file);
            let streaming = match resumed.take() {
                Some(streaming) => Ok(streaming),
                None => self.ctx.owner.ask(|reply| Command::Stream { id, index, reply }).await,
            };
            let (streaming, played) = match streaming {
                Ok(streaming) => (Some(streaming), self.play(&found, &mut before, control).await),
                Err(error) => (None, Err(error)),
            };
            match played {
                Ok(Left::Over) => return Ok(()),
                Ok(Left::For(next)) => {
                    let left = std::mem::replace(&mut found, next);
                    found.start_at = self.place();
                    match &mut before {
                        // The TV never showed that it plays the source left, so the one before it
                        // stays the one to go back to.
                        Some(before) => {
                            before.found.start_at = self.place();
                            self.ctx.owner.tell(Command::LetGo { id: left.id, for_good: None });
                        }
                        None => {
                            before = streaming.map(|streaming| Before {
                                found: Box::new(Found { start_at: self.place(), ..*left }),
                                streaming,
                            });
                        }
                    }
                }
                Ok(Left::Back) => {
                    let Some(back) = before.take() else { return Ok(()) };
                    self.ctx.owner.tell(Command::LetGo { id: found.id, for_good: None });
                    found = Box::new(Found { start_at: self.place(), ..*back.found });
                    resumed = Some(back.streaming);
                }
                Err(error) => {
                    let Some(back) = before.take() else { return Err(error) };
                    log(&format!("{} goes back to the source before, for {error}", self.tv.tv.name));
                    self.ctx.owner.tell(Command::LetGo { id: found.id, for_good: None });
                    self.view.send_modify(|cast| {
                        cast.switching = None;
                        cast.switch_error = Some(error);
                    });
                    found = back.found;
                    resumed = Some(back.streaming);
                }
            }
        }
    }

    /// Where the cast is, for a source that takes over from another.
    fn place(&self) -> Option<f64> {
        self.view.borrow().position.filter(|at| *at >= 1.0)
    }

    /// Sends the file to the TV and follows it until the cast ends, or the person switches to
    /// another source. `before` is the source this one took over from, until the TV plays this one.
    async fn play(
        &self,
        found: &Found,
        before: &mut Option<Before>,
        control: &mut mpsc::UnboundedReceiver<Control>,
    ) -> Result<Left, Error> {
        let ctx = &self.ctx;
        if let Some(cast) = self.before.clone() {
            tokio::select! {
                () = ended(cast) => {}
                () = until_stopped(control) => return Ok(Left::Over),
            }
        }
        let tv = &self.tv.tv;
        let host = facing(&tv.address)?;
        let video = ctx.gate.grant(found.id, found.file, &found.path)?;
        let caption =
            found.subtitle.as_ref().map(|(index, path)| ctx.gate.grant(found.id, *index, path)).transpose()?;
        reachable(ctx, host).await?;
        let at = |path: &str| format!("http://{}{path}", std::net::SocketAddr::new(host, ctx.http_port));
        let url = at(video.path());
        let caption_url = caption.as_ref().map(|grant| at(grant.path()));
        let container = Container::of_path(&found.path).ok_or_else(|| refused(tv, &found.path))?;
        let mime = self.tv.mime(container).to_string();
        let mut served =
            vec![(video.path().to_string(), Dlna { mime: mime.clone(), caption: caption_url.clone(), video: true })];
        if let (Some(grant), Some((_, path))) = (&caption, &found.subtitle) {
            let kind = extension(path);
            served.push((grant.path().to_string(), Dlna { mime: format!("text/{kind}"), caption: None, video: false }));
        }
        let _serving = Serving::new(&ctx.casts, served);
        let _keeping = (found.video.as_ref().zip(self.user.as_ref()))
            .map(|(video, user)| Keeping::new(&ctx.titles.watching, user, video, self.id));
        let duration = media::probed(ctx, found.id, found.file).and_then(|media| media.duration);
        let film = found.video.as_ref().is_some_and(|video| video.episode.is_none());
        let kind = found.subtitle.as_ref().map(|(_, path)| extension(path));
        let metadata = didl::didl(&didl::Item {
            title: &found.name,
            url: &url,
            mime: &mime,
            size: found.size,
            duration,
            film,
            caption: caption_url.as_deref().zip(kind.as_deref()).map(|(url, kind)| didl::Caption { url, kind }),
        });
        self.send(&url, &metadata).await?;
        let result = self.follow(found, before, video.token(), duration, control).await;
        self.closed(found);
        result
    }

    /// Tells the TV to play `url`. A TV that refuses a new video while it plays one gets a Stop
    /// first. One that does not answer may still hold what it played before, which a Play would
    /// bring back, so the cast fails there.
    async fn send(&self, url: &str, metadata: &str) -> Result<(), Error> {
        let result = self.send_request(url, metadata).await;
        metrics::cast_operation(CastOperation::Send, failed_outcome(&result));
        result.map_err(Error::from)
    }

    async fn send_request(&self, url: &str, metadata: &str) -> Result<(), Failed> {
        let set = [("InstanceID", "0"), ("CurrentURI", url), ("CurrentURIMetaData", metadata)];
        match self.transport("SetAVTransportURI", &set).await {
            Ok(_) => {}
            Err(Failed::Refused(..)) => {
                let _ = self.transport("Stop", &[("InstanceID", "0")]).await;
                self.transport("SetAVTransportURI", &set).await?;
            }
            Err(gone @ (Failed::Gone(_) | Failed::Timeout(_))) => return Err(gone),
        }
        self.transport("Play", &[("InstanceID", "0"), ("Speed", "1")]).await?;
        Ok(())
    }

    /// Asks the TV where it is every second, keeps the position in the watch history, and carries
    /// out what the remote control asks, until the cast ends. A TV whose track no longer holds the
    /// grant's `token` plays something else now.
    async fn follow(
        &self,
        found: &Found,
        before: &mut Option<Before>,
        token: &str,
        known: Option<f64>,
        control: &mut mpsc::UnboundedReceiver<Control>,
    ) -> Result<Left, Error> {
        let tv = &self.tv.tv;
        let mut contact = Contact::new(Instant::now());
        let mut saved = Instant::now();
        let mut resume = found.start_at.map(Resume::new);
        let mut finding: Option<Finding> = None;
        // When the TV first played a source it was switched to, and since when it says it stopped.
        let (mut switched, mut stopped): (Option<Instant>, Option<Instant>) = (None, None);
        let mut polls = 0u32;
        let mut beaten: Option<(play_log::State, Instant)> = None;
        self.beat(found, &mut beaten);
        let mut tick = tokio::time::interval(POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                next = async { finding.as_mut().expect("only while one is looked for").await }, if finding.is_some() => {
                    finding = None;
                    match next {
                        Ok(next) if next.id == found.id && next.file == found.file => {
                            self.view.send_modify(|cast| cast.switching = None);
                        }
                        Ok(next) => {
                            self.save(found);
                            // The TV plays this source, so it is the one to go back to.
                            if contact.played
                                && let Some(left) = before.take()
                                && left.found.id != next.id
                            {
                                self.ctx.owner.tell(Command::LetGo { id: left.found.id, for_good: None });
                            }
                            return Ok(Left::For(Box::new(next)));
                        }
                        Err(error) => self.view.send_modify(|cast| {
                            cast.switching = None;
                            cast.switch_error = Some(error);
                        }),
                    }
                    continue;
                }
                message = control.recv() => {
                    let (action, reply) = match message {
                        Some(Control::Act(action, reply)) => (action, reply),
                        Some(Control::Switch(None, reply)) if finding.is_none() && before.is_some() => {
                            self.view.send_modify(|cast| cast.switching = None);
                            let _ = reply.send(Ok(self.view.borrow().clone()));
                            return Ok(Left::Back);
                        }
                        Some(Control::Switch(source, reply)) => {
                            let looking = source.map(|source| self.look_for(found, source)).transpose();
                            let _ = reply.send(looking.map(|looking| {
                                finding = looking;
                                self.view.send_modify(|cast| {
                                    cast.switching = source;
                                    cast.switch_error = None;
                                });
                                self.view.borrow().clone()
                            }));
                            continue;
                        }
                        Some(Control::Leave) | None => {
                            self.save(found);
                            return Ok(Left::Over);
                        }
                    };
                    let done = self.act(action).await;
                    if matches!(action, CastAction::Seek { .. }) && done.is_ok() {
                        resume = None;
                    }
                    if action == CastAction::Resume && done.is_ok() {
                        self.start(found);
                    }
                    let stop = action == CastAction::Stop;
                    if stop {
                        self.save(found);
                        self.let_go(found);
                        self.view.send_modify(|cast| cast.state = CastState::Ended { error: None });
                    } else if matches!(action, CastAction::Pause) && done.is_ok() {
                        self.save(found);
                    }
                    let _ = reply.send(done.map(|()| self.view.borrow().clone()));
                    if stop {
                        return Ok(Left::Over);
                    }
                    self.beat(found, &mut beaten);
                    continue;
                }
            }
            polls += 1;
            let polled = self.poll(polls % VOLUME_EVERY == 1).await;
            let now = Instant::now();
            contact.heard(now, &polled);
            if let Ok(polled) = polled
                && let Some(transport) = polled.transport
            {
                let elsewhere = polled.uri.as_deref().is_some_and(|uri| !uri.is_empty() && !uri.contains(token));
                match transport {
                    Transport::Playing | Transport::Paused if !elsewhere => {
                        contact.played = true;
                        stopped = None;
                        if before.is_some() && finding.is_none() {
                            self.view.send_modify(|cast| cast.switching = None);
                        }
                        if now.duration_since(*switched.get_or_insert(now)) >= SWITCHED_AFTER
                            && let Some(left) = before.take()
                        {
                            self.ctx.owner.tell(Command::LetGo { id: left.found.id, for_good: None });
                        }
                        let paused = transport == Transport::Paused;
                        if !paused && self.view.borrow().state == CastState::Paused {
                            self.start(found);
                        }
                        let duration = polled.duration.or(known);
                        resume = resume.filter(|resume| !resume.over(polled.position, now));
                        let position = resume.map(|resume| resume.at).or(polled.position);
                        self.view.send_modify(|cast| {
                            cast.state = if paused { CastState::Paused } else { CastState::Playing };
                            cast.position = position.or(cast.position);
                            cast.duration = duration;
                            cast.volume = polled.volume.or(cast.volume);
                        });
                        if !paused && let Some(Resume { at, seek: Seek::Due(tries) }) = resume {
                            resume = match self.seek(at).await {
                                Ok(()) => Some(Resume { at, seek: Seek::Taken(Instant::now()) }),
                                Err(_) if tries > 1 => Some(Resume { at, seek: Seek::Due(tries - 1) }),
                                Err(_) => None,
                            };
                        }
                    }
                    _ if contact.played && elsewhere => {
                        self.save(found);
                        return Ok(Left::Over);
                    }
                    Transport::Stopped if contact.played && before.is_none() => {
                        self.save(found);
                        return Ok(Left::Over);
                    }
                    Transport::Stopped
                        if before.is_some()
                            && (contact.played
                                || now.duration_since(*stopped.get_or_insert(now)) >= SWITCH_STOPPED_FOR) =>
                    {
                        return Err(unplayed(&tv.name));
                    }
                    _ => {}
                }
            }
            self.beat(found, &mut beaten);
            if before.is_some() && !contact.played && now.duration_since(contact.started) >= SWITCH_WITHIN {
                return Err(unplayed(&tv.name));
            }
            if let Some(error) = contact.lost(now, &tv.name) {
                self.save(found);
                return Err(error);
            }
            if saved.elapsed() >= SAVE_EVERY {
                self.save(found);
                saved = Instant::now();
            }
        }
    }

    /// Looks for `source` of the film or episode `found` is, while the TV plays on.
    fn look_for(&self, found: &Found, source: ReleaseId) -> Result<Finding, Error> {
        let Some(video) = found.video.clone() else {
            return Err(Error::new(ErrorCode::Usage, format!("{} is not a film or an episode", found.name)));
        };
        let (ctx, tv, user) = (self.ctx.clone(), self.tv.clone(), self.user.clone());
        Ok(Box::pin(async move {
            let picked = pick(&ctx, &tv, &video, Some(source), user.as_ref(), |_| {}).await?;
            describe(&ctx, picked, None).await
        }))
    }

    async fn act(&self, action: CastAction) -> Result<(), Error> {
        let tv = &self.tv.tv;
        match action {
            CastAction::Pause => {
                self.transport("Pause", &[("InstanceID", "0")]).await?;
                self.view.send_modify(|cast| cast.state = CastState::Paused);
            }
            CastAction::Resume => {
                self.transport("Play", &[("InstanceID", "0"), ("Speed", "1")]).await?;
                self.view.send_modify(|cast| cast.state = CastState::Playing);
            }
            CastAction::Seek { position } => {
                let duration = self.view.borrow().duration;
                if !position.is_finite() || position < 0.0 || duration.is_some_and(|d| position > d) {
                    return Err(Error::new(ErrorCode::Usage, format!("{position} is not a time in this video")));
                }
                self.seek(position).await?;
                self.view.send_modify(|cast| cast.position = Some(position));
            }
            CastAction::Stop => {
                // A TV that has gone has stopped too.
                if let Err(Failed::Refused(_, error)) = self.transport("Stop", &[("InstanceID", "0")]).await {
                    log(&format!("{} refused to stop: {error}", tv.name));
                }
            }
            CastAction::Volume { level } => {
                let Some(rendering) = &self.tv.rendering else {
                    return Err(Error::new(
                        ErrorCode::Usage,
                        format!("torrential cannot set the volume of {}", tv.name),
                    ));
                };
                let level = level.min(100);
                let desired = level.to_string();
                let args = [("InstanceID", "0"), ("Channel", "Master"), ("DesiredVolume", desired.as_str())];
                self.call(rendering, "SetVolume", &args).await?;
                self.view.send_modify(|cast| cast.volume = Some(level));
            }
        }
        Ok(())
    }

    /// Seeks by the time into the video, or by the absolute time on a TV that has only that.
    async fn seek(&self, position: f64) -> Result<(), Failed> {
        let result = self.seek_at(position).await;
        metrics::cast_operation(CastOperation::Seek, failed_outcome(&result));
        result
    }

    async fn seek_at(&self, position: f64) -> Result<(), Failed> {
        let target = upnp::clock(position);
        let seek = |unit| [("InstanceID", "0"), ("Unit", unit), ("Target", target.as_str())];
        match self.transport("Seek", &seek("REL_TIME")).await {
            Err(Failed::Refused(710, _)) => self.transport("Seek", &seek("ABS_TIME")).await.map(drop),
            done => done.map(drop),
        }
    }

    /// What the TV does, and where it is when it says. A TV that faults on where it is still
    /// says whether it plays.
    async fn poll(&self, volume: bool) -> Result<Polled, Failed> {
        let result = self.poll_tv(volume).await;
        metrics::cast_operation(CastOperation::Poll, failed_outcome(&result));
        result
    }

    async fn poll_tv(&self, volume: bool) -> Result<Polled, Failed> {
        let transport = self.transport("GetTransportInfo", &[("InstanceID", "0")]).await?;
        let position = self.transport("GetPositionInfo", &[("InstanceID", "0")]).await.unwrap_or_default();
        let volume = match (&self.tv.rendering, volume) {
            (Some(rendering), true) => {
                let args = [("InstanceID", "0"), ("Channel", "Master")];
                let answer = self.call(rendering, "GetVolume", &args).await.ok();
                answer.and_then(|answer| xml::text(&answer, "CurrentVolume")?.parse::<u8>().ok()).map(|v| v.min(100))
            }
            _ => None,
        };
        Ok(Polled::read(&transport, &position, volume))
    }

    async fn transport(&self, action: &str, args: &[(&str, &str)]) -> Result<String, Failed> {
        self.call(&self.tv.transport, action, args).await
    }

    async fn call(&self, service: &Service, action: &str, args: &[(&str, &str)]) -> Result<String, Failed> {
        upnp::call(&self.ctx.casts.http, service, action, args, &self.tv.tv.name).await
    }

    /// The TV resumed the video, so it keeps the place from now on.
    fn start(&self, found: &Found) {
        if let (Some(video), Some(user)) = (&found.video, &self.user) {
            self.ctx.titles.watching.start(user, &Screen::Cast(self.id), video);
        }
    }

    /// The cast stops before it answers, so another screen that plays the video keeps the place
    /// from its next save.
    fn let_go(&self, found: &Found) {
        if let (Some(video), Some(user)) = (&found.video, &self.user) {
            self.ctx.titles.watching.stop(user, &Screen::Cast(self.id), video);
        }
    }

    /// Tells the play log what the TV does and where it is, on each change of state and every 10 s.
    fn beat(&self, found: &Found, beaten: &mut Option<(play_log::State, Instant)>) {
        let (state, position, duration) = {
            let cast = self.view.borrow();
            let state = match cast.state {
                CastState::Playing => play_log::State::Playing,
                CastState::Paused => play_log::State::Paused,
                CastState::Finding | CastState::Loading => play_log::State::Buffering,
                CastState::Ended { .. } => play_log::State::Closed,
            };
            (state, cast.position.unwrap_or(0.0), cast.duration)
        };
        let now = Instant::now();
        let due =
            beaten.is_none_or(|(reported, at)| reported != state || now.saturating_duration_since(at) >= BEAT_EVERY);
        if !due {
            return;
        }
        self.tell(found, state, position, duration);
        *beaten = Some((state, now));
    }

    /// Tells the play log that the cast is over.
    fn closed(&self, found: &Found) {
        let (position, duration) = {
            let cast = self.view.borrow();
            (cast.position.unwrap_or(0.0), cast.duration)
        };
        self.tell(found, play_log::State::Closed, position, duration);
    }

    fn tell(&self, found: &Found, state: play_log::State, position: f64, duration: Option<f64>) {
        let Some(user) = &self.user else { return };
        let what = match &found.video {
            Some(video) => play_log::What::Title(video.clone()),
            None => play_log::What::Link(found.id),
        };
        let heard = play_log::Heard { what, state, position, duration };
        self.ctx.titles.play_log.hear(user, &Screen::Cast(self.id), Some(&self.tv.tv.name), heard);
    }

    /// Counts the TV's watch time, and keeps where it is in the watch history unless another
    /// screen started or resumed the video since.
    fn save(&self, found: &Found) {
        let cast = self.view.borrow().clone();
        let (Some(user), Some(position)) = (&self.user, cast.position) else { return };
        let watch = found.video.clone().map_or(Watch::Link(found.id), Watch::Title);
        let playing = cast.state == CastState::Playing;
        self.ctx.titles.watch_time.beat(user, &Screen::Cast(self.id), watch, position, playing);
        let (Some(video), Some(duration)) = (&found.video, cast.duration) else { return };
        let watched = Watched {
            video: video.clone(),
            position: position.min(duration),
            duration: Some(duration),
            release: found.release,
            at: now(),
        };
        if let Err(error) = self.ctx.titles.watching.save(user, &Screen::Cast(self.id), &watched) {
            log(&format!("cannot keep where {} stopped: {error}", found.name));
        }
        self.ctx.titles.prefetch.saved(user, &watched);
    }
}

/// Where a cast resumes the video, which it shows until the TV gets there, so the bar does not
/// show the top of the video while the TV starts there and seeks.
#[derive(Clone, Copy, Debug)]
struct Resume {
    /// Seconds.
    at: f64,
    seek: Seek,
}

#[derive(Clone, Copy, Debug)]
enum Seek {
    /// To send, with this many tries left.
    Due(u32),
    /// The TV took it at this time.
    Taken(Instant),
}

impl Resume {
    fn new(at: f64) -> Self {
        Self { at, seek: Seek::Due(RESUME_TRIES) }
    }

    /// Whether the TV, at `position` at `now`, is done resuming: it took the seek and got there, or
    /// it took it `RESUME_WITHIN` ago and is still not there. Before the seek, a TV that is there
    /// already says where it was in the source it played before.
    fn over(&self, position: Option<f64>, now: Instant) -> bool {
        let Seek::Taken(taken) = self.seek else { return false };
        position.is_some_and(|position| position >= self.at) || now.saturating_duration_since(taken) >= RESUME_WITHIN
    }
}

/// When a cast last heard from its TV, which says when it gives up on the TV.
#[derive(Clone, Copy, Debug)]
struct Contact {
    started: Instant,
    /// The last answer of any kind, a fault too.
    answered: Instant,
    /// The last poll that said what the TV does.
    said: Instant,
    /// Whether the TV has played the cast.
    played: bool,
}

impl Contact {
    fn new(now: Instant) -> Self {
        Self { started: now, answered: now, said: now, played: false }
    }

    /// Takes in one poll at `now`. A fault or an answer without a transport state is an answer,
    /// but it does not say what the TV does.
    fn heard(&mut self, now: Instant, polled: &Result<Polled, Failed>) {
        match polled {
            Ok(Polled { transport: Some(_), .. }) => (self.answered, self.said) = (now, now),
            Ok(_) | Err(Failed::Refused(..)) => self.answered = now,
            Err(Failed::Gone(_) | Failed::Timeout(_)) => {}
        }
    }

    /// Why the cast ends at `now`, if it does: the TV `tv` names has stopped answering, has failed
    /// every poll for a minute, or never started playing.
    fn lost(&self, now: Instant, tv: &str) -> Option<Error> {
        if now.saturating_duration_since(self.answered) >= LOST_AFTER {
            let error = Error::new(ErrorCode::NetworkUnavailable, format!("{tv} stopped answering"));
            return Some(error.with_hint("check that the TV is on, then press Play on TV again"));
        }
        if now.saturating_duration_since(self.said) >= FAILING_FOR {
            let error = Error::new(ErrorCode::FetchFailed, format!("{tv} stopped saying what it plays"));
            return Some(error.with_hint("check what the TV shows, then press Play on TV again"));
        }
        if !self.played && now.saturating_duration_since(self.started) >= START_WITHIN {
            let error = Error::new(ErrorCode::FetchFailed, format!("{tv} took the video but did not start playing it"));
            return Some(
                error.with_hint("check what the TV shows, and play it here if the TV says it cannot play the file"),
            );
        }
        None
    }
}

/// What a TV's AVTransport says it is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transport {
    Playing,
    Paused,
    /// Stopped, or holding nothing to play.
    Stopped,
    /// Loading, seeking, or a state torrential has no use for.
    Busy,
}

impl Transport {
    /// The state a TV says, or `None` for a state that UPnP AV does not name, or none at all.
    fn of(state: &str) -> Option<Self> {
        match state {
            "PLAYING" => Some(Self::Playing),
            "PAUSED_PLAYBACK" => Some(Self::Paused),
            "STOPPED" | "NO_MEDIA_PRESENT" => Some(Self::Stopped),
            "TRANSITIONING" | "PAUSED_RECORDING" | "RECORDING" => Some(Self::Busy),
            _ => None,
        }
    }
}

struct Polled {
    /// `None` when its answer said no state, which says nothing of what it does.
    transport: Option<Transport>,
    position: Option<f64>,
    duration: Option<f64>,
    uri: Option<String>,
    volume: Option<u8>,
}

impl Polled {
    /// Reads the answers to GetTransportInfo and GetPositionInfo.
    fn read(transport: &str, position: &str, volume: Option<u8>) -> Self {
        Polled {
            transport: Transport::of(&xml::text(transport, "CurrentTransportState").unwrap_or_default()),
            position: xml::text(position, "RelTime").and_then(|t| upnp::seconds(&t)),
            duration: xml::text(position, "TrackDuration").and_then(|t| upnp::seconds(&t)).filter(|d| *d > 0.0),
            uri: xml::text(position, "TrackURI"),
            volume,
        }
    }
}

/// Why a source the person switched to gives way to the one before.
fn unplayed(tv: &str) -> Error {
    Error::new(ErrorCode::FetchFailed, format!("{tv} took the new source but did not play it"))
        .with_hint("choose another source")
}

/// Returns once the cast `view` follows has ended, and can send its TV nothing more.
async fn ended(mut view: watch::Receiver<Cast>) {
    let _ = view.wait_for(Cast::ended).await;
}

/// Answers every action but a stop while a cast finds its source, and returns once it is stopped.
async fn until_stopped(control: &mut mpsc::UnboundedReceiver<Control>) {
    while let Some(message) = control.recv().await {
        match message {
            Control::Act(CastAction::Stop, reply) => {
                let _ = reply.send(Err(Error::new(ErrorCode::Interrupted, "the cast stopped before it started")));
                return;
            }
            Control::Act(_, reply) => {
                let _ = reply.send(Err(Error::new(ErrorCode::Usage, "the cast has not reached the TV yet")
                    .with_hint("wait until it plays, or stop it")));
            }
            Control::Switch(_, reply) => {
                let _ = reply.send(Err(Error::new(ErrorCode::Usage, "the cast has not reached the TV yet")
                    .with_hint("wait until it plays, or stop it")));
            }
            Control::Leave => return,
        }
    }
    std::future::pending().await
}

/// A download and its file that plays, before its file list is read.
struct Picked {
    id: TorrentId,
    file: u32,
    name: String,
    video: Option<VideoRef>,
    release: Option<ReleaseId>,
    /// Where the person stopped it.
    resume_at: Option<f64>,
}

/// The download and file to play: the first source of a title that starts, or a torrent's video.
async fn find(
    ctx: &Ctx,
    tv: &Renderer,
    request: &CastRequest,
    user: Option<&UserId>,
    steps: &broadcast::Sender<AttemptEvent>,
    view: &watch::Sender<Cast>,
) -> Result<Found, Error> {
    let picked = match &request.target {
        Target::Title(video) => {
            let pin = match &request.source {
                Some(prefix) => {
                    let release = titles::pinned(ctx, video, prefix, user).await?;
                    if !Plays::tv(&tv.tv).decodes(Quality::parse(&release.name)) {
                        return Err(Error::new(
                            ErrorCode::Usage,
                            format!("{} cannot decode the video of this source", tv.tv.name),
                        )
                        .with_hint("let torrential choose a source, or play it here"));
                    }
                    Some(release.id)
                }
                None => None,
            };
            pick(ctx, tv, video, pin, user, |step| {
                if let AttemptEvent::Resolved { title, video, .. } = &step {
                    view.send_modify(|cast| cast.name = title_name(title, video.episode));
                }
                let _ = steps.send(step);
            })
            .await?
        }
        target => {
            let deadline = std::time::Instant::now() + METADATA_WAIT;
            let (source, metainfo, playable) = downloads::prepare(ctx, target.clone(), request.file, deadline).await?;
            let path = sanitize(&metainfo.files[playable.video as usize].path);
            if !tv.tv.plays.takes(&path) {
                return Err(refused(&tv.tv, &path));
            }
            let (job, _) = downloads::begin(ctx, source, &playable, deadline, Default::default()).await?;
            let video = request.video.clone().or_else(|| job.title.as_ref().and_then(video_of));
            let release = job.title.as_ref().and_then(|link| link.release);
            if let Some(user) = user {
                ctx.titles.shelf.join(user, job.id, now())?;
            }
            let resume_at = match (&video, user) {
                (Some(video), Some(user)) => ctx.titles.watching.resume_at(user, video)?,
                _ => None,
            };
            let name = match &video {
                Some(video) => ctx
                    .titles
                    .catalog
                    .title(&video.title)
                    .await
                    .map_or_else(|_| file_name(&path), |details| title_name(&details.card, video.episode)),
                None => file_name(&path),
            };
            Picked { id: job.id, file: playable.video, name, video, release, resume_at }
        }
    };
    let resume_at = request.start_at.or(picked.resume_at).filter(|at| *at > WORTH_SAVING);
    Ok(Found { start_at: resume_at, ..describe(ctx, picked, request.subtitle).await? })
}

/// The first source of `video` that starts and that `tv` plays, or the one `pin` names.
async fn pick(
    ctx: &Ctx,
    tv: &Renderer,
    video: &VideoRef,
    pin: Option<ReleaseId>,
    user: Option<&UserId>,
    report: impl FnMut(AttemptEvent) + Send,
) -> Result<Picked, Error> {
    let ask = PlayTitle {
        video: video.clone(),
        pin,
        replace: None,
        leaving: None,
        why: None,
        player: player(&tv.tv),
        plays: Plays::tv(&tv.tv),
        to: Destination::Plays,
        hidden: Default::default(),
        user: user.cloned(),
        held_only: false,
    };
    match attempt::run(ctx, ask, report).await {
        Outcome::Played(played) => {
            let Played { name, video, release, job, file, resume_at, .. } = *played;
            Ok(Picked { id: job, file, name, video: Some(video), release: Some(release.id), resume_at })
        }
        Outcome::Failed { error, .. } => Err(error),
    }
}

/// `picked` with what its file list says, to play from the top with the `subtitle` file, if any.
async fn describe(ctx: &Ctx, picked: Picked, subtitle: Option<u32>) -> Result<Found, Error> {
    let Picked { id, file, name, video, release, .. } = picked;
    let info = downloads::metadata(ctx, MetaTarget::Job(id), std::time::Instant::now() + METADATA_WAIT).await?;
    let entry = info
        .metainfo
        .files
        .get(file as usize)
        .ok_or_else(|| Error::internal(format!("the download has no file {file}")))?;
    let path = sanitize(&entry.path);
    let subtitle = match subtitle {
        None => None,
        Some(index) => {
            let playable = downloads::choose(&info.metainfo, Some(file))?;
            if !playable.subtitles.contains(&index) {
                return Err(Error::new(
                    ErrorCode::Usage,
                    format!("file {index} is not a subtitle of {}", file_name(&path)),
                )
                .with_hint(format!(
                    "run torrential files {} to list its files",
                    &id.to_hex()[..torrential_core::id::SHORT_ID]
                )));
            }
            Some((index, sanitize(&info.metainfo.files[index as usize].path)))
        }
    };
    Ok(Found { id, file, size: entry.size, path, name, video, release, start_at: None, subtitle })
}

/// The film or episode a download made by playing a title holds, if it holds just one.
fn video_of(link: &TitleLink) -> Option<VideoRef> {
    let episode = match link.span {
        Span::Film => None,
        Span::Episode(episode) => Some(episode),
        Span::Season(_) | Span::Seasons { .. } | Span::Complete => return None,
    };
    Some(VideoRef { title: link.title.clone(), episode })
}

fn refused(tv: &Tv, path: &str) -> Error {
    let container = extension(path).to_ascii_uppercase();
    let plays: Vec<String> = tv.plays.iter().map(|c| c.name().to_ascii_uppercase()).collect();
    Error::new(ErrorCode::Usage, format!("{} does not play {container} files, only {}", tv.name, plays.join(" and ")))
        .with_hint("play it here, or choose a source in a format the TV plays")
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// This Mac's address on the network the TV at `address` is on.
fn facing(address: &str) -> Result<IpAddr, Error> {
    let unreachable = |e: std::io::Error| {
        Error::new(ErrorCode::NetworkUnavailable, format!("torrential has no way to the TV at {address} ({e})"))
    };
    let tv: IpAddr = address.parse().map_err(|_| Error::internal(format!("{address} is not an IP address")))?;
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(unreachable)?;
    socket.connect((tv, ssdp::GROUP.port())).map_err(unreachable)?;
    Ok(socket.local_addr().map_err(unreachable)?.ip())
}

/// Waits until this engine answers at `host`, where the TV will ask for the video. The engine
/// listens on the home network once a grant is live, and until then, or while another program
/// holds the port there, something else may answer, so only the engine's own word counts.
async fn reachable(ctx: &Ctx, host: IpAddr) -> Result<(), Error> {
    let url = format!("http://{}{HELLO}", std::net::SocketAddr::new(host, ctx.http_port));
    let deadline = Instant::now() + REACHABLE_WITHIN;
    while !ours(&ctx.casts, &url).await {
        if Instant::now() >= deadline {
            let why = ctx.gate.unreachable(ctx.http_port);
            return Err(Error::new(
                ErrorCode::NetworkUnavailable,
                why.unwrap_or_else(|| format!("the TV cannot reach torrential at {host}:{}", ctx.http_port)),
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Whether what answers at `url` is this engine, by the word it gives.
async fn ours(casts: &Casts, url: &str) -> bool {
    let Ok(answer) = casts.http.get(url).timeout(Duration::from_secs(1)).send().await else { return false };
    let hello = casts.hello.as_bytes();
    answer.content_length() == Some(hello.len() as u64) && answer.bytes().await.is_ok_and(|body| body == hello)
}

/// The files a cast serves, listed for the HTTP server until it is dropped.
struct Serving<'a> {
    casts: &'a Casts,
    paths: Vec<String>,
}

impl<'a> Serving<'a> {
    fn new(casts: &'a Casts, served: Vec<(String, Dlna)>) -> Self {
        let paths = served.iter().map(|(path, _)| path.clone()).collect();
        casts.state().served.extend(served);
        Self { casts, paths }
    }
}

impl Drop for Serving<'_> {
    fn drop(&mut self) {
        let mut state = self.casts.state();
        for path in &self.paths {
            state.served.remove(path);
        }
    }
}

/// A cast's claim on its video's place in the watch history, from its start until it is
/// dropped. A screen that starts or resumes the video later takes the place from it.
struct Keeping<'a> {
    watching: &'a Watching,
    user: UserId,
    video: VideoRef,
    screen: Screen,
}

impl<'a> Keeping<'a> {
    fn new(watching: &'a Watching, user: &UserId, video: &VideoRef, id: u64) -> Self {
        let screen = Screen::Cast(id);
        watching.start(user, &screen, video);
        Self { watching, user: user.clone(), video: video.clone(), screen }
    }
}

impl Drop for Keeping<'_> {
    fn drop(&mut self) {
        self.watching.stop(&self.user, &self.screen, &self.video);
    }
}

#[cfg(test)]
mod tests;
