//! Downloads by reference: finding what a target names, its files, and getting or playing it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::playback::media::RUNTIME_BYTES;
use crate::playback::stream::{self, Playable};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};
use torrential_core::Plays;
use torrential_core::filetype::{Container, FileType};
use torrential_core::metrics::{self, FetchKind, FetchOutcome};
use torrential_core::protocol::{Change, Event, FilesReply, GetRequest, METADATA_WAIT, PlayReply, PlayRequest, Stream};
use torrential_core::text::sanitize;
use torrential_core::{
    Error, ErrorCode, HexPrefix, Job, JobStatus, Release, ReleaseId, SearchQuery, SearchResult, Target, TorrentFile,
    TorrentId,
};

use super::BoxFuture;
use super::book::Hidden;
use super::ctx::Ctx;
use super::engine_port::EnginePort;
use super::files;
use super::http;
use super::magnet::{self, Magnet};
use super::metainfo::{MetaFile, Metainfo};
use super::owner::deleter::Disposal;
use super::owner::plays::Destination;
use super::owner::{
    Command, FileBytes, FilesInfo, Finish, GetCommand, MetaTarget, Origin, PlayCommand, Resolved, Source, Update,
};
use super::search_port::{CheckPriority, Fetched, Progress, RankFor, Snapshot};
use crate::log::log;

const MAX_TORRENT_BYTES: u64 = 16 * 1024 * 1024;
/// How often a stream of download events with nothing new says it is still there.
const HEARTBEAT: Duration = Duration::from_secs(15);

pub(super) async fn search(ctx: &Ctx, query: SearchQuery) -> Result<SearchResult, Error> {
    let (preferences, player) = ((ctx.preferences)(), query.profile.player);
    let machine = ctx.machine.clone();
    let rank_for: RankFor = Arc::new(move || machine.profile(preferences, player));
    let progress = tokio::sync::mpsc::unbounded_channel().0;
    let mut snapshot = ctx.search.search_stream(query, rank_for, progress, CheckPriority::Background).await?;
    record(ctx, &mut snapshot.result);
    Ok(snapshot.result)
}

/// A search as it runs. Source answers and the final result are recorded, as `search` records
/// its results; check-only updates are not.
pub(super) struct Searching<'a> {
    ctx: &'a Ctx,
    /// `None` once every source has answered or the deadline has passed.
    running: Option<BoxFuture<'a, Result<Snapshot, Error>>>,
    answers: mpsc::UnboundedReceiver<Progress>,
    /// The final result, held while updates it sent before finishing are delivered.
    done: Option<Result<Snapshot, Error>>,
}

/// What a running search has to say.
pub(super) enum Answer {
    /// What the sources that have answered found, and the sources still searching, or a live
    /// check update once the sources have answered.
    SoFar(Progress),
    /// The final results, once every source has answered or the deadline has passed.
    Done(Result<Snapshot, Error>),
}

impl<'a> Searching<'a> {
    pub(super) fn start(ctx: &'a Ctx, query: SearchQuery) -> Self {
        Self::start_with(ctx, query, CheckPriority::Background)
    }

    pub(super) fn start_with(ctx: &'a Ctx, query: SearchQuery, priority: CheckPriority) -> Self {
        let (progress, answers) = mpsc::unbounded_channel();
        let running = Box::pin(async move {
            let (preferences, player) = ((ctx.preferences)(), query.profile.player);
            let machine = ctx.machine.clone();
            let rank_for: RankFor = Arc::new(move || machine.profile(preferences, player));
            ctx.search.search_stream(query, rank_for, progress, priority).await
        });
        Self { ctx, running: Some(running), answers, done: None }
    }

    pub(super) fn over(&self) -> bool {
        self.running.is_none() && self.done.is_none()
    }

    /// Waits for the next source answer or check update. Once the search is over it never returns.
    pub(super) async fn next(&mut self) -> Answer {
        if let Some(done) = self.done.take() {
            if let Ok(progress) = self.answers.try_recv() {
                self.done = Some(done);
                return self.answer(Answer::SoFar(progress));
            }
            return self.answer(Answer::Done(done));
        }
        let Some(running) = &mut self.running else {
            return match self.answers.recv().await {
                Some(progress) => self.answer(Answer::SoFar(progress)),
                None => std::future::pending().await,
            };
        };
        let mut answer = tokio::select! {
            biased;
            Some(progress) = self.answers.recv() => Answer::SoFar(progress),
            result = running => {
                self.running = None;
                Answer::Done(result)
            }
        };
        answer = match answer {
            Answer::Done(result) => match self.answers.try_recv() {
                Ok(progress) => {
                    self.done = Some(result);
                    Answer::SoFar(progress)
                }
                Err(_) => Answer::Done(result),
            },
            other => other,
        };
        self.answer(answer)
    }

    fn answer(&self, mut answer: Answer) -> Answer {
        match &mut answer {
            Answer::SoFar(Progress { result, check_only, .. }) if !*check_only => record(self.ctx, result),
            Answer::Done(Ok(snapshot)) => record(self.ctx, &mut snapshot.result),
            _ => {}
        }
        answer
    }
}

/// The events of some downloads: a snapshot of them, then each change, with a heartbeat while
/// nothing changes.
pub(super) struct JobEvents<'a> {
    ctx: &'a Ctx,
    /// The downloads followed, or `None` for every download, those started later too.
    followed: Option<Vec<TorrentId>>,
    updates: broadcast::Receiver<Update>,
    heartbeat: tokio::time::Interval,
    /// Changes were missed, so the next event is a fresh snapshot.
    lagged: bool,
}

impl<'a> JobEvents<'a> {
    /// Follows the downloads `refs` names, or every download when it names none, and answers the
    /// first event: a snapshot of them.
    pub(super) async fn start(ctx: &'a Ctx, refs: Vec<String>) -> Result<(Self, Event), Error> {
        let everything = refs.is_empty();
        let (jobs, updates) = ctx.owner.ask(|reply| Command::Watch { refs, reply }).await?;
        let followed = (!everything).then(|| jobs.iter().map(|job| job.id).collect());
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.tick().await;
        Ok((Self { ctx, followed, updates, heartbeat, lagged: false }, Event::Snapshot { jobs }))
    }

    /// The next event, or `None` once the engine stops.
    pub(super) async fn next(&mut self) -> Option<Event> {
        let event = loop {
            if self.lagged {
                let refs = self.followed.iter().flatten().map(|id| id.to_hex()).collect();
                let jobs = self.ctx.owner.ask(|reply| Command::Status { refs, reply }).await.ok()?;
                self.lagged = false;
                break Event::Snapshot { jobs };
            }
            tokio::select! {
                update = self.updates.recv() => match update {
                    Ok(Update::Job(job)) if self.follows(job.id) => break Event::Job { job },
                    Ok(Update::Removed(id)) if self.follows(id) => break Event::Removed { id: id.to_hex() },
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => self.lagged = true,
                    Err(broadcast::error::RecvError::Closed) => return None,
                },
                _ = self.heartbeat.tick() => break Event::Heartbeat { at: torrential_core::time::now() },
            }
        };
        self.heartbeat.reset();
        Some(event)
    }

    fn follows(&self, id: TorrentId) -> bool {
        self.followed.as_ref().is_none_or(|followed| followed.contains(&id))
    }
}

/// Pauses the downloads `refs` names.
pub(super) async fn pause(ctx: &Ctx, refs: Vec<String>) -> Result<Vec<Change>, Error> {
    ctx.owner.ask(|reply| Command::Pause { refs, reply }).await
}

/// Resumes the downloads `refs` names, or every paused one when `all` is set.
pub(super) async fn resume(ctx: &Ctx, refs: Vec<String>, all: bool) -> Result<Vec<Change>, Error> {
    ctx.owner.ask(|reply| Command::Resume { refs, all, reply }).await
}

/// Removes the downloads `refs` names, and with `delete` their files too.
pub(super) async fn remove(ctx: &Ctx, refs: Vec<String>, files: Disposal) -> Result<Vec<Change>, Error> {
    ctx.owner.ask(|reply| Command::Remove { refs, files, reply }).await
}

pub(super) fn record(ctx: &Ctx, result: &mut SearchResult) {
    for release in &mut result.releases {
        release.name = sanitize(&release.name);
    }
    let saved = result.releases.iter().map(|r| (r.clone(), ctx.search.saved_link(&r.id))).collect();
    ctx.owner.tell(Command::RecordResults(saved));
}

fn parse(ctx: &Ctx, bytes: &[u8]) -> Result<Metainfo, Error> {
    if bytes.len() as u64 > MAX_TORRENT_BYTES {
        return Err(Error::new(
            ErrorCode::InvalidTorrent,
            format!("{} bytes is too large for a .torrent file", bytes.len()),
        ));
    }
    (ctx.parse)(bytes)
}

async fn read_torrent(ctx: &Ctx, path: &std::path::Path) -> Result<Metainfo, Error> {
    let unreadable =
        |e: std::io::Error| Error::new(ErrorCode::InvalidRef, format!("cannot read {}: {e}", path.display()));
    let size = tokio::fs::metadata(path).await.map_err(unreadable)?.len();
    if size > MAX_TORRENT_BYTES {
        return Err(Error::new(
            ErrorCode::InvalidTorrent,
            format!("{} is {size} bytes, too large for a .torrent file", path.display()),
        ));
    }
    parse(ctx, &tokio::fs::read(path).await.map_err(unreadable)?)
}

async fn fetch(ctx: &Ctx, fetched: BoxFuture<'_, Result<Fetched, Error>>) -> Result<Source, Error> {
    let started = Instant::now();
    let result = async {
        match fetched.await? {
            Fetched::Torrent(bytes) => {
                let metainfo = parse(ctx, &bytes)?;
                ctx.owner.tell(Command::Cache { metainfo: metainfo.clone() });
                Ok::<_, Error>((Source::Torrent { metainfo, origin: Origin::Url }, FetchOutcome::Ok))
            }
            Fetched::Magnet(uri) => Ok((Source::Magnet(magnet::parse(&uri)?), FetchOutcome::MagnetRedirect)),
        }
    }
    .await;
    let (source, outcome) = match result {
        Ok((source, outcome)) => (Ok(source), outcome),
        Err(error) => {
            let outcome =
                if torrential_search::timed_out(&error) { FetchOutcome::Timeout } else { FetchOutcome::Failed };
            (Err(error), outcome)
        }
    };
    metrics::torrent_fetch(FetchKind::LocatorTorrent, outcome, started.elapsed().as_secs_f64());
    source
}

pub(super) async fn resolve(ctx: &Ctx, target: Target, command: &'static str) -> Result<Source, Error> {
    match target {
        Target::Prefix(prefix) => {
            let prefix = prefix.parse()?;
            let results = ctx.search.find(&prefix);
            resolve_prefix(ctx, prefix, results, command).await
        }
        Target::InfoHash(hash) => {
            let prefix = hash.id().to_hex().parse()?;
            match ctx.search.find(&prefix) {
                results if results.is_empty() => Ok(Source::Magnet(magnet::from_hash(hash))),
                results => resolve_prefix(ctx, prefix, results, command).await,
            }
        }
        Target::Magnet(uri) => Ok(Source::Magnet(magnet::parse(&uri)?)),
        Target::TorrentUrl(url) => fetch(ctx, ctx.search.fetch_torrent(url)).await,
        Target::PublicTorrentUrl(url) => fetch(ctx, ctx.search.fetch_public_torrent(url)).await,
        Target::TorrentFile(path) => {
            Ok(Source::Torrent { metainfo: read_torrent(ctx, &path).await?, origin: Origin::File })
        }
        Target::Title(video) => Err(torrential_core::target::not_a_torrent(&video, command)),
    }
}

async fn resolve_prefix(
    ctx: &Ctx,
    prefix: HexPrefix,
    results: Vec<Release>,
    command: &'static str,
) -> Result<Source, Error> {
    match ctx.owner.ask(|reply| Command::Resolve { prefix, results, command, reply }).await? {
        Resolved::Job(id) => Ok(Source::Download(id)),
        Resolved::Release { release, cached } => release_source(ctx, *release, cached).await,
    }
}

pub(super) async fn release_source(
    ctx: &Ctx,
    release: Release,
    cached: Option<Arc<Metainfo>>,
) -> Result<Source, Error> {
    if let Some(metainfo) = cached {
        return Ok(Source::Torrent { metainfo: (*metainfo).clone(), origin: Origin::Cache });
    }
    let magnet = release.magnet.as_deref().map(magnet::parse).transpose()?;
    let resolved = match release.id {
        ReleaseId::Locator(_) => match ctx.search.resolve_locator(release.clone()).await {
            Ok(Some(found)) => Some(Ok(found)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        },
        ReleaseId::Torrent(id) => ctx.search.locators().cached_by_torrent(&id).map(Ok),
    };
    if let Some(resolved) = resolved {
        match resolved {
            Ok(found) => {
                if let Some(bytes) = &found.bytes {
                    let metainfo = parse(ctx, bytes.as_slice())?;
                    ctx.owner.tell(Command::Cache { metainfo: metainfo.clone() });
                    return Ok(Source::Torrent { metainfo, origin: Origin::Url });
                }
                if let Some(uri) = &found.magnet {
                    return Ok(Source::Magnet(magnet::parse(uri)?));
                }
            }
            Err(error) => {
                if let Some(magnet) = magnet.as_ref().filter(|magnet| magnet.has_trackers()) {
                    log(&format!("{} falls back to its magnet: {}", release.id.to_ref(), error.message));
                    return Ok(Source::Magnet(magnet.clone()));
                }
                return Err(error);
            }
        }
    }
    if let Some(url) = ctx.search.torrent_url(&release)? {
        match fetch(ctx, ctx.search.fetch_torrent(url)).await {
            Ok(source) => return Ok(source),
            Err(error) if !magnet.as_ref().is_some_and(Magnet::has_trackers) => return Err(error),
            Err(error) => log(&format!("{} falls back to its magnet: {}", release.id.to_ref(), error.message)),
        }
    }
    match (magnet, release.id) {
        (Some(magnet), _) => Ok(Source::Magnet(magnet)),
        (None, ReleaseId::Torrent(id)) => {
            Ok(Source::Magnet(magnet::from_hash(torrential_core::InfoHash::V1(*id.as_bytes()))))
        }
        (None, ReleaseId::Locator(_)) => Err(Error::new(
            ErrorCode::InvalidRef,
            format!("{} has no magnet or .torrent link", sanitize(&release.name)),
        )),
    }
}

pub(super) async fn metadata(ctx: &Ctx, target: MetaTarget, deadline: Instant) -> Result<FilesInfo, Error> {
    let started = Instant::now();
    let result = ctx.owner.ask(|reply| Command::Metadata { target, deadline, reply }).await;
    let outcome = match &result {
        Ok(_) => FetchOutcome::Ok,
        Err(error) if error.code == ErrorCode::MetadataTimeout => FetchOutcome::Timeout,
        Err(_) => FetchOutcome::Failed,
    };
    metrics::torrent_fetch(FetchKind::Metadata, outcome, started.elapsed().as_secs_f64());
    result
}

pub(super) async fn get(ctx: &Ctx, request: GetRequest) -> Result<torrential_core::protocol::GetReply, Error> {
    let GetRequest { target, dir, files, max_size, dry_run } = request;
    let setup_max_size = (ctx.preferences)().max_size;
    let mut source = resolve(ctx, target, "get").await?;
    if dry_run && let Source::Magnet(magnet) = &source {
        let info = metadata(ctx, MetaTarget::Magnet(magnet.clone()), Instant::now() + METADATA_WAIT).await?;
        source = match info.download {
            Some(_) => Source::Download(info.id),
            None => Source::Torrent { metainfo: (*info.metainfo).clone(), origin: Origin::Peers },
        };
    }
    let get = GetCommand { source, dir, files, max_size, setup_max_size, dry_run, hidden: Hidden::default() };
    ctx.owner.ask(|reply| Command::Get { get: Box::new(get), reply }).await
}

pub(super) async fn play(ctx: &Ctx, request: PlayRequest) -> Result<PlayReply, Error> {
    let _playing = ctx.playing.open()?;
    let PlayRequest { target, dir, files } = request;
    let setup_max_size = (ctx.preferences)().max_size;
    let source = resolve(ctx, target, "play").await?;
    let to = Destination::Folder(dir);
    let play = PlayCommand {
        source,
        to,
        files: files.clone(),
        setup_max_size,
        title: None,
        finish: Finish::Stream,
        hidden: Hidden::default(),
        spare: false,
    };
    let (job, metainfo) = ctx.owner.ask(|reply| Command::Play { play: Box::new(play), reply }).await?;
    let streams = streams(ctx, job.id, &metainfo, files);
    Ok(PlayReply { job, streams })
}

/// Where `files` of the download `id` are served, in the order given.
pub(super) fn streams(ctx: &Ctx, id: TorrentId, metainfo: &Metainfo, files: Vec<u32>) -> Vec<Stream> {
    files
        .into_iter()
        .map(|index| {
            let Served { index, path, size, .. } = served(id, metainfo, index);
            let url = http::url(ctx.http_port, id, index, &path);
            Stream { index, path, size, url }
        })
        .collect()
}

/// A file the engine serves while it downloads.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StreamedFile"))]
pub struct Served {
    pub index: u32,
    pub path: String,
    pub size: u64,
    /// The path of `http::url`, for a page on the engine's own origin.
    pub url: String,
    /// Where the file starts in the torrent, in bytes.
    pub offset: u64,
}

/// File `index` of the download `id`, as the engine serves it.
pub(super) fn served(id: TorrentId, metainfo: &Metainfo, index: u32) -> Served {
    let file = &metainfo.files[index as usize];
    let path = sanitize(&file.path);
    Served {
        index,
        url: http::route_of(id, index, &path),
        path,
        size: file.size,
        offset: metainfo.files[..index as usize].iter().map(|f| f.size).sum(),
    }
}

pub(super) async fn files(ctx: &Ctx, target: Target, timeout: Duration) -> Result<FilesReply, Error> {
    let started = Instant::now();
    let deadline = started + timeout;
    let info = match resolve(ctx, target, "files").await? {
        Source::Download(id) => metadata(ctx, MetaTarget::Job(id), deadline).await?,
        Source::Magnet(magnet) => metadata(ctx, MetaTarget::Magnet(magnet), deadline).await?,
        Source::Torrent { metainfo, origin } => FilesInfo {
            id: metainfo.info_hash.id(),
            metainfo: Arc::new(metainfo),
            source: origin.source(),
            download: None,
        },
    };
    let m = &info.metainfo;
    Ok(FilesReply {
        id: info.id.to_hex(),
        name: Some(sanitize(&m.name)),
        total_size: m.total(),
        files: listed(ctx, &info).await,
        metadata_source: info.source,
        elapsed_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
    })
}

/// A torrent's files, with what its download has selected and verified of each.
pub(super) async fn listed(ctx: &Ctx, info: &FilesInfo) -> Vec<TorrentFile> {
    let m = &info.metainfo;
    let verified: Vec<u64> = match info.download.as_ref().map(|d| &d.verified) {
        Some(FileBytes::Known(bytes)) => bytes.clone(),
        Some(FileBytes::Engine { saved }) => {
            let id = info.id;
            ctx.engine.ask(move |e| e.file_progress(id)).await.unwrap_or_else(|_| saved.clone())
        }
        None => Vec::new(),
    };
    let risks = files::risks(m);
    m.files
        .iter()
        .enumerate()
        .map(|(i, f)| TorrentFile {
            index: i as u32,
            path: sanitize(&f.path),
            size: f.size,
            selected: info.download.as_ref().is_some_and(|d| d.wanted[i]),
            verified: verified.get(i).copied().unwrap_or(0),
            risk: risks[i],
        })
        .collect()
}

/// How many runs `pieces` cuts a file into. The player's seek bar draws one mark for each.
pub(super) const PIECE_RUNS: u32 = 200;

/// Which parts of one file are on disk, as `PIECE_RUNS` characters of `0` to `8`, and the bytes of
/// the file in pieces that passed their hash check.
pub async fn pieces(ctx: &Ctx, id: TorrentId, index: u32) -> Result<(String, u64), Error> {
    let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
    let whole = ("8".repeat(PIECE_RUNS as usize), file.size);
    if file.complete || file.size == 0 {
        return Ok(whole);
    }
    let size = file.size;
    let asked = ctx.engine.ask(move |e| {
        let runs = e.written(id, index, 0, size, PIECE_RUNS)?;
        let verified = e.file_progress(id)?.get(index as usize).copied().unwrap_or(0);
        Ok((runs, verified))
    });
    let (runs, verified) = match asked.await {
        Ok(asked) => asked,
        // The engine does not hold a download that just finished, one that is stopped, or one that
        // has not started yet.
        Err(_) => {
            let jobs = ctx.owner.ask(|reply| Command::Status { refs: vec![id.to_hex()], reply }).await?;
            if jobs.first().is_some_and(|job| matches!(job.status, JobStatus::Done { .. })) {
                return Ok(whole);
            }
            if jobs.first().is_none_or(|job| job.status.is_stopped()) {
                let name = super::media::name(&file);
                return Err(Error::new(
                    ErrorCode::NotFound,
                    format!("{name} is not downloading now, so what has arrived of it is not known"),
                )
                .with_hint("resume the download, or play the file again"));
            }
            return Ok(("0".repeat(PIECE_RUNS as usize), 0));
        }
    };
    Ok((runs.into_iter().map(|run| run.symbol()).collect(), verified))
}

/// The torrent `target` names, its files, and the video to watch in it with its subtitles: file
/// `file`, or the main video.
pub(super) async fn prepare(
    ctx: &Ctx,
    target: Target,
    file: Option<u32>,
    deadline: Instant,
) -> Result<(Source, Arc<Metainfo>, Playable), Error> {
    let (source, metainfo) = torrent(ctx, target, deadline).await?;
    let playable = choose(&metainfo, file)?;
    Ok((source, metainfo, playable))
}

/// The torrent `target` names and its files.
async fn torrent(ctx: &Ctx, target: Target, deadline: Instant) -> Result<(Source, Arc<Metainfo>), Error> {
    Ok(match resolve(ctx, target, "play").await? {
        Source::Download(id) => {
            let info = metadata(ctx, MetaTarget::Job(id), deadline).await?;
            (Source::Download(id), info.metainfo)
        }
        Source::Magnet(magnet) => {
            let info = metadata(ctx, MetaTarget::Magnet(magnet), deadline).await?;
            let source = match info.download {
                Some(_) => Source::Download(info.id),
                None => Source::Torrent { metainfo: (*info.metainfo).clone(), origin: Origin::Peers },
            };
            (source, info.metainfo)
        }
        Source::Torrent { metainfo, origin } => {
            let shared = Arc::new(metainfo.clone());
            (Source::Torrent { metainfo, origin }, shared)
        }
    })
}

/// Starts or joins the download of `playable`'s video and subtitles, which come first and in
/// playing order. `hidden` is what the web app keeps a download this makes from.
pub(super) async fn begin(
    ctx: &Ctx,
    source: Source,
    playable: &Playable,
    deadline: Instant,
    hidden: Hidden,
) -> Result<(Job, FilesInfo), Error> {
    let files = [playable.video].into_iter().chain(playable.subtitles.iter().copied()).collect();
    let job = start_play(ctx, source, files, hidden).await?;
    let info = metadata(ctx, MetaTarget::Job(job.id), deadline).await?;
    Ends::of(&info.metainfo.files[playable.video as usize]).fetch_last(ctx, job.id, playable.video);
    Ok((job, info))
}

/// Starts or joins the download of every video in `target` and their subtitles as a play no one
/// watches yet: into the plays folder, in playing order, pausing once no one has streamed it for
/// a while and leaving the folder as any play does.
pub(super) async fn start_unwatched(ctx: &Ctx, target: Target, hidden: Hidden) -> Result<Job, Error> {
    let (source, metainfo) = torrent(ctx, target, Instant::now() + METADATA_WAIT).await?;
    let plays = |file: &&MetaFile| FileType::of(&file.path).is_some_and(|kind| kind.kind.is_some());
    let files: Vec<u32> = (0..).zip(&metainfo.files).filter(|(_, file)| plays(file)).map(|(i, _)| i).collect();
    if files.is_empty() {
        let name = sanitize(&metainfo.name);
        return Err(Error::new(ErrorCode::NoSelection, format!("{name} has no video file")));
    }
    start_play(ctx, source, files, hidden).await
}

/// Starts or joins a play of `files` of `source` into the plays folder.
async fn start_play(ctx: &Ctx, source: Source, files: Vec<u32>, hidden: Hidden) -> Result<Job, Error> {
    let setup_max_size = (ctx.preferences)().max_size;
    let to = Destination::Plays;
    let play =
        PlayCommand { source, to, files, setup_max_size, title: None, finish: Finish::Stream, hidden, spare: false };
    let (job, _) = ctx.owner.ask(|reply| Command::Play { play: Box::new(play), reply }).await?;
    Ok(job)
}

/// The end of a Matroska file asked for as it starts to play. Its keyframe index is there, and the
/// engine asks for a range's last piece last, so more would put other pieces before the index.
pub(super) const MATROSKA_END: u64 = 64 * 1024;

/// The start of a file, which says what is in it.
const OPENING: u64 = 64 * 1024;

/// The parts of a video's file that ffprobe and a player read before they can start.
#[derive(Clone, Copy)]
pub(super) struct Ends {
    size: u64,
    end: u64,
    /// The index is at the end. Another container may have it at either end.
    indexed_last: bool,
}

impl Ends {
    pub(super) fn of(file: &MetaFile) -> Self {
        let indexed_last = matches!(Container::of_path(&file.path), Some(Container::Mkv | Container::WebM));
        let end = if indexed_last { MATROSKA_END } else { RUNTIME_BYTES };
        Self { size: file.size, end: file.size.min(end), indexed_last }
    }

    /// Asks the engine for the end of file `index` of a download that starts playing. A player, and
    /// ffprobe, read the file's index there before they can start, so it comes with the first bytes
    /// instead of after them. The engine does this beside the play, which does not wait for it.
    pub(super) fn fetch_last(self, ctx: &Ctx, id: TorrentId, index: u32) {
        ctx.engine.run(move |engine| {
            let _ = engine.want_range(id, index, self.size - self.end, self.end);
        });
    }

    /// Whether file `index`, some of which is here, has the parts it cannot start without. Asks
    /// for its start as ffprobe would: asked for before anything has arrived, it came later. Only a
    /// `browser` needs the index first, for the engine cuts the video at its keyframes.
    pub(super) fn here(
        self,
        engine: &mut dyn EnginePort,
        id: TorrentId,
        index: u32,
        browser: bool,
    ) -> Result<bool, Error> {
        let opening = self.size.min(OPENING);
        let opened = engine.want_range(id, index, 0, opening)? >= opening;
        let indexed = !(browser && self.indexed_last)
            || engine.written(id, index, self.size - self.end, self.end, 1)?.iter().all(|slice| slice.is_complete());
        Ok(opened && indexed)
    }
}

/// The file to watch and its subtitles: the one the page chose, or the torrent's main video.
pub(super) fn choose(metainfo: &Metainfo, file: Option<u32>) -> Result<Playable, Error> {
    let listing = metainfo.listing();
    let name = sanitize(&metainfo.name);
    match file {
        Some(index) => stream::around(&listing, index).ok_or_else(|| {
            let count = listing.len();
            let files = if count == 1 { "1 file".to_string() } else { format!("{count} files") };
            Error::new(ErrorCode::Usage, format!("{name} has {files}, so it has no file {index}"))
        }),
        None => stream::pick(&listing, Plays::BROWSER).ok_or_else(|| {
            let id = metainfo.info_hash.id().to_hex();
            Error::new(ErrorCode::NoSelection, format!("{name} has no video file"))
                .with_hint(format!("run torrential files {} to list its files", &id[..torrential_core::id::SHORT_ID]))
        }),
    }
}
