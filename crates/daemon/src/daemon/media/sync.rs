//! Answers where the lines of a subtitle belong, by the speech in the video. Hears only what is
//! on disk and never makes peers send anything.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use torrential_core::metrics::{self, SubtitleSyncReach, SubtitleSyncState};
use torrential_core::{Error, ErrorCode, TorrentId};
use torrential_sync::{Found, Line, Part};

use super::super::ctx::Ctx;
use super::super::owner::{Command, StreamFile};
use super::super::web::online;
use super::speech::{self, Arrived, Sound, Speech};
use super::written::{Reader, Written};
use super::{Kept, name, probe, probed, spoken};

/// The page waits for the answer, so listening takes no longer than this.
const HEAR_FOR: Duration = Duration::from_secs(5);
/// The last few entries kept, so memory stays small.
const REMEMBERED: usize = 8;
/// Ten minutes of sound with no sure line: the subtitle may be for another video.
const NO_MATCH_AFTER: usize = 20;
/// A subtitle inside the video belongs to it, unless it has fewer lines than this in all that sound.
const FEW_LINES: usize = 10;
/// How far from the viewer a sure timing may be and still be used there, in seconds. Looked for once this much was
/// heard.
const CLOSE: f64 = 600.0;
/// The widest step: seconds after the viewer a first look hears. Behind, it never goes further than CLOSE.
const WIDEST: f64 = 1200.0;
/// Seconds after the viewer a first look hears at each step, less before more. Behind, it never goes further than
/// CLOSE.
const STEPS: [(f64, SubtitleSyncReach); 4] = [
    (120.0, SubtitleSyncReach::Near),
    (300.0, SubtitleSyncReach::Middle),
    (CLOSE, SubtitleSyncReach::Far),
    (WIDEST, SubtitleSyncReach::Widest),
];
/// Seconds behind and ahead of the viewer heard to follow a subtitle that was synced.
const FOLLOW: (f64, f64) = (300.0, 600.0);

/// The subtitle to time.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Subtitle {
    /// One found online, by its ID.
    Online(String),
    /// A subtitle file of the download, by its index.
    Track(u32),
    /// A text track inside the video, by its stream index.
    Embedded(u32),
}

pub struct Look {
    pub state: SubtitleSyncState,
    pub parts: Vec<Part>,
    /// The unbroken stretch heard around the viewer, in video seconds. Both are the viewer's place when nothing was
    /// heard there.
    pub heard_from: f64,
    pub heard_to: f64,
    /// Asking again at once can tell more.
    pub more: bool,
}

/// What the engine remembers of the videos it listens to.
pub struct Syncs {
    tracks: Mutex<Kept<(TorrentId, u32, u32), Arc<Track>>>,
    /// As many pieces are heard at a time as there are cores.
    hearing: Arc<Semaphore>,
}

impl Syncs {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Self { tracks: Mutex::new(Kept::new(REMEMBERED)), hearing: Arc::new(Semaphore::new(cores)) }
    }
}

struct Track {
    speech: Arc<Speech>,
    subtitles: Mutex<Kept<Subtitle, Arc<Vec<Line>>>>,
    written: Mutex<Kept<u32, Arc<Written>>>,
}

fn answer(state: SubtitleSyncState, parts: Vec<Part>, heard_from: f64, heard_to: f64, more: bool) -> Look {
    metrics::subtitle_sync_look(state);
    Look { state, parts, heard_from, heard_to, more }
}

/// Where the lines around `at` belong. `synced` says the page has a timing for this subtitle that was found before.
pub async fn look(
    ctx: &Ctx,
    id: TorrentId,
    index: u32,
    audio: Option<u32>,
    subtitle: Subtitle,
    at: f64,
    synced: bool,
) -> Result<Look, Error> {
    let deadline = Instant::now() + HEAR_FOR;
    let program = ctx.media.ffmpeg.now()?.ffmpeg;
    let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
    let sound = match sound(ctx, id, index, audio, &file).await {
        Ok(sound) => Arc::new(sound),
        Err(state) => return Ok(answer(state, Vec::new(), at, at, false)),
    };
    // Whether few lines read so far say nothing about the subtitle.
    let mut trusted = false;
    if let Subtitle::Embedded(stream) = subtitle {
        let media = probed(ctx, id, index).ok_or_else(|| Error::internal("the video's tracks were not read yet"))?;
        match media.subtitles.iter().find(|track| track.stream == stream) {
            None => {
                return Err(Error::new(
                    ErrorCode::NotFound,
                    format!("{} has no subtitle track at stream {stream}", name(&file)),
                ));
            }
            Some(track) if !track.text => {
                return Err(Error::new(
                    ErrorCode::Usage,
                    format!("stream {stream} of {} holds pictures, not text", name(&file)),
                )
                .with_hint("picture subtitles cannot be shown in the web player yet"));
            }
            // The player itself tells a known count that is too low.
            Some(track) => trusted = track.forced || track.lines.is_some(),
        }
    }
    let track = track_for(ctx, id, index, sound.stream);
    let source = match subtitle {
        Subtitle::Embedded(stream) => Source::Written(written_for(&track, stream)),
        _ => match lines(ctx, &track, id, index, &subtitle).await? {
            Some(lines) => Source::Whole(lines),
            None => return Ok(answer(SubtitleSyncState::Waiting, Vec::new(), at, at, false)),
        },
    };
    let (behind, ahead) = if synced { FOLLOW } else { (CLOSE, WIDEST) };
    let pieces = sound.pieces_around(at, behind, ahead);
    let arrived = speech::arrived(ctx, id, index, &file, sound.start, sound.duration, &pieces).await;
    let speech = &track.speech;
    let listening = Listening { ctx, speech, program: &program, sound: sound.clone(), deadline };
    let Steps { found, nearby, unread, behind, ahead } = if synced {
        listening.hear(&arrived).await;
        let lines = source.near(&listening, &arrived).await;
        let unread = lines.is_none();
        let mut found = time(speech, &lines.unwrap_or_default(), at, (behind, ahead), true).await;
        let nearby = !unread && !found.sure_at(at) && all_heard(speech, &arrived) && close_by(&mut found, at);
        Steps { found, nearby, unread, behind, ahead }
    } else {
        listening.steps(&source, at, &arrived).await
    };
    let arrived = if synced { arrived } else { arrived.only(&sound.pieces_around(at, behind, ahead)) };
    let sure = !nearby && found.sure_at(at);
    let more = (sure && !synced) || unread || speech.next(&arrived).is_some() || speech.busy(&arrived);
    let state = if nearby {
        SubtitleSyncState::Nearby
    } else if sure {
        SubtitleSyncState::Synced
    } else if speech.unreadable() {
        SubtitleSyncState::Unreadable
    } else if more {
        SubtitleSyncState::Listening
    } else if !found.matches && speech.heard(&arrived) >= NO_MATCH_AFTER && !trusted && !source.belongs() {
        SubtitleSyncState::NoMatch
    } else if speech.waits(&arrived) {
        SubtitleSyncState::Waiting
    } else {
        SubtitleSyncState::Unsure
    };
    let (heard_from, heard_to) = match speech.stretch(at) {
        None => (at, at),
        Some((lo, hi)) => (lo.max(at - behind).max(sound.start), hi.min(at + ahead).min(sound.end())),
    };
    Ok(answer(state, found.parts, heard_from, heard_to, more))
}

/// Where the lines of a subtitle come from.
enum Source {
    Whole(Arc<Vec<Line>>),
    Written(Arc<Written>),
}

impl Source {
    /// Whether it is inside the video and has enough lines to be its dialogue.
    fn belongs(&self) -> bool {
        matches!(self, Source::Written(written) if written.lines().len() >= FEW_LINES)
    }

    /// The lines to time against the sound heard of `arrived`, or `None` when they were not read by
    /// the deadline. Lines inside the video are only read where sound was heard, which is on disk.
    async fn near(&self, listening: &Listening<'_>, arrived: &Arrived) -> Option<Arc<Vec<Line>>> {
        match self {
            Source::Whole(lines) => Some(lines.clone()),
            Source::Written(written) => {
                let pieces = listening.speech.heard_pieces(arrived);
                let deadline = tokio::time::Instant::from_std(listening.deadline);
                let turns = &listening.ctx.media.syncs.hearing;
                let reader = Reader { program: listening.program, sound: &listening.sound, turns, deadline };
                written.read(reader, &pieces).await.then(|| Arc::new(written.lines()))
            }
        }
    }
}

/// What the steps of a first look found, and the reach of the step they stopped at.
struct Steps {
    found: Found,
    nearby: bool,
    /// The lines were not read in time, so another question can tell more.
    unread: bool,
    behind: f64,
    ahead: f64,
}

/// What one request listens with.
struct Listening<'a> {
    ctx: &'a Ctx,
    speech: &'a Arc<Speech>,
    program: &'a Path,
    sound: Arc<Sound>,
    deadline: Instant,
}

impl Listening<'_> {
    /// Hears what is on disk of `arrived` and was not heard, until the deadline.
    async fn hear(&self, arrived: &Arrived) {
        let deadline = tokio::time::Instant::from_std(self.deadline);
        let listen = async {
            loop {
                if tokio::time::Instant::now() >= deadline {
                    return;
                }
                let mut done = self.speech.done();
                if self.speech.next(arrived).is_none() {
                    if !self.speech.busy(arrived) {
                        return;
                    }
                    let _ = done.changed().await;
                    continue;
                }
                let Ok(permit) = self.ctx.media.syncs.hearing.clone().acquire_owned().await else {
                    return;
                };
                let Some(claim) = self.speech.claim(arrived) else {
                    continue;
                };
                let (program, sound, arrived) = (self.program.to_path_buf(), self.sound.clone(), arrived.clone());
                // A task, so what was started is kept when the page stops waiting.
                let hearing = tokio::spawn(async move {
                    let _permit = permit;
                    claim.hear(&program, &sound, &arrived).await;
                });
                let _ = hearing.await;
            }
        };
        let _ = tokio::time::timeout_at(deadline, listen).await;
    }

    /// Looks at more and more sound around the viewer, until the timing there is sure.
    async fn steps(&self, source: &Source, at: f64, arrived: &Arrived) -> Steps {
        let mut found = Found::default();
        let mut nearby = false;
        let mut stopped = (CLOSE, WIDEST);
        let mut heard = 0;
        let mut unread = false;
        for (reach, step) in STEPS {
            let sides = (reach.min(CLOSE), reach);
            let near = arrived.only(&self.sound.pieces_around(at, sides.0, sides.1));
            self.hear(&near).await;
            let count = self.speech.heard(&near);
            // A step with no more sound than the one before would say the same.
            let same = count == heard;
            if same {
                // At CLOSE, look for a timing close by once, unless nothing was heard.
                if reach < CLOSE || reach >= WIDEST || heard == 0 {
                    continue;
                }
            }
            let Some(lines) = source.near(self, &near).await else {
                unread = true;
                break;
            };
            if !same {
                heard = count;
                found = time(self.speech, &lines, at, sides, false).await;
                if found.sure_at(at) {
                    metrics::subtitle_sync_found(step);
                    stopped = sides;
                    break;
                }
            }
            if reach >= CLOSE && found.matches && all_heard(self.speech, &near) {
                let mut timed = time(self.speech, &lines, at, sides, true).await;
                if close_by(&mut timed, at) {
                    found.parts = timed.parts;
                    nearby = true;
                    stopped = sides;
                    break;
                }
            }
        }
        Steps { found, nearby, unread, behind: stopped.0, ahead: stopped.1 }
    }
}

/// Whether nothing in `near` is still unheard or being heard.
fn all_heard(speech: &Speech, near: &Arrived) -> bool {
    speech.next(near).is_none() && !speech.busy(near)
}

/// Uses the closest timing to `at`.
fn close_by(found: &mut Found, at: f64) -> bool {
    let Some(part) = found.closest(at, CLOSE) else {
        return false;
    };
    // Last, so a part wins in its own range before the stretched one, which the player takes first.
    found.parts.push(part);
    true
}

async fn sound(
    ctx: &Ctx,
    id: TorrentId,
    index: u32,
    audio: Option<u32>,
    file: &StreamFile,
) -> Result<Sound, SubtitleSyncState> {
    let media = if file.complete {
        match probe(ctx, id, index).await {
            Ok(media) => media,
            Err(_) => return Err(SubtitleSyncState::Unreadable),
        }
    } else {
        let Some(media) = probed(ctx, id, index) else {
            return Err(SubtitleSyncState::Waiting);
        };
        media
    };
    let Some(duration) = media.duration.filter(|d| *d > 0.0) else {
        return Err(if file.complete { SubtitleSyncState::Unreadable } else { SubtitleSyncState::Waiting });
    };
    let Some(track) = media.audio_track(audio) else {
        return Err(SubtitleSyncState::Unreadable);
    };
    Ok(Sound { path: file.path.clone(), stream: track.stream, start: media.start, duration })
}

/// Times the lines by what was heard from `behind` seconds before `at` to `ahead` after.
async fn time(
    speech: &Arc<Speech>,
    lines: &Arc<Vec<Line>>,
    at: f64,
    (behind, ahead): (f64, f64),
    synced: bool,
) -> Found {
    let (speech, lines) = (speech.clone(), lines.clone());
    tokio::task::spawn_blocking(move || {
        let (scores, first) = speech.scores(at - behind, at + ahead);
        torrential_sync::look(&scores, first, &lines, at, synced)
    })
    .await
    .unwrap_or_default()
}

/// Acts as if a piece had been heard, for tests.
#[cfg(test)]
pub fn keep_heard(ctx: &Ctx, id: TorrentId, index: u32, stream: u32, piece: u32, scores: Vec<Option<u8>>) {
    track_for(ctx, id, index, stream).speech.keep(piece, scores);
}

fn track_for(ctx: &Ctx, id: TorrentId, index: u32, stream: u32) -> Arc<Track> {
    let key = (id, index, stream);
    let mut tracks = ctx.media.syncs.tracks.lock().expect("no holder panics");
    if let Some(track) = tracks.get(&key) {
        return track;
    }
    let track = Arc::new(Track {
        speech: Arc::default(),
        subtitles: Mutex::new(Kept::new(REMEMBERED)),
        written: Mutex::new(Kept::new(REMEMBERED)),
    });
    tracks.put(key, track.clone());
    track
}

fn written_for(track: &Track, stream: u32) -> Arc<Written> {
    let mut kept = track.written.lock().expect("no holder panics");
    if let Some(written) = kept.get(&stream) {
        return written;
    }
    let written = Arc::new(Written::new(stream));
    kept.put(stream, written.clone());
    written
}

async fn lines(
    ctx: &Ctx,
    track: &Track,
    id: TorrentId,
    index: u32,
    subtitle: &Subtitle,
) -> Result<Option<Arc<Vec<Line>>>, Error> {
    let kept = track.subtitles.lock().expect("no holder panics").get(subtitle);
    if let Some(lines) = kept {
        return Ok(Some(lines));
    }
    let lines = match subtitle {
        Subtitle::Online(online_id) => online::lines(ctx, id, index, online_id).await?,
        Subtitle::Track(n) => match spoken(ctx, id, *n).await? {
            Some(lines) => lines,
            None => return Ok(None),
        },
        Subtitle::Embedded(_) => return Ok(None),
    };
    let lines = Arc::new(lines);
    track.subtitles.lock().expect("no holder panics").put(subtitle.clone(), lines.clone());
    Ok(Some(lines))
}
