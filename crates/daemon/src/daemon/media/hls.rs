//! HLS of a video converted for the browser. The engine writes the playlist from the video's
//! duration, and one ffmpeg per play writes the segments as the player asks for them.
//!
//! Segments run `SEGMENT` seconds on a grid anchored where the play's first ffmpeg began. A player
//! places the first segment it reads at the time the playlist gives it, so that segment starting
//! exactly there keeps the player's clock on the file's own timestamps. A later ffmpeg, started by a
//! seek, begins at a keyframe that may fall between grid lines. Its files are numbered by the grid
//! line nearest where each starts.
//!
//! What every run writes moves to one store per play, named by the grid, so a seek back plays what
//! was converted. ffmpeg keeps the stretch ahead of the player stored: it is paused far ahead, and
//! another starts where the stored stretch ends. Stored segments farthest from the player are
//! deleted only when the disk runs low. With a copied picture, a later run's files start off the
//! grid, so where they meet an earlier run's, the player drops the picture until the next keyframe,
//! which can be seconds away.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Child;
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
/// Bytes of a segment read to find where it starts: its `moof` comes first.
const HEAD: u64 = 1024 * 1024;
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
    /// Where the runs write, in the engine's state folder.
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
    runs: u64,
    root: PathBuf,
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

/// One ffmpeg, writing to a folder of its own so nothing a stopped one writes late mixes in. What
/// it writes moves to the play's store.
struct Run {
    child: Option<Child>,
    dir: PathBuf,
    /// ffmpeg's number for its first file.
    first: u32,
    /// The segment the player asked for that started this run.
    sought: Option<u32>,
    /// What turns ffmpeg's number for a file into the segment it is, once the first file is written.
    shift: Option<i64>,
    /// ffmpeg's number for the newest file moved to the store.
    newest: Option<i64>,
    complaint: Arc<Mutex<Vec<u8>>>,
    /// All ffmpeg printed is read, so a failure's reason is whole.
    heard: Arc<AtomicBool>,
    /// Whether ffmpeg succeeded, once it exited.
    exit: Option<bool>,
    /// ffmpeg is paused far ahead of the player.
    paused: bool,
}

enum Next {
    List(Grid, Picture, f64),
    Serve(PathBuf),
    Wait,
    Start(u32),
    Fail(Error),
}

/// What to do with ffmpeg so the stretch ahead of the player is stored.
#[derive(Debug, PartialEq)]
enum Steer {
    Keep,
    Pause,
    Resume,
    Stop,
    Start(u32),
}

/// Where a running ffmpeg writes next, by the grid.
struct Writing {
    next: u32,
    /// Its first file is written, so `next` is exact. Before, it is where the run was started.
    started: bool,
    /// An earlier run stored it already.
    stored: bool,
    paused: bool,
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
            runs: 0,
            store: root.join(format!("{}.store", asked.play)),
            root,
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

    /// Notes whether ffmpeg exited, reads where its first file starts once it is written, and moves
    /// what it wrote to the store.
    fn tick(&mut self, grids: &mut Kept<String, Grid>) {
        let Some(run) = &mut self.run else { return };
        if run.exit.is_none()
            && run.heard.load(Ordering::Acquire)
            && let Some(child) = &mut run.child
            && let Ok(Some(status)) = child.try_wait()
        {
            run.exit = Some(status.success());
        }
        if run.shift.is_none() {
            let first = run.file(i64::from(run.first));
            if !first.exists() {
                return;
            }
            let read = |path: &Path| {
                let mut bytes = Vec::new();
                std::fs::File::open(path).and_then(|file| file.take(HEAD).read_to_end(&mut bytes)).ok().map(|_| bytes)
            };
            let real = match (read(&run.dir.join("init.mp4")), read(&first)) {
                (Some(init), Some(segment)) => start_of(&init, &segment),
                _ => None,
            };
            let real = real.unwrap_or_else(|| self.grid.map_or(self.begin, |grid| grid.start(run.first)));
            let grid = match self.grid {
                Some(grid) => grid,
                None => {
                    let grid = Grid::new(real, self.duration);
                    self.opening = Some(grid.nearest(real));
                    self.last = grid.nearest(real);
                    grids.put(self.key.clone(), grid);
                    *self.grid.insert(grid)
                }
            };
            let shift = i64::from(grid.nearest(real)) - i64::from(run.first);
            // A run started for a segment that began past it stores its first file as that segment,
            // which another run would not write either.
            run.shift = Some(if run.sought.is_some() { shift.min(0) } else { shift });
        }
        self.collect();
    }

    /// Moves the files the run wrote whole to the store. A segment stored already stays, since the
    /// player may have it.
    fn collect(&mut self) {
        let Some(run) = &mut self.run else { return };
        let Some(shift) = run.shift else { return };
        let count = self.grid.map_or(0, |grid| i64::from(grid.count()));
        let init = self.store.join("init.mp4");
        if !init.exists() {
            let _ = std::fs::copy(run.dir.join("init.mp4"), &init);
        }
        for file in run.files() {
            let from = run.file(file);
            let n = file + shift;
            let to = self.store.join(format!("{n}.m4s"));
            if !(0..count).contains(&n) || to.exists() || std::fs::rename(&from, &to).is_err() {
                let _ = std::fs::remove_file(&from);
            }
            run.newest = run.newest.max(Some(file));
        }
    }

    fn stored(&self, n: u32) -> PathBuf {
        self.store.join(format!("{n}.m4s"))
    }

    /// Waits for the first file of the run, which fixes the grid and finishes the init segment.
    fn first_file(&self) -> Next {
        match &self.run {
            None => Next::Start(self.last),
            Some(run) => match run.exit {
                None => Next::Wait,
                Some(true) => Next::Fail(Error::internal(format!("ffmpeg wrote no video of {}", self.name))),
                Some(false) => Next::Fail(run.failure()),
            },
        }
    }

    fn init(&self) -> Option<PathBuf> {
        let init = self.store.join("init.mp4");
        init.exists().then_some(init)
    }

    fn segment(&self, n: u32) -> Next {
        segment(&self.stored(n), self.run.as_ref(), self.grid, n)
    }

    /// Stops the running ffmpeg, if any, and starts one at segment `n`.
    fn start(&mut self, n: u32) -> Result<(), Error> {
        self.collect();
        self.stop();
        let (at, first, sought) = match self.grid {
            Some(grid) => (grid.start(n), n, Some(n)),
            None => (self.begin, 0, None),
        };
        self.runs += 1;
        let dir = self.root.join(format!("{}.{}", self.key, self.runs));
        for dir in [&self.store, &dir] {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot make {}: {e}", dir.display())))?;
        }
        let args = ffmpeg::hls(
            &self.url,
            &self.media,
            at,
            first,
            self.audio,
            self.picture,
            Encoder::of_host(),
            self.pacing,
            &dir,
        );
        let mut child = tokio::process::Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| crate::ffmpeg::cannot_run(&self.program, &e))?;
        log(&format!("play {} of {}: ffmpeg starts at segment {first}, {at:.3} s", self.key, self.name));
        let complaint = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::new(AtomicBool::new(false));
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let (kept, done) = (complaint.clone(), heard.clone());
        tokio::spawn(async move {
            let mut buf = [0; 1024];
            while let Ok(read @ 1..) = stderr.read(&mut buf).await {
                let mut kept = kept.lock().expect("no holder panics");
                if kept.len() < COMPLAINT {
                    kept.extend_from_slice(&buf[..read]);
                }
            }
            done.store(true, Ordering::Release);
        });
        self.run = Some(Run {
            child: Some(child),
            dir,
            first,
            sought,
            shift: None,
            newest: None,
            complaint,
            heard,
            exit: None,
            paused: false,
        });
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(run) = self.run.take() {
            run.discard();
        }
    }

    /// Keeps the stretch ahead of the player stored: ffmpeg goes on, pauses, stops, or starts where
    /// that stretch ends.
    fn steer(&mut self) {
        let Some(grid) = self.grid else { return };
        let end = grid.count().min(self.last + AHEAD as u32 + 1);
        let gap = (self.last..end).find(|n| !self.stored(*n).exists());
        let writing = match &self.run {
            None => None,
            // A finished or failed run is left to the player's requests, which say so.
            Some(run) if run.exit.is_some() => return,
            Some(run) => {
                let next = match run.shift {
                    Some(shift) => run.newest.unwrap_or(i64::from(run.first) - 1) + 1 + shift,
                    None => i64::from(run.first),
                };
                let next = u32::try_from(next).unwrap_or(0);
                Some(Writing {
                    next,
                    started: run.shift.is_some(),
                    stored: self.stored(next).exists(),
                    paused: run.paused,
                })
            }
        };
        match steering(self.last, gap, writing) {
            Steer::Keep => {}
            Steer::Pause => {
                if let Some(run) = &mut self.run {
                    if run.hold(true) {
                        run.paused = true;
                    } else {
                        // Where ffmpeg cannot be paused, it is stopped, and another starts when needed.
                        log(&format!("play {} of {}: ffmpeg stops far ahead", self.key, self.name));
                        self.collect();
                        self.stop();
                    }
                }
            }
            Steer::Resume => {
                if let Some(run) = &mut self.run
                    && run.hold(false)
                {
                    run.paused = false;
                }
            }
            Steer::Stop => {
                self.collect();
                self.stop();
            }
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
/// running ffmpeg writes next.
fn segment(path: &Path, run: Option<&Run>, grid: Option<Grid>, n: u32) -> Next {
    if path.exists() {
        return Next::Serve(path.to_path_buf());
    }
    let Some(run) = run else { return Next::Start(n) };
    let ended = || Next::Fail(ended_early(grid.map(|grid| grid.start(n))));
    let Some(shift) = run.shift else {
        return match run.exit {
            None if grid.is_none() || near(run.first, n) => Next::Wait,
            None => Next::Start(n),
            Some(true) => ended(),
            Some(false) => Next::Fail(run.failure()),
        };
    };
    let file = i64::from(n) - shift;
    let newest = run.newest.unwrap_or(i64::from(run.first) - 1);
    // Before this run began, or written and since deleted for room.
    if file < i64::from(run.first) || file <= newest {
        return Next::Start(n);
    }
    match run.exit {
        None if file <= newest + NEAR => Next::Wait,
        None => Next::Start(n),
        Some(true) => ended(),
        Some(false) => Next::Fail(run.failure()),
    }
}

/// Whether segment `n` is near enough a run started at `first` to wait for: a copied picture begins
/// at the keyframe before, a few segments earlier.
fn near(first: u32, n: u32) -> bool {
    n.abs_diff(first) <= NEAR as u32
}

/// What to do with ffmpeg, given the player's segment `last` and `gap`, the first segment from
/// there that is not stored within `AHEAD`.
fn steering(last: u32, gap: Option<u32>, writing: Option<Writing>) -> Steer {
    // A run that began at a keyframe a little before the gap writes up to it first. One that has not
    // written yet may begin a little before where it was started.
    let filling = writing.as_ref().is_some_and(|writing| {
        gap.is_some_and(|gap| match writing.started {
            true => writing.next <= gap && gap - writing.next <= NEAR as u32,
            false => near(writing.next, gap),
        })
    });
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
    let lead = writing.next.saturating_sub(last);
    match writing.paused {
        false if lead > AHEAD as u32 => Steer::Pause,
        true if lead <= RESUME as u32 => Steer::Resume,
        _ => Steer::Keep,
    }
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
    fn file(&self, number: i64) -> PathBuf {
        self.dir.join(format!("{number}.m4s"))
    }

    /// ffmpeg's numbers for the files written whole. A file being written has another name until it is.
    fn files(&self) -> Vec<i64> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        entries.flatten().filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".m4s")?.parse().ok()).collect()
    }

    /// Pauses or resumes ffmpeg. Says whether it worked.
    fn hold(&self, paused: bool) -> bool {
        self.child.as_ref().and_then(Child::id).is_some_and(|pid| crate::process::hold(pid, paused))
    }

    fn failure(&self) -> Error {
        let complaint = String::from_utf8_lossy(&self.complaint.lock().expect("no holder panics")).into_owned();
        Error::internal(format!("ffmpeg cannot convert this file: {}", crate::ffmpeg::complaint(&complaint)))
    }

    /// Kills ffmpeg and deletes its folder once it has exited.
    fn discard(self) {
        let Run { child, dir, .. } = self;
        let remove = move || {
            let _ = std::fs::remove_dir_all(&dir);
        };
        match (child, tokio::runtime::Handle::try_current()) {
            (Some(mut child), Ok(runtime)) => {
                let _ = child.start_kill();
                runtime.spawn(async move {
                    let _ = child.wait().await;
                    remove();
                });
            }
            (Some(mut child), Err(_)) => {
                let _ = child.start_kill();
                remove();
            }
            (None, _) => remove(),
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

/// The earliest time, in seconds, any track of the first fragment of `segment` starts at, by the
/// timescales `init` gives each track.
pub fn start_of(init: &[u8], segment: &[u8]) -> Option<f64> {
    let moov = child(init, b"moov")?;
    let mut scales = HashMap::new();
    for trak in children(moov, b"trak") {
        let tkhd = child(trak, b"tkhd")?;
        let id = uint(tkhd.get(if tkhd.first()? == &1 { 20..24 } else { 12..16 })?);
        let mdhd = child(child(trak, b"mdia")?, b"mdhd")?;
        let scale = uint(mdhd.get(if mdhd.first()? == &1 { 20..24 } else { 12..16 })?);
        scales.insert(id, scale);
    }
    let moof = child(segment, b"moof")?;
    let mut earliest: Option<f64> = None;
    for traf in children(moof, b"traf") {
        let id = uint(child(traf, b"tfhd")?.get(4..8)?);
        let tfdt = child(traf, b"tfdt")?;
        let base = uint(tfdt.get(if tfdt.first()? == &1 { 4..12 } else { 4..8 })?);
        let scale = *scales.get(&id).filter(|scale| **scale > 0)?;
        let start = base as f64 / scale as f64;
        earliest = Some(earliest.map_or(start, |e| e.min(start)));
    }
    earliest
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

    /// A run started at segment `first` that moved files up to `newest` to the store.
    fn run(first: u32, sought: Option<u32>, shift: Option<i64>, newest: Option<i64>) -> Run {
        Run {
            child: None,
            dir: PathBuf::from("/nowhere"),
            first,
            sought,
            shift,
            newest,
            complaint: Arc::default(),
            heard: Arc::default(),
            exit: None,
            paused: false,
        }
    }

    fn says(next: Next) -> String {
        match next {
            Next::Serve(path) => format!("serve {}", path.file_name().unwrap().to_string_lossy()),
            Next::Wait => "wait".into(),
            Next::Start(n) => format!("start {n}"),
            Next::Fail(error) => format!("fail {:?}", error.code),
            Next::List(..) => "list".into(),
        }
    }

    #[test]
    fn a_stored_segment_is_served_and_a_missing_one_waited_for_only_while_ffmpeg_writes_it_next() {
        let grid = Some(Grid::new(0.0, 5400.0));
        let store = tempfile::tempdir().unwrap();
        std::fs::write(store.path().join("30.m4s"), b"").unwrap();
        let ask = |run: Option<&Run>, n: u32| says(segment(&store.path().join(format!("{n}.m4s")), run, grid, n));

        assert_eq!(ask(None, 30), "serve 30.m4s", "whichever run stored it");
        assert_eq!(ask(None, 31), "start 31");

        // ffmpeg began at 0 and wrote up to 50.
        let mut playing = run(0, None, Some(0), Some(50));
        assert_eq!(ask(Some(&playing), 30), "serve 30.m4s");
        assert_eq!(ask(Some(&playing), 52), "wait", "ffmpeg writes it next");
        assert_eq!(ask(Some(&playing), 60), "start 60", "too far ahead to wait for");
        assert_eq!(ask(Some(&playing), 5), "start 5", "deleted for room, never to be written again");
        playing.exit = Some(true);
        assert_eq!(ask(Some(&playing), 5), "start 5");
        assert_eq!(ask(Some(&playing), 60), "fail NotFound", "a run that finished wrote all there is");
        playing.exit = Some(false);
        assert_eq!(ask(Some(&playing), 60), "fail Internal");

        let seek = run(100, Some(100), Some(-1), Some(101));
        assert_eq!(ask(Some(&seek), 98), "start 98", "before what this run began at");
        assert_eq!(ask(Some(&seek), 101), "wait", "its file 102 is segment 101");

        // ffmpeg has not written its first file yet.
        let starting = run(100, Some(100), None, None);
        assert_eq!((ask(Some(&starting), 102), ask(Some(&starting), 110)), ("wait".into(), "start 110".into()));
        assert_eq!(ask(Some(&starting), 98), "wait", "it may begin at a keyframe before 100");
    }

    #[test]
    fn ffmpeg_keeps_the_stretch_ahead_of_the_player_stored() {
        let at = |next: u32, stored: bool, paused: bool| Some(Writing { next, started: true, stored, paused });
        let starting = |next: u32| Some(Writing { next, started: false, stored: false, paused: false });
        use Steer::*;
        let cases = [
            (steering(10, Some(20), at(20, false, false)), Keep, "it writes the gap"),
            (steering(10, Some(56), at(56, false, false)), Pause, "far ahead"),
            (steering(10, Some(50), at(50, false, true)), Resume, "the player nears it"),
            (steering(10, Some(55), at(55, false, true)), Keep, "between pausing and going on"),
            (steering(10, None, at(80, false, false)), Pause, "all ahead is stored"),
            (steering(10, Some(12), at(300, false, false)), Start(12), "it writes elsewhere after a seek back"),
            (steering(10, Some(12), None), Start(12), "none runs"),
            (steering(10, Some(60), None), Keep, "enough is stored ahead"),
            (steering(10, Some(10), at(8, true, false)), Keep, "it began at a keyframe just before the gap"),
            (steering(10, Some(60), at(5, false, false)), Stop, "it writes behind the player"),
            (steering(10, Some(60), at(30, true, false)), Stop, "it writes what an earlier run stored"),
            (steering(10, None, at(40, true, false)), Stop, "it reached what an earlier run stored"),
            (steering(181, Some(181), starting(183)), Keep, "it may begin at a keyframe before 183"),
            (steering(185, Some(185), starting(183)), Keep, "it writes 185 soon"),
            (steering(170, Some(170), starting(183)), Start(170), "too far before where it was started"),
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

    #[test]
    fn a_segment_starts_at_its_earliest_track() {
        let init = [mp4_box(b"ftyp", &[b"iso5"]), mp4_box(b"moov", &[&track(1, 16_000), &track(2, 48_000)])].concat();
        let segment = [
            mp4_box(b"styp", &[b"msdf"]),
            mp4_box(b"moof", &[&mp4_box(b"mfhd", &[&[0; 8]]), &fragment(2, 960_000), &fragment(1, 318_672)]),
            mp4_box(b"mdat", &[&[0; 32]]),
        ]
        .concat();
        assert_eq!(start_of(&init, &segment), Some(19.917));
        assert_eq!(start_of(&init, b"not an mp4"), None);
        assert_eq!(start_of(&segment, &segment), None, "a segment holds no track list");
    }
}
