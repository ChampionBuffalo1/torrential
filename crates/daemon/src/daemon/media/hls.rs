//! HLS of a video converted for the browser. The engine writes the playlist from the video's
//! duration, and one ffmpeg per play converts the segments as the player asks for them.
//!
//! Segments run `SEGMENT` seconds on a grid anchored where the play's first ffmpeg began. A player
//! places the first segment it reads at the time the playlist gives it, so that segment starting
//! exactly there keeps the player's clock on the file's own timestamps.
//!
//! ffmpeg writes fragmented MP4, a fragment at each keyframe on the file's own timestamps, and the
//! engine groups the fragments into the grid's segments by where each picture starts. So a segment
//! is the same whichever ffmpeg wrote it, and those of runs started at different seeks fit
//! together. They go to one store per play, so a seek back plays what was converted. The engine
//! reads ffmpeg only while the stretch ahead of the player is short, and starts another where the
//! stored stretch ends. Stored segments farthest from the player are deleted only when the disk
//! runs low.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Child;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use torrential_core::{Error, ErrorCode, TorrentId};

use super::super::ctx::Ctx;
use super::super::gate::CastGrant;
use super::super::owner::Command;
use super::super::playing::Open;
use super::ffmpeg::{self, Encoder, Pacing, Picture};
use super::{Kept, Media};
use crate::disk::{Disk, RealDisk};
use crate::log::log;

/// Seconds each segment runs.
pub const SEGMENT: f64 = 4.0;
/// A segment this many past the newest one written is waited for, not started afresh.
const NEAR: i64 = 3;
/// Segments stored past the last one asked for before ffmpeg is paused. Paced at 1.5 times the
/// video's speed, it would otherwise fill the disk over a long film.
const AHEAD: i64 = 45;
/// Segments stored past the last one asked for when ffmpeg goes on, or starts where they end.
const RESUME: i64 = 40;
/// Segments behind the last one asked for never deleted for room.
const BEHIND: i64 = 15;
/// A play nobody asked anything of for this long is dropped.
const IDLE: Duration = Duration::from_secs(90);
const PLAYS: usize = 8;
/// A play asked something within this long is in use, and a new one does not take its place.
const BUSY: Duration = Duration::from_secs(30);
/// Longer than any film or episode. A file that claims more would make a playlist of millions of lines.
const LONGEST: f64 = 48.0 * 60.0 * 60.0;
/// Grids of plays that were dropped, so a player that comes back keeps its timeline.
const GRIDS_KEPT: usize = 64;
const POLL: Duration = Duration::from_millis(100);
const TIDY_EVERY: Duration = Duration::from_secs(1);
/// How much of what ffmpeg prints about a failure the engine keeps.
const COMPLAINT: usize = 4 * 1024;

/// What a player asked for under `/api/stream/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub id: TorrentId,
    pub index: u32,
    /// The audio stream, or the file's default.
    pub audio: Option<u32>,
    pub picture: Picture,
    /// The player's own ID for this play.
    pub play: String,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Playlist,
    Init,
    Segment(u32),
}

/// Reads `<id>/<file>/<audio>-<video>/<play>/<part>`, where `audio` is a stream index or `d`,
/// `video` is `copy` or `h264`, and `part` is `index.m3u8`, `init.mp4` or `<n>.m4s`.
pub fn parse(route: &str) -> Result<Asked, Error> {
    let usage = |message: String| Error::new(ErrorCode::Usage, message);
    let parts: Vec<&str> = route.split('/').collect();
    let [id, file, variant, play, part] = parts[..] else {
        return Err(Error::new(ErrorCode::NotFound, format!("no stream at {route}")));
    };
    let id = id.parse().map_err(|_| Error::new(ErrorCode::InvalidRef, format!("{id} is not a download's full ID")))?;
    let index = file.parse().map_err(|_| usage(format!("{file} is not a file index")))?;
    let (audio, video) = variant.split_once('-').ok_or_else(|| usage(format!("{variant} is not <audio>-<video>")))?;
    let audio = match audio {
        "d" => None,
        stream => Some(stream.parse().map_err(|_| usage(format!("audio {stream} is not a stream index")))?),
    };
    let picture = match video {
        "copy" => Picture::Copy,
        "h264" => Picture::H264,
        other => return Err(usage(format!("video {other} is not copy or h264"))),
    };
    let named = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if !(8..=64).contains(&play.len()) || !play.bytes().all(named) {
        return Err(usage(format!("{play} is not a play ID")));
    }
    let part = match part {
        "index.m3u8" => Part::Playlist,
        "init.mp4" => Part::Init,
        other => Part::Segment(
            other
                .strip_suffix(".m4s")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("a stream has no {other}")))?,
        ),
    };
    Ok(Asked { id, index, audio, picture, play: play.to_string(), part })
}

/// Where each segment starts: every `SEGMENT` seconds from `offset`, after a shorter first one from
/// zero when `offset` is not near it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    offset: f64,
    /// 1 when a short segment from zero comes before the first grid line.
    lead: u32,
    duration: f64,
    count: u32,
}

impl Grid {
    /// The grid with a line at `anchor`, for a video `duration` seconds long.
    pub fn new(anchor: f64, duration: f64) -> Self {
        let offset = anchor.max(0.0).rem_euclid(SEGMENT);
        let lead = u32::from(offset >= 0.5);
        // Segments after the first start before half a second from the end.
        let later = ((duration - 0.5 - offset) / SEGMENT + f64::from(lead)).ceil() - 1.0;
        Self { offset, lead, duration, count: 1 + later.max(0.0) as u32 }
    }

    pub fn start(&self, n: u32) -> f64 {
        if n == 0 { 0.0 } else { self.offset + SEGMENT * f64::from(n - self.lead) }
    }

    /// Segments to the end. A last one shorter than half a second is left out.
    pub fn count(&self) -> u32 {
        self.count
    }

    fn end(&self, n: u32) -> f64 {
        if n + 1 < self.count() { self.start(n + 1) } else { self.duration }
    }

    /// The segment whose start is nearest `t`.
    pub fn nearest(&self, t: f64) -> u32 {
        let after =
            if t < self.start(1) { 1 } else { self.lead + ((t - self.offset) / SEGMENT).floor().max(0.0) as u32 + 1 };
        let before = after - 1;
        let n = if (t - self.start(before)).abs() <= (self.start(after) - t).abs() { before } else { after };
        n.min(self.count() - 1)
    }

    /// The segment `t` falls in.
    fn at(&self, t: f64) -> u32 {
        let t = t + 0.001;
        let n = if t < self.start(1) { 0 } else { self.lead + ((t - self.offset) / SEGMENT).floor() as u32 };
        n.min(self.count() - 1)
    }

    /// The grid line at or before `t`, counting lines before zero, from which ffmpeg cuts every
    /// `SEGMENT` seconds.
    fn line(&self, t: f64) -> f64 {
        self.offset + SEGMENT * ((t - self.offset) / SEGMENT + 1e-6).floor()
    }

    /// The media playlist, which starts players at `begin` seconds.
    pub fn playlist(&self, picture: Picture, begin: f64) -> String {
        // A copied picture can begin a segment between keyframes, so it is not independent.
        let independent = if picture == Picture::H264 { "#EXT-X-INDEPENDENT-SEGMENTS\n" } else { "" };
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{}\n{independent}\
             #EXT-X-START:TIME-OFFSET={begin:.3},PRECISE=YES\n#EXT-X-MAP:URI=\"init.mp4\"\n",
            SEGMENT as u32 + 1
        );
        for n in 0..self.count() {
            text.push_str(&format!("#EXTINF:{:.3},\n{n}.m4s\n", self.end(n) - self.start(n)));
        }
        text.push_str("#EXT-X-ENDLIST\n");
        text
    }
}

/// An answer to a player.
pub enum Answer {
    Playlist(String),
    Media(Vec<u8>),
}

/// The plays the engine converts now, each with its ffmpeg.
#[derive(Clone)]
pub struct Plays(Arc<Mutex<Inner>>);

struct Inner {
    /// Where the plays store segments, in the engine's state folder.
    folder: PathBuf,
    /// Whether `folder` was emptied and made for this engine run.
    made: bool,
    live: HashMap<String, Play>,
    grids: Kept<String, Grid>,
    tidying: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.live.clear();
        if self.made {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

/// One player's play of one file.
struct Play {
    id: TorrentId,
    index: u32,
    audio: Option<u32>,
    picture: Picture,
    program: PathBuf,
    url: String,
    media: Arc<Media>,
    duration: f64,
    pacing: Pacing,
    /// Where the player began, which the first run starts at before the grid is known.
    begin: f64,
    /// The player's ID for the play.
    key: String,
    grid: Option<Grid>,
    /// The segment the first run began, where the playlist starts players.
    opening: Option<u32>,
    run: Option<Run>,
    /// Every segment the play's runs wrote, as `<n>.m4s` by the grid, and the first run's `init.mp4`.
    store: PathBuf,
    name: String,
    /// The segment the player asked for last, or the one it begins in.
    last: u32,
    /// Segment requests so far. Only the newest one steers ffmpeg.
    asks: u64,
    seen: Instant,
    _grant: CastGrant,
    _open: Open,
}

/// One ffmpeg, whose fragmented MP4 a task splits into the play's store. Dropping it kills ffmpeg.
struct Run {
    _stop: oneshot::Sender<()>,
    /// The first segment it stores, once known: the first run's is where its first fragment falls.
    from: Option<u32>,
    progress: Arc<Mutex<Progress>>,
    /// The last segment the task may begin. It stops reading past it, and the pipe holds ffmpeg.
    allowed: watch::Sender<u32>,
    complaint: Arc<Mutex<Vec<u8>>>,
}

/// What a run's task has done.
#[derive(Default)]
struct Progress {
    /// The grid the first run lays where its first fragment starts, and that start.
    grid: Option<(Grid, f64)>,
    /// The newest segment stored.
    newest: Option<u32>,
    /// Whether ffmpeg succeeded, once it exited and all it printed is read.
    exit: Option<bool>,
    /// Why its output could not be read as fragmented MP4.
    broken: Option<String>,
}

/// What `segment` needs to know of a run.
#[derive(Clone, Copy)]
struct Seen {
    from: Option<u32>,
    newest: Option<u32>,
    exit: Option<bool>,
}

enum Next {
    List(Grid, Picture, f64),
    Serve(PathBuf),
    Wait,
    Start(u32),
    Fail(Error),
    /// The run failed: it says why.
    Failed,
}

/// What to do with ffmpeg so the stretch ahead of the player is stored.
#[derive(Debug, PartialEq)]
enum Steer {
    Keep,
    Stop,
    Start(u32),
}

/// Where a running ffmpeg stores next, by the grid.
struct Writing {
    next: u32,
    /// An earlier run stored it already.
    stored: bool,
}
impl Plays {
    /// Plays whose ffmpeg writes under `folder`, which only this engine uses.
    pub fn new(folder: PathBuf) -> Self {
        let inner = Inner { folder, made: false, live: HashMap::new(), grids: Kept::new(GRIDS_KEPT), tidying: false };
        Self(Arc::new(Mutex::new(inner)))
    }

    /// Answers `asked`. `t` is where a player asking for the playlist begins.
    pub async fn answer(&self, ctx: &Ctx, asked: &Asked, t: f64) -> Result<Answer, Error> {
        self.ensure(ctx, asked, t).await?;
        let mut ticket = None;
        loop {
            let next = {
                let mut inner = self.0.lock().expect("no holder panics");
                let Inner { live, grids, .. } = &mut *inner;
                let play = live.get_mut(&asked.play).ok_or_else(|| ended_early(None))?;
                play.seen = Instant::now();
                play.tick(grids);
                let next = match asked.part {
                    Part::Playlist => match play.grid {
                        Some(grid) => {
                            let begin = play.opening.map_or(play.begin, |n| grid.start(n));
                            Next::List(grid, play.picture, begin)
                        }
                        None => play.first_file(),
                    },
                    Part::Init => match play.init() {
                        Some(init) => Next::Serve(init),
                        None => play.first_file(),
                    },
                    Part::Segment(n) => {
                        if play.grid.is_some_and(|grid| n >= grid.count()) {
                            return Err(Error::new(ErrorCode::NotFound, format!("{} has no segment {n}", play.name)));
                        }
                        // Only the newest request steers. One the player gave up on, which a proxy
                        // may keep open, would otherwise move ffmpeg back to where the player was.
                        let ticket = *ticket.get_or_insert_with(|| {
                            play.asks += 1;
                            play.asks
                        });
                        if ticket == play.asks {
                            play.last = n;
                            play.steer();
                            play.segment(n)
                        } else {
                            match play.segment(n) {
                                Next::Start(_) => {
                                    return Err(Error::new(
                                        ErrorCode::Interrupted,
                                        format!("a later request of play {} took the place of segment {n}", asked.play),
                                    ));
                                }
                                next => next,
                            }
                        }
                    }
                };
                match next {
                    Next::Start(n) => {
                        play.start(n)?;
                        Next::Wait
                    }
                    next => next,
                }
            };
            match next {
                Next::Serve(path) => {
                    return tokio::fs::read(&path).await.map(Answer::Media).map_err(|e| {
                        Error::new(ErrorCode::StorageError, format!("cannot read {}: {e}", path.display()))
                    });
                }
                Next::List(grid, picture, begin) => return Ok(Answer::Playlist(grid.playlist(picture, begin))),
                Next::Fail(error) => return Err(error),
                Next::Failed => return Err(ended_early(None)),
                Next::Wait | Next::Start(_) => tokio::time::sleep(POLL).await,
            }
        }
    }

    /// Makes the play `asked` names, unless it is running.
    async fn ensure(&self, ctx: &Ctx, asked: &Asked, t: f64) -> Result<(), Error> {
        {
            let inner = self.0.lock().expect("no holder panics");
            if let Some(play) = inner.live.get(&asked.play) {
                return play.belongs(asked);
            }
            // A player with a timeline the engine no longer knows would get segments that do not fit it.
            if asked.part != Part::Playlist && inner.grids.get(&asked.play).is_none() {
                return Err(ended_early(None));
            }
        }
        let program = ctx.media.ffmpeg.now()?.ffmpeg;
        let media = super::probe(ctx, asked.id, asked.index).await?;
        let (id, index) = (asked.id, asked.index);
        let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
        let name = super::name(&file);
        if media.video.is_none() {
            return Err(Error::new(ErrorCode::NoSelection, format!("{name} has no video track")));
        }
        if asked.audio.is_some() && media.audio_track(asked.audio).is_none() {
            return Err(Error::new(
                ErrorCode::Usage,
                format!("{name} has no audio track at stream {}", asked.audio.unwrap_or(0)),
            ));
        }
        let Some(duration) = media.duration.filter(|d| d.is_finite() && *d > 0.0) else {
            return Err(Error::new(ErrorCode::Usage, format!("cannot tell how long {name} runs"))
                .with_hint("the web player streams only a video whose length ffprobe reads"));
        };
        if duration > LONGEST {
            return Err(Error::new(ErrorCode::Usage, format!("{name} says it runs {:.0} hours", duration / 3600.0))
                .with_hint("the file's header is likely wrong, so the web player cannot stream it"));
        }
        let open = ctx.playing.open()?;
        let (url, grant) = super::lent(ctx, id, index, &name)?;
        let pacing = ctx.media.paces(&program).await;
        let mut inner = self.0.lock().expect("no holder panics");
        if let Some(play) = inner.live.get(&asked.play) {
            return play.belongs(asked);
        }
        if !inner.made {
            made(&inner.folder)?;
            inner.made = true;
        }
        let root = inner.folder.clone();
        if !inner.tidying {
            inner.tidying = true;
            tokio::spawn(tidy(Arc::downgrade(&self.0)));
        }
        if inner.live.len() >= PLAYS {
            // A new play takes the place of one left idle, never of one in use.
            let idle = inner.live.iter().filter(|(_, play)| play.seen.elapsed() >= BUSY);
            let Some(oldest) = idle.min_by_key(|(_, play)| play.seen).map(|(key, _)| key.clone()) else {
                return Err(Error::new(
                    ErrorCode::Interrupted,
                    format!("the engine is streaming {PLAYS} videos already"),
                )
                .with_hint("stop one of them, or try again in a minute"));
            };
            inner.live.remove(&oldest);
        }
        let grid = inner.grids.get(&asked.play);
        let play = Play {
            id,
            index,
            audio: asked.audio,
            picture: asked.picture,
            program,
            url,
            media,
            duration,
            pacing,
            // A play resumed at its very end starts in its last segment, where ffmpeg still writes a picture.
            begin: if t.is_finite() { t.clamp(0.0, (duration - SEGMENT).max(0.0)) } else { 0.0 },
            key: asked.play.clone(),
            grid,
            opening: None,
            run: None,
            store: root.join(format!("{}.store", asked.play)),
            name,
            last: grid.map_or(0, |grid| grid.nearest(if t.is_finite() { t } else { 0.0 })),
            asks: 0,
            seen: Instant::now(),
            _grant: grant,
            _open: open,
        };
        inner.live.insert(asked.play.clone(), play);
        Ok(())
    }
}

impl Play {
    fn belongs(&self, asked: &Asked) -> Result<(), Error> {
        if (self.id, self.index, self.audio, self.picture) == (asked.id, asked.index, asked.audio, asked.picture) {
            return Ok(());
        }
        Err(Error::new(ErrorCode::Usage, format!("play {} streams another file or track", asked.play)))
    }

    /// Takes the grid the first run laid once its first fragment arrives.
    fn tick(&mut self, grids: &mut Kept<String, Grid>) {
        if self.grid.is_some() {
            return;
        }
        let Some(run) = &mut self.run else { return };
        let Some((grid, start)) = run.progress.lock().expect("no holder panics").grid else { return };
        let opening = grid.at(start);
        run.from = Some(opening);
        (self.grid, self.opening, self.last) = (Some(grid), Some(opening), opening);
        grids.put(self.key.clone(), grid);
    }

    fn stored(&self, n: u32) -> PathBuf {
        self.store.join(format!("{n}.m4s"))
    }

    /// Waits for the first fragment of the run, which lays the grid and finishes the init segment.
    fn first_file(&self) -> Next {
        let Some(run) = &self.run else { return Next::Start(self.last) };
        match run.seen().exit {
            None => Next::Wait,
            Some(true) => Next::Fail(Error::internal(format!("ffmpeg wrote no video of {}", self.name))),
            Some(false) => Next::Fail(run.failure()),
        }
    }

    fn init(&self) -> Option<PathBuf> {
        let init = self.store.join("init.mp4");
        init.exists().then_some(init)
    }

    fn segment(&self, n: u32) -> Next {
        match segment(&self.stored(n), self.run.as_ref().map(Run::seen), self.grid, n) {
            Next::Failed => Next::Fail(self.run.as_ref().map_or_else(|| ended_early(None), Run::failure)),
            next => next,
        }
    }

    /// Stops the running ffmpeg, if any, and starts one that stores segment `n` and those after.
    fn start(&mut self, n: u32) -> Result<(), Error> {
        self.stop();
        std::fs::create_dir_all(&self.store)
            .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot make {}: {e}", self.store.display())))?;
        let (at, from) = match self.grid {
            // From the segment before when that one is missing too: a moment early in `n` can be in
            // the fragment of the keyframe before it.
            Some(grid) => {
                let from = if n > 0 && !self.stored(n - 1).exists() { n - 1 } else { n };
                (grid.start(from), Some(from))
            }
            None => (self.begin, None),
        };
        let lines = self.grid.map_or(at, |grid| grid.line(at));
        let (audio, picture) = (self.audio, self.picture);
        let args = ffmpeg::hls(&self.url, &self.media, at, lines, audio, picture, Encoder::of_host(), self.pacing);
        let mut child = tokio::process::Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| crate::ffmpeg::cannot_run(&self.program, &e))?;
        log(&format!("play {} of {}: ffmpeg starts at {at:.3} s", self.key, self.name));
        let complaint = Arc::new(Mutex::new(Vec::new()));
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let kept = complaint.clone();
        let heard = tokio::spawn(async move {
            let mut buf = [0; 1024];
            while let Ok(read @ 1..) = stderr.read(&mut buf).await {
                let mut kept = kept.lock().expect("no holder panics");
                if kept.len() < COMPLAINT {
                    kept.extend_from_slice(&buf[..read]);
                }
            }
        });
        let progress = Arc::new(Mutex::new(Progress::default()));
        // The first run is let read until the grid it lays says where the player is.
        let (allowed, watching) = watch::channel(from.map_or(u32::MAX, |from| self.last.max(from) + AHEAD as u32));
        // A run on the grid keeps no fragment from before where it was started: that one lacks the
        // sound from the keyframe to there. The first run keeps its first, where the grid is laid.
        let splitter = Splitter::new(self.grid, self.duration, from.map(|_| at));
        let (stop, stopped) = oneshot::channel();
        let store = self.store.clone();
        tokio::spawn(convert(child, heard, splitter, store, progress.clone(), watching, stopped));
        self.run = Some(Run { _stop: stop, from, progress, allowed, complaint });
        Ok(())
    }

    fn stop(&mut self) {
        self.run = None;
    }

    /// Keeps the stretch ahead of the player stored: ffmpeg goes on, waits, stops, or starts where
    /// that stretch ends.
    fn steer(&mut self) {
        let Some(grid) = self.grid else { return };
        let end = grid.count().min(self.last + AHEAD as u32 + 1);
        let gap = (self.last..end).find(|n| !self.stored(*n).exists());
        let writing = match &self.run {
            None => None,
            Some(run) => {
                let seen = run.seen();
                // A finished or failed run is left to the player's requests, which say so.
                let (None, Some(from)) = (seen.exit, seen.from) else { return };
                let allowed = self.last + AHEAD as u32;
                run.allowed.send_if_modified(|was| std::mem::replace(was, allowed) != allowed);
                let next = seen.newest.map_or(from, |newest| newest + 1);
                Some(Writing { next, stored: self.stored(next).exists() })
            }
        };
        match steering(self.last, gap, writing) {
            Steer::Keep => {}
            Steer::Stop => self.stop(),
            Steer::Start(n) => {
                if let Err(e) = self.start(n) {
                    log(&format!("play {} of {}: {}", self.key, self.name, e.message));
                }
            }
        }
    }

    /// Deletes stored segments farthest from the player until `bytes` are freed, and says how many were.
    fn evict(&mut self, bytes: u64) -> u64 {
        let Ok(entries) = std::fs::read_dir(&self.store) else { return 0 };
        let stored: Vec<(u32, u64)> = entries
            .flatten()
            .filter_map(|entry| {
                let n = entry.file_name().to_str()?.strip_suffix(".m4s")?.parse().ok()?;
                Some((n, entry.metadata().ok()?.len()))
            })
            .collect();
        let mut freed = 0;
        for (n, size) in farthest(&stored, self.last, bytes) {
            if std::fs::remove_file(self.stored(n)).is_ok() {
                freed += size;
            }
        }
        freed
    }
}

impl Drop for Play {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// How to answer a player asking for segment `n`, stored at `path`. Waits only for a segment the
/// running ffmpeg stores soon.
fn segment(path: &Path, run: Option<Seen>, grid: Option<Grid>, n: u32) -> Next {
    if path.exists() {
        return Next::Serve(path.to_path_buf());
    }
    let Some(run) = run else { return Next::Start(n) };
    // Before what this run stores, or stored and since deleted for room.
    if run.from.is_some_and(|from| n < from) || run.newest.is_some_and(|newest| n <= newest) {
        return Next::Start(n);
    }
    let next = run.newest.map_or(run.from.unwrap_or(0), |newest| newest + 1);
    match run.exit {
        None if grid.is_none() || n <= next + NEAR as u32 => Next::Wait,
        None => Next::Start(n),
        Some(true) => Next::Fail(ended_early(grid.map(|grid| grid.start(n)))),
        Some(false) => Next::Failed,
    }
}

/// What to do with ffmpeg, given the player's segment `last` and `gap`, the first segment from
/// there that is not stored within `AHEAD`.
fn steering(last: u32, gap: Option<u32>, writing: Option<Writing>) -> Steer {
    let filling = writing
        .as_ref()
        .is_some_and(|writing| gap.is_some_and(|gap| writing.next <= gap && gap - writing.next <= NEAR as u32));
    if let Some(gap) = gap
        && gap <= last + RESUME as u32
        && !filling
    {
        return Steer::Start(gap);
    }
    let Some(writing) = writing else { return Steer::Keep };
    if !filling && (writing.stored || gap.is_some_and(|gap| writing.next < gap)) {
        return Steer::Stop;
    }
    Steer::Keep
}

/// The stored segments, of `(n, bytes)`, to delete to free `bytes`: farthest from `last` first,
/// never those just behind or ahead of it.
fn farthest(stored: &[(u32, u64)], last: u32, bytes: u64) -> Vec<(u32, u64)> {
    let spared = last.saturating_sub(BEHIND as u32)..=last + AHEAD as u32;
    let mut far: Vec<(u32, u64)> = stored.iter().copied().filter(|(n, _)| !spared.contains(n)).collect();
    far.sort_by_key(|(n, _)| std::cmp::Reverse(n.abs_diff(last)));
    let mut freed = 0;
    far.into_iter()
        .take_while(|(_, size)| {
            let more = freed < bytes;
            freed += size;
            more
        })
        .collect()
}

impl Run {
    fn seen(&self) -> Seen {
        let progress = self.progress.lock().expect("no holder panics");
        Seen { from: self.from, newest: progress.newest, exit: progress.exit }
    }

    fn failure(&self) -> Error {
        if let Some(broken) = &self.progress.lock().expect("no holder panics").broken {
            return Error::internal(format!("ffmpeg wrote video the engine cannot read: {broken}"));
        }
        let complaint = String::from_utf8_lossy(&self.complaint.lock().expect("no holder panics")).into_owned();
        Error::internal(format!("ffmpeg cannot convert this file: {}", crate::ffmpeg::complaint(&complaint)))
    }
}

/// Reads what ffmpeg writes into the store, segment by segment, while the play allows. Stopping
/// reading holds ffmpeg, whose writes wait on the pipe. Kills ffmpeg once the run is dropped.
async fn convert(
    mut child: Child,
    heard: JoinHandle<()>,
    mut splitter: Splitter,
    store: PathBuf,
    progress: Arc<Mutex<Progress>>,
    mut allowed: watch::Receiver<u32>,
    stopped: oneshot::Receiver<()>,
) {
    let mut out = child.stdout.take().expect("stdout is piped");
    let read = async {
        let mut buf = vec![0; 64 * 1024];
        loop {
            let limit = *allowed.borrow_and_update();
            let read = if splitter.held(limit) {
                if allowed.changed().await.is_err() {
                    return None;
                }
                0
            } else {
                match out.read(&mut buf).await {
                    Ok(0) | Err(_) => return None,
                    Ok(read) => read,
                }
            };
            let limit = *allowed.borrow();
            match splitter.feed(&buf[..read], limit) {
                Ok(pieces) => keep(&store, &progress, pieces).await,
                Err(broken) => return Some(broken),
            }
        }
    };
    let broken = tokio::select! {
        broken = read => broken,
        _ = stopped => {
            let _ = child.kill().await;
            return;
        }
    };
    if broken.is_some() {
        let _ = child.start_kill();
    }
    let ok = child.wait().await.is_ok_and(|status| status.success()) && broken.is_none();
    if ok {
        keep(&store, &progress, splitter.finish()).await;
    }
    let _ = heard.await;
    let mut progress = progress.lock().expect("no holder panics");
    (progress.exit, progress.broken) = (Some(ok), broken);
}

/// Writes what the splitter made to the store. A segment stored already stays, since the player
/// may have it, and any run's is the same.
async fn keep(store: &Path, progress: &Mutex<Progress>, pieces: Vec<Piece>) {
    for piece in pieces {
        let (path, bytes) = match piece {
            Piece::Grid(grid, start) => {
                progress.lock().expect("no holder panics").grid = Some((grid, start));
                continue;
            }
            Piece::Init(bytes) => (store.join("init.mp4"), bytes),
            Piece::Segment(n, bytes) => (store.join(format!("{n}.m4s")), bytes),
        };
        // Whole or not at all: a player reads it as soon as it is there.
        if !path.exists() {
            let part = path.with_extension("part");
            if tokio::fs::write(&part, &bytes).await.is_ok() {
                let _ = tokio::fs::rename(&part, &path).await;
            }
        }
        // Only once it is there, so the play never takes a segment for stored before it is.
        if let Some(n) = path.file_stem().and_then(|stem| stem.to_str()?.parse().ok()) {
            let mut progress = progress.lock().expect("no holder panics");
            progress.newest = progress.newest.max(Some(n));
        }
    }
}

fn ended_early(at: Option<f64>) -> Error {
    let message = match at {
        Some(at) => format!("the video stream ended before {at:.0} s"),
        None => "this stream has ended".to_string(),
    };
    Error::new(ErrorCode::NotFound, message).with_hint("the file may be damaged, or ffmpeg cannot read past this point")
}

/// Empties `folder`, which an earlier run of this engine may have left, and makes it for this
/// user alone.
fn made(folder: &Path) -> Result<(), Error> {
    let _ = std::fs::remove_dir_all(folder);
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(folder)
        .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot make {}: {e}", folder.display())))
}

/// Drops idle plays and keeps each running ffmpeg near its player, until the engine stops.
async fn tidy(plays: Weak<Mutex<Inner>>) {
    loop {
        tokio::time::sleep(TIDY_EVERY).await;
        let Some(plays) = plays.upgrade() else { return };
        let mut inner = plays.lock().expect("no holder panics");
        let Inner { folder, live, grids, .. } = &mut *inner;
        live.retain(|key, play| {
            if play.seen.elapsed() < IDLE {
                return true;
            }
            if let Some(grid) = play.grid {
                grids.put(key.clone(), grid);
            }
            false
        });
        for play in live.values_mut() {
            play.tick(grids);
            play.steer();
        }
        // Stored segments stay until the disk runs low.
        if let Ok(space) = RealDisk.space(folder) {
            let mut short = crate::disk::reserve(space.total).saturating_sub(space.free);
            for play in live.values_mut() {
                if short == 0 {
                    break;
                }
                short = short.saturating_sub(play.evict(short));
            }
        }
    }
}

/// What the splitter makes of ffmpeg's output.
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Piece {
    /// `ftyp` and `moov`, which every segment plays with.
    Init(Vec<u8>),
    /// The grid the first run lays at its first fragment, and where that starts.
    Grid(Grid, f64),
    Segment(u32, Vec<u8>),
}

/// Splits fragmented MP4, a fragment at each keyframe, into the grid's segments. A segment holds
/// the fragments whose picture starts in it, so it is the same whichever run wrote it, and runs
/// started anywhere fit together.
struct Splitter {
    grid: Option<Grid>,
    duration: f64,
    /// Fragments starting before this are dropped.
    from: Option<f64>,
    /// The last fragment dropped, which plays in segments from `from` up to the first keyframe.
    lead: Option<Vec<u8>>,
    /// Bytes not yet a whole box.
    pending: Vec<u8>,
    head: Vec<u8>,
    /// The picture track's timescale.
    scale: Option<u64>,
    /// A `moof` waiting for its `mdat`, and when its picture starts.
    moof: Option<(f64, Vec<u8>)>,
    /// The segment being gathered, and the first.
    slot: Option<u32>,
    first: Option<u32>,
    segment: Vec<u8>,
}

impl Splitter {
    fn new(grid: Option<Grid>, duration: f64, from: Option<f64>) -> Self {
        Self {
            grid,
            duration,
            from,
            lead: None,
            pending: Vec::new(),
            head: Vec::new(),
            scale: None,
            moof: None,
            slot: None,
            first: None,
            segment: Vec::new(),
        }
    }

    /// Whether it gathers a segment past `allowed`, the last it may begin, and reads no further.
    /// Until the play says, that is `AHEAD` past its first.
    fn held(&self, allowed: u32) -> bool {
        let allowed = match allowed {
            u32::MAX => self.first.map_or(u32::MAX, |first| first + AHEAD as u32),
            allowed => allowed,
        };
        self.slot.is_some_and(|slot| slot > allowed)
    }

    /// Takes `bytes` and what it held, up to the segment past `allowed`.
    fn feed(&mut self, bytes: &[u8], allowed: u32) -> Result<Vec<Piece>, String> {
        self.pending.extend_from_slice(bytes);
        let mut pieces = Vec::new();
        let mut at = 0;
        while !self.held(allowed)
            && let Some((kind, head, size)) = header(&self.pending[at..])?
        {
            if self.pending.len() - at < size {
                break;
            }
            let whole = self.pending[at..at + size].to_vec();
            at += size;
            self.take(&kind, whole, head, &mut pieces)?;
        }
        self.pending.drain(..at);
        Ok(pieces)
    }

    fn take(&mut self, kind: &[u8; 4], whole: Vec<u8>, head: usize, pieces: &mut Vec<Piece>) -> Result<(), String> {
        match kind {
            b"ftyp" | b"moov" => {
                if kind == b"moov" {
                    self.scale = picture_scale(&whole[head..]);
                }
                self.head.extend_from_slice(&whole);
            }
            b"moof" => {
                if !self.head.is_empty() {
                    pieces.push(Piece::Init(std::mem::take(&mut self.head)));
                }
                let scale = self.scale.ok_or("a fragment came before the track list")?;
                let start = picture_start(&whole[head..], scale).ok_or("a fragment holds no picture")?;
                self.moof = Some((start, whole));
            }
            b"mdat" => {
                if let Some((start, mut fragment)) = self.moof.take() {
                    fragment.extend_from_slice(&whole);
                    self.fragment(start, fragment, pieces);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn fragment(&mut self, start: f64, bytes: Vec<u8>, pieces: &mut Vec<Piece>) {
        let grid = match self.grid {
            Some(grid) => grid,
            None => {
                let grid = Grid::new(start, self.duration);
                pieces.push(Piece::Grid(grid, start));
                *self.grid.insert(grid)
            }
        };
        if self.from.is_some_and(|from| start < from - 0.001) {
            self.lead = Some(bytes);
            return;
        }
        let slot = grid.at(start);
        match self.slot {
            Some(current) if slot <= current => self.segment.extend_from_slice(&bytes),
            Some(current) => {
                // A segment with no keyframe of its own plays the one before, which runs over it.
                let done = std::mem::replace(&mut self.segment, bytes);
                pieces.extend((current..slot).map(|n| Piece::Segment(n, done.clone())));
                self.slot = Some(slot);
            }
            None => {
                pieces.extend(self.led(grid, slot, &bytes));
                (self.slot, self.first, self.segment) = (Some(slot), Some(slot), bytes);
            }
        }
    }

    /// Segments from where the run was started up to `slot` with no keyframe of their own, which
    /// play the keyframe before, or the first after when the video starts later. Its sound starts
    /// late, but only where no earlier run stored them.
    fn led(&mut self, grid: Grid, slot: u32, first: &[u8]) -> Vec<Piece> {
        let Some(from) = self.from else { return Vec::new() };
        let lead = self.lead.take().unwrap_or_else(|| first.to_vec());
        (grid.at(from)..slot).map(|n| Piece::Segment(n, lead.clone())).collect()
    }

    /// The last segment, which runs to the end, once ffmpeg finished.
    fn finish(&mut self) -> Vec<Piece> {
        match (self.slot, self.grid) {
            (Some(slot), Some(grid)) => (slot..grid.count()).map(|n| Piece::Segment(n, self.segment.clone())).collect(),
            (None, Some(grid)) if self.lead.is_some() => self.led(grid, grid.count(), &[]),
            _ => Vec::new(),
        }
    }
}

/// The type, header length and whole length of the box `data` starts with, once its header is there.
fn header(data: &[u8]) -> Result<Option<([u8; 4], usize, usize)>, String> {
    if data.len() < 8 {
        return Ok(None);
    }
    let kind: [u8; 4] = data[4..8].try_into().expect("four bytes");
    let (head, size) = match uint(&data[..4]) {
        1 if data.len() < 16 => return Ok(None),
        1 => (16, uint(&data[8..16])),
        size => (8, size),
    };
    let size = usize::try_from(size).map_err(|_| format!("a {} box is too large", String::from_utf8_lossy(&kind)))?;
    if size < head {
        return Err(format!("a {} box has no length", String::from_utf8_lossy(&kind)));
    }
    Ok(Some((kind, head, size)))
}

/// The timescale of track 1, the picture, in a `moov`'s contents.
fn picture_scale(moov: &[u8]) -> Option<u64> {
    children(moov, b"trak").find_map(|trak| {
        let tkhd = child(trak, b"tkhd")?;
        let id = uint(tkhd.get(if tkhd.first()? == &1 { 20..24 } else { 12..16 })?);
        let mdhd = child(child(trak, b"mdia")?, b"mdhd")?;
        let scale = uint(mdhd.get(if mdhd.first()? == &1 { 20..24 } else { 12..16 })?);
        (id == 1 && scale > 0).then_some(scale)
    })
}

/// When the picture of a `moof`'s contents starts, in seconds.
fn picture_start(moof: &[u8], scale: u64) -> Option<f64> {
    children(moof, b"traf").find_map(|traf| {
        let id = uint(child(traf, b"tfhd")?.get(4..8)?);
        let tfdt = child(traf, b"tfdt")?;
        let base = uint(tfdt.get(if tfdt.first()? == &1 { 4..12 } else { 4..8 })?);
        (id == 1).then(|| base as f64 / scale as f64)
    })
}
fn uint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b))
}

/// The boxes directly inside `data`: each one's type and contents.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = uint(data.get(..4)?);
        let kind = data.get(4..8)?;
        let (head, size) = match size {
            0 => (8, data.len() as u64),
            1 => (16, uint(data.get(8..16)?)),
            size => (8, size),
        };
        let size = usize::try_from(size).ok().filter(|size| *size >= head && *size <= data.len())?;
        let body = &data[head..size];
        data = &data[size..];
        Some((kind, body))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(data, kind).next()
}

fn children<'a>(data: &'a [u8], kind: &[u8; 4]) -> impl Iterator<Item = &'a [u8]> {
    boxes(data).filter(move |(found, _)| *found == kind).map(|(_, body)| body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_route_names_the_file_its_tracks_the_play_and_the_part() {
        let asked = parse(&format!("{ID}/2/d-copy/play-12ab/index.m3u8")).unwrap();
        assert_eq!(
            (asked.index, asked.audio, asked.picture, asked.play.as_str(), asked.part),
            (2, None, Picture::Copy, "play-12ab", Part::Playlist)
        );
        let asked = parse(&format!("{ID}/0/3-h264/abcdefgh/17.m4s")).unwrap();
        assert_eq!((asked.audio, asked.picture, asked.part), (Some(3), Picture::H264, Part::Segment(17)));
        assert_eq!(parse(&format!("{ID}/0/3-h264/abcdefgh/init.mp4")).unwrap().part, Part::Init);

        let refused = [
            format!("{ID}/0/d-vp9/abcdefgh/index.m3u8"),
            format!("{ID}/0/x-copy/abcdefgh/index.m3u8"),
            format!("{ID}/0/d-copy/short/index.m3u8"),
            format!("{ID}/0/d-copy/../../etc/index.m3u8"),
            format!("{ID}/0/d-copy/abcdefgh/seg.ts"),
            "film/0/d-copy/abcdefgh/index.m3u8".to_string(),
        ];
        let codes = refused.map(|route| parse(&route).unwrap_err().code);
        use ErrorCode::*;
        assert_eq!(codes, [Usage, Usage, Usage, NotFound, NotFound, InvalidRef]);
    }

    #[test]
    fn a_grid_starts_a_segment_where_the_first_ffmpeg_began() {
        let grid = Grid::new(22.5, 30.0);
        let starts: Vec<f64> = (0..grid.count()).map(|n| grid.start(n)).collect();
        assert_eq!(starts, [0.0, 2.5, 6.5, 10.5, 14.5, 18.5, 22.5, 26.5]);
        assert_eq!(grid.nearest(22.4), 6);
        assert_eq!(grid.nearest(24.0), 6);
        assert_eq!(grid.nearest(25.0), 7);
        assert_eq!(grid.nearest(1.0), 0);
        assert_eq!(grid.nearest(500.0), 7);

        let grid = Grid::new(8.2, 8.6);
        assert_eq!(grid.count(), 2, "a last segment under half a second joins the one before");
        assert!((grid.start(1) - 4.2).abs() < 1e-9 && grid.end(1) == 8.6);
    }

    #[test]
    fn a_playlist_lists_every_segment_and_where_to_begin() {
        let playlist = Grid::new(0.0, 9.5).playlist(Picture::H264, 0.0);
        assert_eq!(
            playlist,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:5\n\
             #EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-START:TIME-OFFSET=0.000,PRECISE=YES\n#EXT-X-MAP:URI=\"init.mp4\"\n\
             #EXTINF:4.000,\n0.m4s\n#EXTINF:4.000,\n1.m4s\n#EXTINF:1.500,\n2.m4s\n#EXT-X-ENDLIST\n"
        );
        let copied = Grid::new(20.0, 60.0).playlist(Picture::Copy, 20.0);
        assert!(!copied.contains("INDEPENDENT"), "{copied}");
        assert!(copied.contains("#EXT-X-START:TIME-OFFSET=20.000,PRECISE=YES\n"), "{copied}");
    }

    fn mp4_box(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body: Vec<u8> = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
    }

    fn track(id: u32, scale: u32) -> Vec<u8> {
        let tkhd = mp4_box(b"tkhd", &[&[0; 12], &id.to_be_bytes(), &[0; 4]]);
        let mdhd = mp4_box(b"mdhd", &[&[0; 12], &scale.to_be_bytes(), &[0; 8]]);
        mp4_box(b"trak", &[&tkhd, &mp4_box(b"mdia", &[&mdhd])])
    }

    fn fragment(id: u32, base: u64) -> Vec<u8> {
        let tfhd = mp4_box(b"tfhd", &[&[0, 2, 0, 0], &id.to_be_bytes()]);
        let tfdt = mp4_box(b"tfdt", &[&[1, 0, 0, 0], &base.to_be_bytes()]);
        mp4_box(b"traf", &[&tfhd, &tfdt])
    }

    fn says(next: Next) -> String {
        match next {
            Next::Serve(path) => format!("serve {}", path.file_name().unwrap().to_string_lossy()),
            Next::Wait => "wait".into(),
            Next::Start(n) => format!("start {n}"),
            Next::Fail(error) => format!("fail {:?}", error.code),
            Next::Failed => "failed".into(),
            Next::List(..) => "list".into(),
        }
    }

    #[test]
    fn a_stored_segment_is_served_and_a_missing_one_waited_for_only_while_ffmpeg_stores_it_soon() {
        let grid = Some(Grid::new(0.0, 5400.0));
        let store = tempfile::tempdir().unwrap();
        std::fs::write(store.path().join("30.m4s"), b"").unwrap();
        let ask = |run: Option<Seen>, n: u32| says(segment(&store.path().join(format!("{n}.m4s")), run, grid, n));
        let run = |from: Option<u32>, newest: Option<u32>, exit: Option<bool>| Some(Seen { from, newest, exit });

        assert_eq!(ask(None, 30), "serve 30.m4s", "whichever run stored it");
        assert_eq!(ask(None, 31), "start 31");

        // ffmpeg began at 0 and stored up to 50.
        let playing = run(Some(0), Some(50), None);
        assert_eq!(ask(playing, 30), "serve 30.m4s");
        assert_eq!(ask(playing, 53), "wait", "ffmpeg stores it soon");
        assert_eq!(ask(playing, 60), "start 60", "too far ahead to wait for");
        assert_eq!(ask(playing, 5), "start 5", "deleted for room, never to be stored again");
        let finished = run(Some(0), Some(50), Some(true));
        assert_eq!(ask(finished, 5), "start 5");
        assert_eq!(ask(finished, 60), "fail NotFound", "a run that finished stored all there is");
        assert_eq!(ask(run(Some(0), Some(50), Some(false)), 60), "failed");

        let seek = run(Some(100), None, None);
        assert_eq!(ask(seek, 98), "start 98", "before where this run stores from");
        assert_eq!((ask(seek, 103), ask(seek, 110)), ("wait".into(), "start 110".into()));
        let first = Some(Seen { from: None, newest: None, exit: None });
        assert_eq!(says(segment(&store.path().join("0.m4s"), first, None, 0)), "wait", "the grid is not laid yet");
    }

    #[test]
    fn ffmpeg_keeps_the_stretch_ahead_of_the_player_stored() {
        let at = |next: u32, stored: bool| Some(Writing { next, stored });
        use Steer::*;
        let cases = [
            (steering(10, Some(20), at(20, false)), Keep, "it stores the gap"),
            (steering(10, Some(56), at(56, false)), Keep, "far ahead, where the engine waits to read it"),
            (steering(10, None, at(80, false)), Keep, "all ahead is stored"),
            (steering(10, Some(12), at(300, false)), Start(12), "it stores elsewhere after a seek back"),
            (steering(10, Some(12), None), Start(12), "none runs"),
            (steering(10, Some(60), None), Keep, "enough is stored ahead"),
            (steering(10, Some(10), at(8, true)), Keep, "it began just before the gap"),
            (steering(10, Some(60), at(5, false)), Stop, "it stores behind the player"),
            (steering(10, Some(60), at(30, true)), Stop, "it stores what an earlier run stored"),
            (steering(10, None, at(40, true)), Stop, "it reached what an earlier run stored"),
        ];
        for (steer, want, why) in cases {
            assert_eq!(steer, want, "{why}");
        }
    }

    #[test]
    fn room_comes_from_the_segments_farthest_from_the_player() {
        let stored: Vec<(u32, u64)> = (0..200).map(|n| (n, 10)).collect();
        let deleted: Vec<u32> = farthest(&stored, 100, 35).into_iter().map(|(n, _)| n).collect();
        assert_eq!(deleted, [0, 1, 199, 2]);
        let all: Vec<u32> = farthest(&stored, 100, u64::MAX).into_iter().map(|(n, _)| n).collect();
        assert_eq!(all.len(), 200 - 61, "those just behind and ahead of the player stay");
        assert!(all.iter().all(|n| !(85..=145).contains(n)));
    }

    fn init() -> Vec<u8> {
        [mp4_box(b"ftyp", &[b"iso5"]), mp4_box(b"moov", &[&track(2, 48_000), &track(1, 1000)])].concat()
    }

    /// A keyframe's fragment at `ms` milliseconds, its sound a little before.
    fn keyframe(ms: u64) -> Vec<u8> {
        let moof = mp4_box(b"moof", &[&mp4_box(b"mfhd", &[&[0; 8]]), &fragment(2, ms * 48 - 960), &fragment(1, ms)]);
        [moof, mp4_box(b"mdat", &[&ms.to_be_bytes()])].concat()
    }

    /// What the splitter makes of `bytes` fed in small pieces, as a pipe gives them, and of ffmpeg's end.
    fn split(mut splitter: Splitter, bytes: &[u8]) -> Vec<Piece> {
        let mut pieces: Vec<Piece> =
            bytes.chunks(7).flat_map(|chunk| splitter.feed(chunk, u32::MAX).unwrap()).collect();
        pieces.extend(splitter.finish());
        pieces
    }

    #[test]
    fn the_first_ffmpeg_lays_the_grid_at_its_first_keyframe_and_its_fragments_fill_segments() {
        let stream = [init(), keyframe(2000), keyframe(5000), keyframe(6000), keyframe(13_000), keyframe(15_000)];
        let grid = Grid::new(2.0, 22.0);
        assert_eq!((grid.start(1), grid.start(2), grid.start(5), grid.count()), (2.0, 6.0, 18.0, 6));
        assert_eq!(
            split(Splitter::new(None, 22.0, None), &stream.concat()),
            [
                Piece::Init(init()),
                Piece::Grid(grid, 2.0),
                Piece::Segment(1, [keyframe(2000), keyframe(5000)].concat()),
                Piece::Segment(2, keyframe(6000)),
                Piece::Segment(3, keyframe(13_000)),
                Piece::Segment(4, keyframe(15_000)),
                Piece::Segment(5, keyframe(15_000)),
            ],
            "the last keyframe plays to the end"
        );
    }

    #[test]
    fn a_later_ffmpeg_stores_the_same_segments_from_where_it_was_started() {
        let grid = Grid::new(2.0, 22.0);
        let stream = [init(), keyframe(6000), keyframe(14_500), keyframe(15_000), keyframe(22_000)];
        let pieces = split(Splitter::new(Some(grid), 22.0, Some(grid.start(3))), &stream.concat());
        let later = [keyframe(14_500), keyframe(15_000)].concat();
        assert_eq!(
            pieces,
            [
                Piece::Init(init()),
                Piece::Segment(3, keyframe(6000)),
                Piece::Segment(4, later.clone()),
                Piece::Segment(5, keyframe(22_000)),
            ],
            "segment 3 has no keyframe of its own, so it plays the one before"
        );

        let mut splitter = Splitter::new(Some(grid), 22.0, None);
        assert_eq!(splitter.feed(&keyframe(2000), 9).unwrap_err(), "a fragment came before the track list");
        let mut splitter = Splitter::new(Some(grid), 22.0, None);
        assert_eq!(splitter.feed(&[0, 0, 0, 4, b'm', b'o', b'o', b'v'], 9).unwrap_err(), "a moov box has no length");
    }

    #[test]
    fn the_splitter_reads_no_further_than_the_play_allows() {
        let grid = Grid::new(2.0, 22.0);
        let stream = [init(), keyframe(2000), keyframe(6000), keyframe(10_000), keyframe(14_000)].concat();
        let mut splitter = Splitter::new(Some(grid), 22.0, None);
        let pieces = splitter.feed(&stream, 1).unwrap();
        assert_eq!(pieces, [Piece::Init(init()), Piece::Segment(1, keyframe(2000))]);
        assert!(splitter.held(1), "it began segment 2, past what it may");
        assert_eq!(splitter.feed(&[], 2).unwrap(), [Piece::Segment(2, keyframe(6000))]);
        assert_eq!(splitter.feed(&[], u32::MAX).unwrap(), [Piece::Segment(3, keyframe(10_000))]);
        assert!(!splitter.held(u32::MAX), "until the play says, 45 past its first");
    }
}
