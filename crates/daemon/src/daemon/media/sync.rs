//! Answers where the lines of a subtitle belong, by the speech in the video. Hears only what is
//! on disk and never makes peers send anything.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use torrential_core::metrics::{self, SubtitleSyncState};
use torrential_core::{Error, TorrentId};
use torrential_sync::{Follower, Line, Part};

use super::super::ctx::Ctx;
use super::super::owner::{Command, StreamFile};
use super::super::web::online;
use super::speech::{self, Sound, Speech};
use super::timings::{self, Timings};
use super::{Kept, probe, probed, spoken};
use crate::log::persist;

/// The page waits for the answer, so listening takes no longer than this.
const HEAR_FOR: Duration = Duration::from_secs(5);
const AGAIN_SOON: u32 = 2;
const AGAIN_LATER: u32 = 15;
/// The last few entries kept, so memory stays small.
const REMEMBERED: usize = 8;
/// Looking again costs a moment of processor time and gives the same answer from nearly the same place.
const MOVED: f64 = 5.0;
/// Ten minutes of sound with no sure line: the subtitle may be for another video.
const NO_MATCH_AFTER: usize = 20;

/// The subtitle to time.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Subtitle {
    /// One found online, by its ID.
    Online(String),
    /// A subtitle file of the download, by its index.
    Track(u32),
}

pub struct Look {
    pub state: SubtitleSyncState,
    pub parts: Vec<Part>,
    /// Seconds until asking again is worth it.
    pub again: u32,
}

/// What the engine remembers of the videos it listens to.
pub struct Syncs {
    timings: Arc<Timings>,
    tracks: Mutex<Kept<(TorrentId, u32, u32), Arc<Track>>>,
    /// One video is heard at a time, so listening never takes more than one core.
    hearing: Arc<Semaphore>,
}

impl Syncs {
    pub fn new(timings: Timings) -> Self {
        Self {
            timings: Arc::new(timings),
            tracks: Mutex::new(Kept::new(REMEMBERED)),
            hearing: Arc::new(Semaphore::new(1)),
        }
    }
}

struct Track {
    speech: Speech,
    subtitles: Mutex<Kept<Subtitle, Arc<Following>>>,
}

struct Following {
    lines: Vec<Line>,
    key: timings::Key,
    progress: Arc<tokio::sync::Mutex<Progress>>,
}

struct Progress {
    follower: Follower,
    /// Pieces heard and the viewer's place at the last look.
    looked: Option<(usize, f64)>,
}

/// What the follower knows at a place in the video.
struct Known {
    confirmed: bool,
    matches: bool,
    parts: Vec<Part>,
}

impl Progress {
    fn known(&self, at: f64) -> Known {
        Known {
            confirmed: self.follower.confirmed(at),
            matches: self.follower.matches(),
            parts: self.follower.parts().to_vec(),
        }
    }
}

fn answer(state: SubtitleSyncState, parts: Vec<Part>, again: u32) -> Look {
    metrics::subtitle_sync_look(state);
    Look { state, parts, again }
}

fn early(state: SubtitleSyncState) -> Look {
    answer(state, Vec::new(), AGAIN_LATER)
}

pub async fn look(
    ctx: &Ctx,
    id: TorrentId,
    index: u32,
    audio: Option<u32>,
    subtitle: Subtitle,
    at: f64,
) -> Result<Look, Error> {
    let started = Instant::now();
    let program = ctx.media.ffmpeg.now()?.ffmpeg;
    let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
    let sound = match sound(ctx, id, index, audio, &file).await {
        Ok(sound) => sound,
        Err(state) => return Ok(early(state)),
    };
    let track = track_for(ctx, id, index, sound.stream);
    let following = match following(ctx, &track, id, index, sound.stream, &subtitle).await? {
        Some(following) => following,
        None => return Ok(early(SubtitleSyncState::Waiting)),
    };

    let pieces = speech::pieces_around(at, sound.start + sound.duration);
    let arrived = speech::arrived(ctx, id, index, &file, sound.start, sound.duration, &pieces).await;
    let sound = Arc::new(sound);
    let deadline = started + HEAR_FOR;
    hear(ctx, &track, &program, sound, &pieces, &arrived, file.size, deadline).await;

    let known = follow(ctx, &track, &following, at).await;
    let next = track.speech.next(&pieces, &arrived, file.size);
    let state = state(&track, &pieces, &arrived, &known, next.is_some());
    let again = if next.is_some() { AGAIN_SOON } else { AGAIN_LATER };
    Ok(answer(state, known.parts, again))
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

#[allow(clippy::too_many_arguments)]
async fn hear(
    ctx: &Ctx,
    track: &Arc<Track>,
    program: &std::path::Path,
    sound: Arc<Sound>,
    pieces: &[u32],
    arrived: &speech::Arrived,
    size: u64,
    deadline: Instant,
) {
    while track.speech.next(pieces, arrived, size).is_some() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let permit = match tokio::time::timeout(left, ctx.media.syncs.hearing.clone().acquire_owned()).await {
            Ok(Ok(permit)) => permit,
            _ => break,
        };
        let Some(piece) = track.speech.next(pieces, arrived, size) else {
            break;
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let hearing = {
            let track = track.clone();
            let program = program.to_path_buf();
            let sound = sound.clone();
            let arrived = arrived.clone();
            tokio::spawn(async move {
                let _permit = permit;
                track.speech.hear(&program, &sound, piece, &arrived).await;
            })
        };
        if tokio::time::timeout(left, hearing).await.is_err() {
            break;
        }
    }
}

async fn follow(ctx: &Ctx, track: &Arc<Track>, following: &Arc<Following>, at: f64) -> Known {
    let heard = track.speech.count();
    let guard = following.progress.clone().lock_owned().await;
    if heard == 0 || guard.looked.is_some_and(|(seen, seen_at)| seen == heard && (seen_at - at).abs() < MOVED) {
        return guard.known(at);
    }
    let seen_track = track.clone();
    let seen_following = following.clone();
    let timings = ctx.media.syncs.timings.clone();
    let looked = tokio::task::spawn_blocking(move || {
        let mut guard = guard;
        let (scores, first) = seen_track.speech.scores(at - 780.0, at + 600.0);
        let before = guard.follower.parts().to_vec();
        guard.follower.look(&scores, first, &seen_following.lines, at);
        guard.looked = Some((heard, at));
        let after = guard.follower.parts();
        if after != before.as_slice() {
            persist("save where a subtitle's lines belong", timings.save(&seen_following.key, after));
        }
        guard.known(at)
    })
    .await;
    match looked {
        Ok(answer) => answer,
        Err(_) => {
            let guard = following.progress.lock().await;
            guard.known(at)
        }
    }
}

fn state(track: &Track, pieces: &[u32], arrived: &speech::Arrived, known: &Known, next: bool) -> SubtitleSyncState {
    if known.confirmed {
        SubtitleSyncState::Synced
    } else if track.speech.unreadable() {
        SubtitleSyncState::Unreadable
    } else if next {
        SubtitleSyncState::Listening
    } else if !known.matches && track.speech.count() >= NO_MATCH_AFTER {
        SubtitleSyncState::NoMatch
    } else if pieces
        .iter()
        .enumerate()
        .any(|(i, piece)| !arrived.there.get(i).copied().unwrap_or(false) && !track.speech.has(*piece))
    {
        SubtitleSyncState::Waiting
    } else {
        SubtitleSyncState::Unsure
    }
}

fn track_for(ctx: &Ctx, id: TorrentId, index: u32, stream: u32) -> Arc<Track> {
    let key = (id, index, stream);
    let mut tracks = ctx.media.syncs.tracks.lock().expect("no holder panics");
    if let Some(track) = tracks.get(&key) {
        return track;
    }
    let track = Arc::new(Track { speech: Speech::default(), subtitles: Mutex::new(Kept::new(REMEMBERED)) });
    tracks.put(key, track.clone());
    track
}

async fn following(
    ctx: &Ctx,
    track: &Track,
    id: TorrentId,
    index: u32,
    stream: u32,
    subtitle: &Subtitle,
) -> Result<Option<Arc<Following>>, Error> {
    let kept = { track.subtitles.lock().expect("no holder panics").get(subtitle) };
    if let Some(following) = kept {
        return Ok(Some(following));
    }
    let lines = match subtitle {
        Subtitle::Online(online_id) => online::lines(ctx, id, index, online_id).await?,
        Subtitle::Track(n) => match spoken(ctx, id, *n).await? {
            Some(lines) => lines,
            None => return Ok(None),
        },
    };
    let name = match subtitle {
        Subtitle::Online(online_id) => format!("online:{online_id}"),
        Subtitle::Track(n) => format!("track:{n}"),
    };
    let key = timings::Key { id, file: index, stream, subtitle: name };
    let parts = ctx.media.syncs.timings.load(&key)?;
    let made = Arc::new(Following {
        lines,
        key,
        progress: Arc::new(tokio::sync::Mutex::new(Progress { follower: Follower::from_parts(parts), looked: None })),
    });
    let mut subtitles = track.subtitles.lock().expect("no holder panics");
    if let Some(existing) = subtitles.get(subtitle) {
        return Ok(Some(existing));
    }
    subtitles.put(subtitle.clone(), made.clone());
    Ok(Some(made))
}
