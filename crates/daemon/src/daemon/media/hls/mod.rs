//! HLS of a video for the web player. The picture and each audio track are renditions of their
//! own, so changing the audio track never restarts the picture.
//!
//! Where every segment starts is known before ffmpeg runs: at the file's keyframes when the
//! picture is copied, every `TARGET` seconds when it is encoded. Each rendition has at most one
//! ffmpeg at a time, writing fragmented MP4 to its stdout from one of those starts on. The engine
//! cuts it into segments, checks each, and holds the stretch just ahead of the player in memory,
//! reading no further while it holds enough. Any run makes the same segments, so a seek starts a
//! run where the player went, and what that run makes fits what the player has.
//!
//! The log names each play and rendition: `hls <play> video: …`, `hls <play> audio/2: …`.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use torrential_core::metrics::{
    self, HlsPicture, HlsPictureReason, HlsPlayFailureReason, HlsPlayOpenOutcome, HlsRestartReason, HlsRunOutcome,
    HlsSegmentKind, HlsSegmentOutcome,
};
use torrential_core::{Error, ErrorCode, TorrentId};

use super::super::ctx::Ctx;
use super::super::gate::CastGrant;
use super::super::owner::{Command, StreamFile};
use super::super::playing::Open;
use super::ffmpeg::{self, Encoder, Pacing, Picture};
use super::scan::Scanned;
use super::tracks::Audio;
use super::{Kept, Media};
use crate::log::log;
use decide::{Asking, Running, Step, decide, decide_init};
use run::{Flow, Listener, Outcome, Report, Run};
use segments::{AudioEntry, Segments};
use splitter::{Event, Kind, Unfit};

mod boxes;
mod decide;
mod run;
mod segments;
mod splitter;

#[cfg(test)]
pub use boxes::made::ffmpeg_output;
pub use segments::TARGET;

/// Seconds of segments held ahead of the newest one the player asked for. ffmpeg is not read past
/// them, so it waits, and with it the torrent's reading.
const AHEAD: f64 = 30.0;
/// Segments held behind the newest one asked for, for a player that asks again.
const BEHIND: u32 = 2;
/// Seconds before a segment's start a run seeks to, so it lands on or before the keyframe there.
const LEAD: f64 = 0.5;
/// Seconds before a segment's start an encoding audio run begins: a few AAC frames.
const AUDIO_LEAD: f64 = 0.1;
/// Keyframes of a copied picture at most this far apart. Wider, and a segment runs longer than a
/// player buffers ahead, so the picture is not copied.
const WIDEST_GAP: f64 = 120.0;
/// What an encoded picture claims to be before its init says: H.264 High at level 4.0.
const H264: &str = "avc1.640028";
/// Bits a second an encoded picture claims. It is at most 1080p.
const ENCODED_RATE: u64 = 8_000_000;
/// A play nobody asked anything of for this long is dropped.
const IDLE: Duration = Duration::from_secs(90);
const PLAYS: usize = 8;
/// A play asked something within this long is in use, and a new one does not take its place.
const BUSY: Duration = Duration::from_secs(30);
/// Longer than any film or episode. A file that claims more would make a playlist of millions of lines.
const LONGEST: f64 = 48.0 * 60.0 * 60.0;
/// Plays whose picture is remembered once dropped, so a player that comes back gets segments that
/// fit the init it has.
const PICTURES_KEPT: usize = 64;
const POLL: Duration = Duration::from_millis(100);
const TIDY_EVERY: Duration = Duration::from_secs(1);

/// What a player asked for under `/api/stream/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub id: TorrentId,
    pub index: u32,
    /// The picture the browser takes: `Copy` when it decodes the file's own.
    pub picture: Picture,
    /// The player's own ID for this play.
    pub play: String,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The multivariant playlist, which lists the renditions.
    Main,
    Playlist(Rendition),
    Init(Rendition),
    Segment(Rendition, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rendition {
    Video,
    /// The audio track at this stream of the file.
    Audio(u32),
}

impl fmt::Display for Rendition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rendition::Video => write!(f, "video"),
            Rendition::Audio(stream) => write!(f, "audio/{stream}"),
        }
    }
}

/// Reads `<id>/<file>/<picture>/<play>/<part>`, where `picture` is `copy` or `h264` and `part` is
/// one of `index.m3u8`, `video.m3u8`, `video/init.mp4`, `video/<n>.m4s`, `audio/<stream>.m3u8`,
/// `audio/<stream>/init.mp4` or `audio/<stream>/<n>.m4s`.
pub fn parse(route: &str) -> Result<Asked, Error> {
    let usage = |message: String| Error::new(ErrorCode::Usage, message);
    let missing = || Error::new(ErrorCode::NotFound, format!("no stream at {route}"));
    let parts: Vec<&str> = route.split('/').collect();
    let [id, file, picture, play, rest @ ..] = &parts[..] else {
        return Err(missing());
    };
    let id = id.parse().map_err(|_| Error::new(ErrorCode::InvalidRef, format!("{id} is not a download's full ID")))?;
    let index = file.parse().map_err(|_| usage(format!("{file} is not a file index")))?;
    let picture = match *picture {
        "copy" => Picture::Copy,
        "h264" => Picture::H264,
        other => return Err(usage(format!("video {other} is not copy or h264"))),
    };
    let named = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if !(8..=64).contains(&play.len()) || !play.bytes().all(named) {
        return Err(usage(format!("{play} is not a play ID")));
    }
    let number = |text: &str, suffix: &str| text.strip_suffix(suffix).and_then(|n| n.parse::<u32>().ok());
    let stream = |text: &str| text.parse::<u32>().ok().map(Rendition::Audio).ok_or_else(missing);
    let part = match rest {
        ["index.m3u8"] => Part::Main,
        ["video.m3u8"] => Part::Playlist(Rendition::Video),
        ["video", "init.mp4"] => Part::Init(Rendition::Video),
        ["video", segment] => Part::Segment(Rendition::Video, number(segment, ".m4s").ok_or_else(missing)?),
        ["audio", list] => Part::Playlist(Rendition::Audio(number(list, ".m3u8").ok_or_else(missing)?)),
        ["audio", track, "init.mp4"] => Part::Init(stream(track)?),
        ["audio", track, segment] => Part::Segment(stream(track)?, number(segment, ".m4s").ok_or_else(missing)?),
        _ => return Err(missing()),
    };
    Ok(Asked { id, index, picture, play: play.to_string(), part })
}

/// An answer to a player.
pub enum Answer {
    Playlist(String),
    Media(Arc<Vec<u8>>),
}

/// What the player that asked for the multivariant playlist wants.
#[derive(Clone, Copy, Debug, Default)]
pub struct Opening {
    /// Where it begins, in seconds.
    pub t: f64,
    /// The audio track it picked, or the file's default.
    pub audio: Option<u32>,
}

/// Deletes the folder an engine before this one wrote HLS segments to.
pub fn forget(folder: PathBuf) {
    if folder.exists() {
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => log(&format!("hls: removed {}, which an older engine left", folder.display())),
            Err(e) => log(&format!("hls: cannot remove {}: {e}", folder.display())),
        }
    }
}

/// The plays the engine streams now.
#[derive(Clone)]
pub struct Plays(Arc<Mutex<Inner>>);

struct Inner {
    live: HashMap<String, Play>,
    /// The picture of plays that were dropped.
    pictures: Kept<String, Picture>,
    tidying: bool,
}

/// One player's play of one file.
struct Play {
    id: TorrentId,
    index: u32,
    /// The picture the player's URL asked for.
    asked: Picture,
    source: Arc<Source>,
    /// The `CODECS` and bits a second the multivariant playlist claims for the picture.
    codec: String,
    bandwidth: u64,
    /// Where the player began, which the multivariant playlist starts players at.
    begin: f64,
    video: Rendering,
    audio: HashMap<u32, Rendering>,
    /// Runs started for the play, which number them.
    runs: u64,
    /// When the first request for the play started, until its first media is served.
    startup: Option<Instant>,
    seen: Instant,
    _grant: CastGrant,
    _open: Open,
}

/// What every rendition of a play is made from.
struct Source {
    /// The player's ID for the play.
    key: String,
    name: String,
    program: PathBuf,
    url: String,
    media: Arc<Media>,
    picture: Picture,
    pacing: Pacing,
    duration: f64,
    offset: f64,
    segments: Segments,
    starts: Arc<[f64]>,
}

/// One rendition of a play: its segments made so far and the ffmpeg making more.
struct Rendering {
    rendition: Rendition,
    /// The first run's init segment. Every later run's must describe the same track.
    init: Option<Arc<Vec<u8>>>,
    ready: BTreeMap<u32, Arc<Vec<u8>>>,
    /// Runs that ended or moved past a segment without one fit to serve, by segment.
    failures: HashMap<u32, u32>,
    /// Runs that ended without an init segment.
    init_failures: u32,
    /// Why the latest failure happened, for the player's error.
    trouble: Option<String>,
    run: Option<Run>,
    started: Option<Instant>,
    /// A seek request's start and target segment, until that segment is served.
    seek: Option<(Instant, u32)>,
    /// The newest segment the player asked for, or where it begins.
    wanted: u32,
    /// Requests for segments so far, which tell the newest one.
    tickets: u64,
}

impl Plays {
    pub fn new() -> Self {
        metrics::hls_plays(0);
        Self(Arc::new(Mutex::new(Inner { live: HashMap::new(), pictures: Kept::new(PICTURES_KEPT), tidying: false })))
    }

    /// Answers `asked`. `opening` matters only to the multivariant playlist.
    pub async fn answer(&self, ctx: &Ctx, asked: &Asked, opening: Opening) -> Result<Answer, Error> {
        self.ensure(ctx, asked, opening.t).await?;
        match asked.part {
            Part::Main => self.with_play(asked, |play| Ok(play.main(opening))).map(Answer::Playlist),
            Part::Playlist(rendition) => self.with_play(asked, |play| play.playlist(rendition)).map(Answer::Playlist),
            Part::Init(rendition) => {
                let answer = self.media(asked, rendition, None).await?;
                self.mark_started(asked);
                Ok(answer)
            }
            Part::Segment(rendition, n) => {
                let answer = self.media(asked, rendition, Some(n)).await?;
                self.mark_started(asked);
                if rendition == Rendition::Video {
                    ctx.media.pictured(asked.id);
                }
                Ok(answer)
            }
        }
    }

    fn mark_started(&self, asked: &Asked) {
        let began = {
            let mut inner = self.0.lock().expect("no holder panics");
            inner.live.get_mut(&asked.play).and_then(|play| play.startup.take())
        };
        if let Some(began) = began {
            metrics::hls_startup_duration(began.elapsed().as_secs_f64());
        }
    }

    fn with_play<T>(&self, asked: &Asked, f: impl FnOnce(&mut Play) -> Result<T, Error>) -> Result<T, Error> {
        let mut inner = self.0.lock().expect("no holder panics");
        let play = inner.live.get_mut(&asked.play).ok_or_else(ended)?;
        play.seen = Instant::now();
        f(play)
    }

    /// Waits for the init segment, or segment `n`, of `rendition`, starting ffmpeg when it must.
    async fn media(&self, asked: &Asked, rendition: Rendition, n: Option<u32>) -> Result<Answer, Error> {
        let plays = Arc::downgrade(&self.0);
        let ticket = self.with_play(asked, |play| {
            let source = play.source.clone();
            n.map(|n| play.rendering(rendition)?.ask(&source, n)).transpose()
        })?;
        loop {
            let made = self.with_play(asked, |play| play.media(rendition, n, ticket, &plays))?;
            match made {
                Some(bytes) => return Ok(Answer::Media(bytes)),
                None => tokio::time::sleep(POLL).await,
            }
        }
    }

    /// Makes the play `asked` names, unless it is running. A play dropped while idle is made again
    /// with the picture it had.
    async fn ensure(&self, ctx: &Ctx, asked: &Asked, t: f64) -> Result<(), Error> {
        let had = {
            let inner = self.0.lock().expect("no holder panics");
            if let Some(play) = inner.live.get(&asked.play) {
                return play.belongs(asked);
            }
            inner.pictures.get(&asked.play)
        };
        let began = Instant::now();
        let tools = match ctx.media.ffmpeg.now() {
            Ok(tools) => tools,
            Err(error) => {
                metrics::hls_play_open(HlsPlayOpenOutcome::ProbeFailed);
                return Err(error);
            }
        };
        let media = match super::probe(ctx, asked.id, asked.index).await {
            Ok(media) => media,
            Err(error) => {
                metrics::hls_play_open(HlsPlayOpenOutcome::ProbeFailed);
                return Err(error);
            }
        };
        let (id, index) = (asked.id, asked.index);
        let file = match ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await {
            Ok(file) => file,
            Err(error) => {
                metrics::hls_play_open(HlsPlayOpenOutcome::Other);
                return Err(error);
            }
        };
        let name = super::name(&file);
        let Some(video) = media.video.clone() else {
            metrics::hls_play_open(HlsPlayOpenOutcome::NoVideo);
            return Err(Error::new(ErrorCode::NoSelection, format!("{name} has no video track")));
        };
        let Some(duration) = media.duration else {
            metrics::hls_play_open(HlsPlayOpenOutcome::NoDuration);
            return Err(Error::new(ErrorCode::Usage, format!("cannot tell how long {name} runs"))
                .with_hint("the web player streams only a video whose length ffprobe reads"));
        };
        if !duration.is_finite() || duration <= 0.0 {
            metrics::hls_play_open(HlsPlayOpenOutcome::InvalidDuration);
            return Err(Error::new(ErrorCode::Usage, format!("cannot tell how long {name} runs"))
                .with_hint("the web player streams only a video whose length ffprobe reads"));
        }
        if duration > LONGEST {
            metrics::hls_play_open(HlsPlayOpenOutcome::TooLong);
            return Err(Error::new(ErrorCode::Usage, format!("{name} says it runs {:.0} hours", duration / 3600.0))
                .with_hint("the file's header is likely wrong, so the web player cannot stream it"));
        }
        let key = &asked.play;
        let layout = match layout(ctx, asked, had, duration, &file, video.stream, &tools.ffprobe).await {
            Ok(layout) => layout,
            Err(error) => {
                log(&format!("hls {key} play: refused: {}", error.message));
                return Err(error);
            }
        };
        let Layout { picture, segments, why, scanned } = layout;
        let offset = if scanned { media.start } else { 0.0 };
        let program = tools.ffmpeg;
        let open = match ctx.playing.open() {
            Ok(open) => open,
            Err(error) => {
                metrics::hls_play_open(HlsPlayOpenOutcome::Other);
                return Err(error);
            }
        };
        let (url, grant) = match super::lent(ctx, id, index, &name) {
            Ok(lent) => lent,
            Err(error) => {
                metrics::hls_play_open(HlsPlayOpenOutcome::Other);
                return Err(error);
            }
        };
        let pacing = ctx.media.paces(&program).await;
        let (codec, bandwidth) = match picture {
            Picture::Copy => {
                let rate = (file.size as f64 * 8.0 / duration) as u64;
                (video.mime.clone().unwrap_or_else(|| H264.to_string()), rate.max(1))
            }
            Picture::H264 => (H264.to_string(), ENCODED_RATE),
        };
        let begin = start_at(t, duration);
        let wanted = segments.holding(begin);
        log(&format!(
            "hls {key} play: {name}, picture {} ({why}), {} segments of up to {:.1} s, begins at {begin:.1} s",
            shown(picture),
            segments.count(),
            segments.longest(),
        ));
        let mut inner = self.0.lock().expect("no holder panics");
        if let Some(play) = inner.live.get(&asked.play) {
            return play.belongs(asked);
        }
        if !inner.tidying {
            inner.tidying = true;
            tokio::spawn(tidy(Arc::downgrade(&self.0)));
        }
        if inner.live.len() >= PLAYS {
            // A new play takes the place of one left idle, never of one in use.
            let idle = inner.live.iter().filter(|(_, play)| play.seen.elapsed() >= BUSY);
            let Some(oldest) = idle.min_by_key(|(_, play)| play.seen).map(|(key, _)| key.clone()) else {
                metrics::hls_play_open(HlsPlayOpenOutcome::CapacityBusy);
                return Err(Error::new(
                    ErrorCode::Interrupted,
                    format!("the engine is streaming {PLAYS} videos already"),
                )
                .with_hint("stop one of them, or try again in a minute"));
            };
            log(&format!("hls {oldest} play: dropped for {key}, the engine streams {PLAYS} at most"));
            inner.drop_play(&oldest);
        }
        let starts: Arc<[f64]> = segments.starts().into();
        let source =
            Source { key: key.clone(), name, program, url, media, picture, pacing, duration, offset, segments, starts };
        let play = Play {
            id,
            index,
            asked: asked.picture,
            source: Arc::new(source),
            codec,
            bandwidth,
            begin,
            video: Rendering::new(Rendition::Video, wanted),
            audio: HashMap::new(),
            runs: 0,
            startup: Some(began),
            seen: Instant::now(),
            _grant: grant,
            _open: open,
        };
        inner.live.insert(key.clone(), play);
        metrics::hls_play_open(HlsPlayOpenOutcome::Ok);
        metrics::hls_plays(inner.live.len() as u64);
        Ok(())
    }
}

impl Default for Plays {
    fn default() -> Self {
        Self::new()
    }
}

impl Inner {
    fn drop_play(&mut self, key: &str) {
        if let Some(play) = self.live.remove(key) {
            self.pictures.put(key.to_string(), play.source.picture);
            metrics::hls_plays(self.live.len() as u64);
        }
    }
}

struct Layout {
    picture: Picture,
    segments: Segments,
    why: String,
    scanned: bool,
}

/// How the play's picture is made, its segments, and why, for the log. The picture is copied when
/// the browser decodes it and its keyframes are known and close enough together. A play made
/// again keeps the picture it had.
async fn layout(
    ctx: &Ctx,
    asked: &Asked,
    had: Option<Picture>,
    duration: f64,
    file: &StreamFile,
    stream: u32,
    ffprobe: &Path,
) -> Result<Layout, Error> {
    let refused = |outcome: HlsPlayOpenOutcome, error: Error| {
        metrics::hls_play_open(outcome);
        error
    };
    let name = super::name(file);
    let encoded = |reason: HlsPictureReason, why: String| {
        metrics::hls_picture(HlsPicture::H264, reason);
        Ok(Layout { picture: Picture::H264, segments: Segments::every_target(duration), why, scanned: false })
    };
    let not_ready = |reason: HlsPictureReason, message: String, hint: &str| {
        metrics::hls_picture(HlsPicture::Refused, reason);
        let error = Error::new(ErrorCode::Interrupted, message).with_hint(hint);
        Err(refused(HlsPlayOpenOutcome::KeyframesNotReady, error))
    };
    if asked.picture == Picture::H264 {
        return encoded(HlsPictureReason::BrowserH264, "the browser does not decode the file's own".to_string());
    }
    if had == Some(Picture::H264) {
        return encoded(HlsPictureReason::IdleH264, "as before the play was idle".to_string());
    }
    let (keyframes, reason) = match super::keyframes(ctx, asked.id, asked.index).await {
        Ok(Some(keyframes)) => (keyframes, HlsPictureReason::KeyframesIndex),
        Ok(None) if file.complete => {
            let scanned = ctx.media.scans.keyframes(ffprobe, asked.id, asked.index, stream, file).await;
            match scanned.map_err(|error| refused(HlsPlayOpenOutcome::KeyframeError, error))? {
                Scanned::Found(keyframes) => (keyframes, HlsPictureReason::KeyframesScanned),
                Scanned::Unusable if had.is_none() => {
                    let why = "it has no keyframe index, and ffprobe found no usable keyframes".to_string();
                    return encoded(HlsPictureReason::NoIndex, why);
                }
                Scanned::Running if had.is_none() => {
                    return not_ready(
                        HlsPictureReason::ScanRunning,
                        format!("{name} is not ready to play yet: the engine is still finding its keyframes"),
                        "try again in a minute; each file needs this only once",
                    );
                }
                Scanned::Unusable | Scanned::Running => return Err(refused(HlsPlayOpenOutcome::Ended, ended())),
            }
        }
        Ok(None) if had.is_none() => {
            return not_ready(
                HlsPictureReason::NotDownloaded,
                format!("{name} is not ready to play yet: it has no keyframe index, so it must download whole first"),
                "try again once the download is done",
            );
        }
        // Encoding instead would keep a CPU busy for the whole play.
        Err(e) if had.is_none() => {
            return not_ready(
                HlsPictureReason::KeyframeTimeout,
                e.message,
                "try again in a minute, or pick another source",
            );
        }
        // The player has the copied picture's init, which no encoded segment fits.
        Ok(None) | Err(_) => return Err(refused(HlsPlayOpenOutcome::Ended, ended())),
    };
    let gap = segments::widest_gap(&keyframes, duration);
    if gap > WIDEST_GAP && had.is_none() {
        return encoded(HlsPictureReason::GapWide, format!("its keyframes are up to {gap:.0} s apart"));
    }
    metrics::hls_picture(HlsPicture::Copy, reason);
    let why = format!("{} keyframes, at most {gap:.1} s apart", keyframes.len());
    let scanned = reason == HlsPictureReason::KeyframesScanned;
    Ok(Layout { picture: Picture::Copy, segments: Segments::at_keyframes(&keyframes, duration), why, scanned })
}

/// Where a play begins: `t`, or 0 when it is not a time. One begun at the very end starts in its
/// last stretch, where ffmpeg still writes a picture.
fn start_at(t: f64, duration: f64) -> f64 {
    if t.is_finite() { t.clamp(0.0, (duration - TARGET).max(0.0)) } else { 0.0 }
}

fn shown(picture: Picture) -> &'static str {
    match picture {
        Picture::Copy => "copied",
        Picture::H264 => "encoded",
    }
}

impl Play {
    fn belongs(&self, asked: &Asked) -> Result<(), Error> {
        if (self.id, self.index, self.asked) == (asked.id, asked.index, asked.picture) {
            return Ok(());
        }
        Err(Error::new(ErrorCode::Usage, format!("play {} streams another file or picture", asked.play)))
    }

    /// The rendition's state, made the first time the player asks for an audio track.
    fn rendering(&mut self, rendition: Rendition) -> Result<&mut Rendering, Error> {
        match rendition {
            Rendition::Video => Ok(&mut self.video),
            Rendition::Audio(stream) => {
                if self.source.media.audio_track(Some(stream)).is_none() {
                    return Err(Error::new(
                        ErrorCode::NotFound,
                        format!("{} has no audio track at stream {stream}", self.source.name),
                    ));
                }
                let wanted = self.video.wanted;
                Ok(self.audio.entry(stream).or_insert_with(|| Rendering::new(rendition, wanted)))
            }
        }
    }

    /// The multivariant playlist, which also says where the player begins now.
    fn main(&mut self, opening: Opening) -> String {
        let source = self.source.clone();
        self.begin = start_at(opening.t, source.duration);
        let wanted = source.segments.holding(self.begin);
        for rendering in std::iter::once(&mut self.video).chain(self.audio.values_mut()) {
            rendering.wanted = wanted;
        }
        let default = source.media.audio_track(opening.audio).or_else(|| source.media.audio_track(None));
        let entries: Vec<AudioEntry> = source
            .media
            .audio
            .iter()
            .map(|track| AudioEntry {
                stream: track.stream,
                name: label(track),
                language: track.language.clone(),
                channels: if ffmpeg::copies_audio(track) { track.channels } else { 2 },
                default: default.is_some_and(|default| default.stream == track.stream),
            })
            .collect();
        segments::multivariant(&self.codec, self.bandwidth, &entries, self.begin)
    }

    fn playlist(&mut self, rendition: Rendition) -> Result<String, Error> {
        self.rendering(rendition)?;
        let prefix = match rendition {
            Rendition::Video => "video/".to_string(),
            Rendition::Audio(stream) => format!("{stream}/"),
        };
        Ok(segments::media_playlist(&self.source.segments, &prefix, None))
    }

    /// The init segment, or segment `n`, of `rendition` once it is made. Starts ffmpeg when the
    /// segment will not come otherwise.
    fn media(
        &mut self,
        rendition: Rendition,
        n: Option<u32>,
        ticket: Option<u64>,
        plays: &Weak<Mutex<Inner>>,
    ) -> Result<Option<Arc<Vec<u8>>>, Error> {
        let source = self.source.clone();
        let rendering = self.rendering(rendition)?;
        let since_start = rendering.started.map(|started| started.elapsed());
        let started_before = rendering.started.is_some();
        let retrying = match n {
            Some(n) => rendering.failures.get(&n).copied().unwrap_or(0) > 0,
            None => rendering.init_failures > 0,
        };
        let running = rendering.run.as_ref().filter(|run| !run.ended);
        let (step, at) = match (n, ticket) {
            (Some(n), Some(ticket)) => {
                let asking = Asking {
                    n,
                    ready: rendering.ready.contains_key(&n),
                    newest: ticket == rendering.tickets,
                    failures: rendering.failures.get(&n).copied().unwrap_or(0),
                };
                let running = running.map(|run| Running { first: run.first, next: run.next });
                (decide(asking, running, since_start), n)
            }
            _ => {
                let step =
                    decide_init(rendering.init.is_some(), running.is_some(), rendering.init_failures, since_start);
                (step, rendering.wanted)
            }
        };
        match step {
            Step::Serve => {
                if let Some((began, target)) = rendering.seek
                    && n == Some(target)
                {
                    metrics::hls_seek_duration(began.elapsed().as_secs_f64());
                    rendering.seek = None;
                }
                Ok(match n {
                    Some(n) => rendering.ready.get(&n).cloned(),
                    None => rendering.init.clone(),
                })
            }
            Step::Wait => Ok(None),
            Step::Fail => {
                if rendering.seek.is_some_and(|(_, target)| n == Some(target)) {
                    rendering.seek = None;
                }
                Err(rendering.failure(&source, n))
            }
            Step::Start => {
                if started_before {
                    let reason = if retrying { HlsRestartReason::Retry } else { HlsRestartReason::Seek };
                    metrics::ffmpeg_restart(reason);
                }
                if let Some(n) = n.filter(|_| started_before && !retrying) {
                    rendering.seek = Some((Instant::now(), n));
                }
                if let Rendition::Audio(stream) = rendition {
                    // The player hears one track at a time: the one it left needs no ffmpeg.
                    for (_, other) in self.audio.iter_mut().filter(|(other, _)| **other != stream) {
                        other.stop(&source, &format!("the player moved to audio/{stream}"));
                    }
                }
                self.runs += 1;
                let serial = self.runs;
                self.rendering(rendition)?.start(&source, at, serial, plays)?;
                Ok(None)
            }
        }
    }
}

/// What a player shows for an audio track.
fn label(track: &Audio) -> String {
    match (&track.title, &track.language) {
        (Some(title), _) => title.clone(),
        (None, Some(language)) => language.clone(),
        (None, None) => format!("Track {}", track.stream),
    }
}

impl Rendering {
    fn new(rendition: Rendition, wanted: u32) -> Self {
        Self {
            rendition,
            init: None,
            ready: BTreeMap::new(),
            failures: HashMap::new(),
            init_failures: 0,
            trouble: None,
            run: None,
            started: None,
            seek: None,
            wanted,
            tickets: 0,
        }
    }

    /// Notes a request for segment `n`, the newest, and gives its ticket.
    fn ask(&mut self, source: &Source, n: u32) -> Result<u64, Error> {
        if n >= source.segments.count() {
            return Err(Error::new(
                ErrorCode::NotFound,
                format!("{} has no segment {n} of {}", source.name, source.segments.count()),
            ));
        }
        self.tickets += 1;
        self.wanted = n;
        self.prune(source);
        Ok(self.tickets)
    }

    /// Stops the running ffmpeg, if any, and starts one at segment `n`.
    fn start(&mut self, source: &Source, n: u32, serial: u64, plays: &Weak<Mutex<Inner>>) -> Result<(), Error> {
        let at = source.segments.start(n);
        let args = match self.rendition {
            Rendition::Video => {
                let video = source.media.video.as_ref().ok_or_else(|| Error::internal("a play lost its picture"))?;
                let from = if n == 0 { 0.0 } else { (at - LEAD).max(0.0) };
                let cuts = &source.starts[n as usize..];
                let from = (from - source.offset).max(0.0);
                ffmpeg::hls_video(&source.url, video, from, cuts, source.picture, Encoder::of_host(), source.pacing)
            }
            Rendition::Audio(stream) => {
                let track = source
                    .media
                    .audio_track(Some(stream))
                    .ok_or_else(|| Error::internal(format!("a play lost audio track {stream}")))?;
                let from = (audio_from(track, at, n) - source.offset).max(0.0);
                ffmpeg::hls_audio(&source.url, track, from)
            }
        };
        let prefix = self.prefix(source);
        if let Some(run) = self.run.take().filter(|run| !run.ended) {
            metrics::hls_ffmpeg_run_duration(HlsRunOutcome::Stopped, run.started.elapsed().as_secs_f64());
            log(&format!("{prefix}: stops ffmpeg at segment {} for a seek to {n}", run.next));
        }
        let listener: Listener = {
            let (plays, key, rendition) = (plays.clone(), source.key.clone(), self.rendition);
            Arc::new(move |report| hear(&plays, &key, rendition, serial, report))
        };
        let command = shown_command(&args, &source.url);
        log(&format!("{prefix}: starts ffmpeg at segment {n}, {at:.3} s: {command}"));
        self.started = Some(Instant::now());
        let run = Run::start(&source.program, &args, source.starts.clone(), n, serial, listener).inspect_err(|e| {
            metrics::hls_play_failure(HlsPlayFailureReason::FfmpegStartFailed);
            log(&format!("{prefix}: cannot start ffmpeg: {}", e.message));
        })?;
        self.run = Some(run);
        Ok(())
    }

    fn stop(&mut self, source: &Source, why: &str) {
        if let Some(run) = self.run.take().filter(|run| !run.ended) {
            metrics::hls_ffmpeg_run_duration(HlsRunOutcome::Stopped, run.started.elapsed().as_secs_f64());
            log(&format!("{}: stops ffmpeg at segment {}: {why}", self.prefix(source), run.next));
        }
    }

    fn prefix(&self, source: &Source) -> String {
        format!("hls {} {}", source.key, self.rendition)
    }

    /// Drops segments the player is past, and those far ahead of it that the running ffmpeg did not
    /// make, left from before a seek back. What the run made stays: one read of its pipe can run a
    /// little past `AHEAD`.
    fn prune(&mut self, source: &Source) {
        let segments = &source.segments;
        let (wanted, limit) = (self.wanted, segments.start(self.wanted) + AHEAD);
        let made = self.run.as_ref().map_or(0..0, |run| run.first..run.next);
        self.ready.retain(|&n, _| n + BEHIND >= wanted && (made.contains(&n) || segments.start(n) <= limit));
    }

    /// What a report from run `serial` gets.
    fn hear(&mut self, source: &Source, serial: u64, report: Report) -> Flow {
        if !self.run.as_ref().is_some_and(|run| run.serial == serial && !run.ended) {
            return Flow::Stop;
        }
        let flow = match report {
            Report::Room => self.room(source),
            Report::Found(events) => {
                let flow = events.into_iter().map(|event| self.take(source, event)).find(|flow| *flow == Flow::Stop);
                self.prune(source);
                flow.unwrap_or(Flow::Go)
            }
            Report::Ended(outcome) => {
                self.end(source, outcome);
                Flow::Stop
            }
        };
        if flow == Flow::Stop
            && let Some(run) = &mut self.run
        {
            run.ended = true;
        }
        flow
    }

    /// Whether the run may read more: it has not reached `AHEAD` past the newest segment asked for,
    /// and the player has not gone beyond where it waits for the run. A run the player seeked past
    /// is to be replaced, and reading on to the seek would read the torrent all the way there.
    fn room(&self, source: &Source) -> Flow {
        let Some(run) = &self.run else { return Flow::Stop };
        let segments = &source.segments;
        if self.wanted > run.next + decide::NEAR {
            return Flow::Hold;
        }
        if run.next >= segments.count() || segments.start(run.next) <= segments.start(self.wanted) + AHEAD {
            Flow::Go
        } else {
            Flow::Hold
        }
    }

    fn take(&mut self, source: &Source, event: Event) -> Flow {
        let prefix = self.prefix(source);
        let Some(run) = &mut self.run else { return Flow::Stop };
        match event {
            Event::Init(init) => match &self.init {
                None => self.init = Some(Arc::new(init)),
                Some(first) => {
                    if let Err(why) = splitter::same_init(first, &init) {
                        let why = format!("its init differs from the first run's, so no segment of it fits: {why}");
                        log(&format!("{prefix}: ffmpeg at segment {}: {why}", run.first));
                        let first = run.first;
                        self.failed(first, why);
                        return Flow::Stop;
                    }
                }
            },
            Event::Segment { n, bytes } => {
                run.next = n + 1;
                let (kind, segment_kind) = if self.rendition == Rendition::Video {
                    (Kind::Video, HlsSegmentKind::Video)
                } else {
                    (Kind::Audio, HlsSegmentKind::Audio)
                };
                let checked = match &self.init {
                    Some(init) => splitter::check(init, &bytes, n, &source.starts, kind),
                    None => Err(Unfit(format!("segment {n} came before an init"))),
                };
                match checked {
                    Ok(()) => {
                        run.made += 1;
                        self.failures.remove(&n);
                        self.ready.insert(n, Arc::new(bytes));
                        metrics::hls_segment(segment_kind, HlsSegmentOutcome::Ok);
                    }
                    Err(Unfit(why)) => {
                        log(&format!("{prefix}: {why}"));
                        self.failed(n, why);
                        metrics::hls_segment(segment_kind, HlsSegmentOutcome::Unfit);
                    }
                }
            }
            Event::Skipped { from, to } => {
                run.next = to;
                let (start, end) = (source.segments.start(from), source.segments.start(to));
                let why = format!("ffmpeg wrote nothing for segments {from} to {} ({start:.3} to {end:.3} s)", to - 1);
                log(&format!("{prefix}: {why}"));
                let segment_kind =
                    if self.rendition == Rendition::Video { HlsSegmentKind::Video } else { HlsSegmentKind::Audio };
                for n in from..to {
                    self.failed(n, why.clone());
                    metrics::hls_segment(segment_kind, HlsSegmentOutcome::Skipped);
                }
            }
        }
        Flow::Go
    }

    fn end(&mut self, source: &Source, outcome: Outcome) {
        let prefix = self.prefix(source);
        let Some(run) = &mut self.run else { return };
        run.ended = true;
        let (elapsed, first, next, made) = (run.started.elapsed().as_secs_f64(), run.first, run.next, run.made);
        let kind = match &outcome {
            Outcome::Clean => HlsRunOutcome::Clean,
            Outcome::Failed { .. } => HlsRunOutcome::Failed,
            Outcome::Broken(_) => HlsRunOutcome::Broken,
        };
        metrics::hls_ffmpeg_run_duration(kind, elapsed);
        match &outcome {
            Outcome::Clean => {}
            Outcome::Failed { .. } => metrics::hls_play_failure(HlsPlayFailureReason::FfmpegFailed),
            Outcome::Broken(_) => metrics::hls_play_failure(HlsPlayFailureReason::SplitterBroken),
        }
        let count = source.segments.count();
        let ran = format!("segments {first} to {next}, {made} served");
        let why = match outcome {
            Outcome::Clean if next >= count => {
                log(&format!("{prefix}: ffmpeg finished the file: {ran}"));
                return;
            }
            Outcome::Clean => {
                format!("ffmpeg ended at segment {next} ({:.3} s) of {count}", source.segments.start(next))
            }
            Outcome::Failed { why, printed } if printed.is_empty() => why,
            Outcome::Failed { why, printed } => {
                log(&format!("{prefix}: ffmpeg exited with {printed}"));
                why
            }
            Outcome::Broken(why) => format!("ffmpeg's output can't be cut: {why}"),
        };
        log(&format!("{prefix}: {why}; {ran}"));
        if self.init.is_none() {
            self.init_failures += 1;
        }
        if next < count {
            self.failed(next, why);
        } else {
            self.trouble = Some(why);
        }
    }

    fn failed(&mut self, n: u32, why: String) {
        *self.failures.entry(n).or_default() += 1;
        self.trouble = Some(why);
    }

    /// The error a player gets for a segment, or the init when `n` is `None`, that can't be made.
    fn failure(&self, source: &Source, n: Option<u32>) -> Error {
        let what = match n {
            Some(n) => format!("segment {n} ({:.3} s)", source.segments.start(n)),
            None => "the init segment".to_string(),
        };
        let why = self.trouble.as_deref().unwrap_or("no reason was given");
        let reason = if n.is_some() { HlsPlayFailureReason::SegmentFailed } else { HlsPlayFailureReason::InitFailed };
        metrics::hls_play_failure(reason);
        log(&format!("{}: gives up on {what} after {} tries: {why}", self.prefix(source), decide::ATTEMPTS));
        Error::internal(format!("cannot stream {what} of the {} of {}: {why}", self.rendition, source.name))
            .with_hint("the file may be damaged, or ffmpeg cannot read it here")
    }
}

/// Where an audio run starts to make segment `n`, which starts at `at`. A copied track is cut at
/// its own frames, so it starts a little early. An encoded one starts on the frame grid of a run
/// from the beginning, so both make the same frames.
fn audio_from(track: &Audio, at: f64, n: u32) -> f64 {
    if n == 0 {
        return 0.0;
    }
    if ffmpeg::copies_audio(track) || track.sample_rate == 0 {
        return (at - LEAD).max(0.0);
    }
    let start = track.start as f64 / 1e6;
    let frame = 1024.0 / f64::from(track.sample_rate);
    (((at - AUDIO_LEAD - start) / frame).floor() * frame + start).max(0.0)
}

/// Hands a run's report to its rendition, under the plays' lock.
fn hear(plays: &Weak<Mutex<Inner>>, key: &str, rendition: Rendition, serial: u64, report: Report) -> Flow {
    let Some(plays) = plays.upgrade() else { return Flow::Stop };
    let mut inner = plays.lock().expect("no holder panics");
    let Some(play) = inner.live.get_mut(key) else { return Flow::Stop };
    let source = play.source.clone();
    let rendering = match rendition {
        Rendition::Video => &mut play.video,
        Rendition::Audio(stream) => match play.audio.get_mut(&stream) {
            Some(rendering) => rendering,
            None => return Flow::Stop,
        },
    };
    rendering.hear(&source, serial, report)
}

/// A run's command for the log: the file's lent URL as `<file>`, and a long list, as an encoded
/// picture's keyframe times, as its first and last entries and how many there are.
fn shown_command(args: &[String], url: &str) -> String {
    const MOST: usize = 120;
    let shown = args.iter().map(|arg| {
        if arg == url {
            return "<file>".to_string();
        }
        let entries: Vec<&str> = arg.split(',').collect();
        if arg.len() <= MOST || entries.len() < 5 {
            return arg.clone();
        }
        let last = entries[entries.len() - 1];
        format!("{},…,{last} ({} times)", entries[..3].join(","), entries.len())
    });
    shown.collect::<Vec<_>>().join(" ")
}

fn ended() -> Error {
    Error::new(ErrorCode::NotFound, "this stream has ended").with_hint("start the video again")
}

/// Drops plays nobody asked anything of for `IDLE`, until the engine stops.
async fn tidy(plays: Weak<Mutex<Inner>>) {
    loop {
        tokio::time::sleep(TIDY_EVERY).await;
        let Some(plays) = plays.upgrade() else { return };
        let mut inner = plays.lock().expect("no holder panics");
        let idle: Vec<String> =
            inner.live.iter().filter(|(_, play)| play.seen.elapsed() >= IDLE).map(|(key, _)| key.clone()).collect();
        for key in idle {
            log(&format!("hls {key} play: dropped after {} s with no request", IDLE.as_secs()));
            inner.drop_play(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_route_names_the_file_the_picture_the_play_and_the_part() {
        let part = |rest: &str| parse(&format!("{ID}/2/copy/play-12ab/{rest}")).map(|asked| asked.part);
        assert_eq!(part("index.m3u8").unwrap(), Part::Main);
        assert_eq!(part("video.m3u8").unwrap(), Part::Playlist(Rendition::Video));
        assert_eq!(part("video/init.mp4").unwrap(), Part::Init(Rendition::Video));
        assert_eq!(part("video/17.m4s").unwrap(), Part::Segment(Rendition::Video, 17));
        assert_eq!(part("audio/2.m3u8").unwrap(), Part::Playlist(Rendition::Audio(2)));
        assert_eq!(part("audio/2/init.mp4").unwrap(), Part::Init(Rendition::Audio(2)));
        assert_eq!(part("audio/2/40.m4s").unwrap(), Part::Segment(Rendition::Audio(2), 40));
        let asked = parse(&format!("{ID}/0/h264/abcdefgh/index.m3u8")).unwrap();
        assert_eq!((asked.index, asked.picture, asked.play.as_str()), (0, Picture::H264, "abcdefgh"));

        let refused = [
            format!("{ID}/0/vp9/abcdefgh/index.m3u8"),
            format!("{ID}/0/copy/short/index.m3u8"),
            format!("{ID}/0/copy/../../etc/index.m3u8"),
            format!("{ID}/0/copy/abcdefgh/seg.ts"),
            format!("{ID}/0/copy/abcdefgh/audio/x/init.mp4"),
            format!("{ID}/0/copy/abcdefgh/video/init.mp4/1"),
            "film/0/copy/abcdefgh/index.m3u8".to_string(),
        ];
        let codes = refused.map(|route| parse(&route).unwrap_err().code);
        use ErrorCode::*;
        assert_eq!(codes, [Usage, Usage, Usage, NotFound, NotFound, NotFound, InvalidRef]);
    }

    fn track(codec: &str, start: i64) -> Audio {
        Audio {
            stream: 1,
            codec: codec.into(),
            channels: 6,
            language: None,
            title: None,
            default: true,
            described: true,
            start,
            sample_rate: 48_000,
        }
    }

    #[test]
    fn an_encoded_audio_run_starts_on_the_frame_grid_of_one_from_the_beginning() {
        // A frame at 48 kHz is 1024 / 48000 s. 7.9 s is 370.3 frames, so the run starts at frame 370.
        let frame = 1024.0 / 48_000.0;
        assert!((audio_from(&track("eac3", 0), 8.0, 2) - 370.0 * frame).abs() < 1e-9);
        // A track that starts 12 ms in keeps its grid there.
        assert!((audio_from(&track("eac3", 12_000), 8.0, 2) - (369.0 * frame + 0.012)).abs() < 1e-9);
        assert_eq!(audio_from(&track("eac3", 0), 0.0, 0), 0.0, "no seek from the start");
        assert_eq!(audio_from(&track("aac", 0), 8.0, 2), 7.5, "a copied track lands before the start");
    }

    #[test]
    fn the_log_shows_a_command_without_its_file_url_or_a_long_keyframe_list() {
        let cuts: Vec<String> = (1..=4000).map(|n| format!("{}.000", n * 4)).collect();
        let args: Vec<String> =
            ["-ss", "3.500", "-i", "http://127.0.0.1:47919/cast/token/film.mkv", "-force_key_frames", &cuts.join(",")]
                .map(String::from)
                .into();
        assert_eq!(
            shown_command(&args, &args[3]),
            "-ss 3.500 -i <file> -force_key_frames 4.000,8.000,12.000,…,16000.000 (4000 times)"
        );
    }

    #[test]
    fn a_play_begins_where_asked_but_never_in_its_last_seconds() {
        assert_eq!(start_at(803.5, 7200.0), 803.5);
        assert_eq!(start_at(7199.0, 7200.0), 7196.0);
        assert_eq!(start_at(f64::NAN, 7200.0), 0.0);
        assert_eq!(start_at(-3.0, 2.0), 0.0);
    }
}
