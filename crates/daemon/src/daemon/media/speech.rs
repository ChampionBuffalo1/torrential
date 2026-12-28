//! Hears the speech in a video on disk, one piece of 30 s at a time.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use torrential_core::TorrentId;
use torrential_core::metrics::{self, SubtitleSyncAudioOutcome};
use torrential_sync::{FRAME, FRAMES_PER_PIECE, PIECE};

use super::super::ctx::Ctx;
use super::super::owner::StreamFile;
use super::ffmpeg;
use super::thumbnail::{MARGIN, MARGIN_SHARE};
use crate::log::log;

const MIB: u64 = 1024 * 1024;
const HEAR_WITHIN: Duration = Duration::from_secs(20);
const BYTES_A_SECOND: f64 = 16_000.0 * 2.0;
const FAILURES: u32 = 3;

/// Which pieces of sound are on disk.
#[derive(Clone)]
pub struct Arrived {
    /// The pieces asked for, in the order they are worth hearing, and whether each is on disk.
    pub pieces: Vec<(u32, bool)>,
    /// Verified bytes of the file.
    pub bytes: u64,
    /// Bytes of the whole file.
    pub size: u64,
    pub complete: bool,
}

impl Arrived {
    /// The same for only `pieces`, in their order.
    pub fn only(&self, pieces: &[u32]) -> Self {
        let there: HashMap<u32, bool> = self.pieces.iter().copied().collect();
        let pieces = pieces.iter().filter_map(|piece| Some((*piece, *there.get(piece)?))).collect();
        Self { pieces, ..*self }
    }
}

/// Asks peers for nothing.
pub async fn arrived(
    ctx: &Ctx,
    id: TorrentId,
    index: u32,
    file: &StreamFile,
    start: f64,
    duration: f64,
    pieces: &[u32],
) -> Arrived {
    let all = |there: bool| pieces.iter().map(|&p| (p, there)).collect();
    if file.size == 0 || pieces.is_empty() {
        return Arrived { pieces: all(false), bytes: 0, size: file.size, complete: false };
    }
    if file.complete {
        return Arrived { pieces: all(true), bytes: file.size, size: file.size, complete: true };
    }
    let margin = MARGIN.max(file.size / MARGIN_SHARE);
    let byte_at = |t: f64| -> u64 {
        let share = if duration > 0.0 { ((t - start) / duration).clamp(0.0, 1.0) } else { 0.0 };
        (share * file.size as f64) as u64
    };
    let ranges: Vec<(u64, u64)> = pieces
        .iter()
        .map(|&p| {
            let p = f64::from(p);
            let lo = byte_at(p * PIECE).saturating_sub(margin);
            let hi = (byte_at((p + 1.0) * PIECE) + margin).min(file.size);
            (lo, hi)
        })
        .collect();
    let from = ranges.iter().map(|r| r.0).min().unwrap_or(0);
    let to = ranges.iter().map(|r| r.1).max().unwrap_or(0);
    let length = to.saturating_sub(from);
    let runs = (length / MIB).clamp(1, 512) as u32;
    let asked = ctx
        .engine
        .ask(move |e| {
            let written = e.written(id, index, from, length, runs)?;
            let progress = e.file_progress(id)?;
            Ok((written, progress))
        })
        .await;
    match asked {
        Ok((written, progress)) => {
            let there = ranges
                .iter()
                .zip(pieces)
                .map(|(&(lo, hi), &piece)| {
                    let there = (0..u64::from(runs))
                        .filter(|&i| {
                            let run_from = from + i * length / u64::from(runs);
                            let run_to = from + (i + 1) * length / u64::from(runs);
                            run_from < hi && run_to > lo
                        })
                        .all(|i| written.get(i as usize).is_some_and(|run| run.is_complete()));
                    (piece, there)
                })
                .collect();
            let bytes = progress.get(index as usize).copied().unwrap_or(0);
            Arrived { pieces: there, bytes, size: file.size, complete: false }
        }
        Err(_) => {
            // A download that finishes leaves the engine a moment before it is marked done.
            if super::downloaded(ctx, id, index).await {
                Arrived { pieces: all(true), bytes: file.size, size: file.size, complete: true }
            } else {
                Arrived { pieces: all(false), bytes: 0, size: file.size, complete: false }
            }
        }
    }
}

/// What was heard of one audio track.
#[derive(Default)]
pub struct Speech {
    pieces: Mutex<Pieces>,
    /// Changes when a piece is no longer being heard.
    done: watch::Sender<()>,
}

#[derive(Default)]
struct Pieces {
    known: HashMap<u32, Piece>,
    /// Those being heard now, so two viewers never hear the same one.
    hearing: HashSet<u32>,
}

/// One piece to hear, which no one else hears until this is dropped.
pub struct Claim {
    speech: Arc<Speech>,
    piece: u32,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.speech.pieces.lock().expect("no holder panics").hearing.remove(&self.piece);
        self.speech.done.send_replace(());
    }
}

enum Piece {
    /// Always `FRAMES_PER_PIECE` long.
    Heard(Vec<Option<u8>>),
    /// ffmpeg could not read it. `bytes` of the file had arrived then. `whole` counts failures with all of the file
    /// there.
    Failed { bytes: u64, whole: u32 },
}

impl Pieces {
    fn has(&self, piece: u32) -> bool {
        matches!(self.known.get(&piece), Some(Piece::Heard(_)))
    }

    /// The next of `pieces` to hear: on disk, not heard, and not being heard. One that failed comes last, and only when
    /// it may work now.
    fn next(&self, arrived: &Arrived) -> Option<u32> {
        if gave_up(&self.known) {
            return None;
        }
        let mut retry = None;
        for &(piece, there) in &arrived.pieces {
            if !there || self.hearing.contains(&piece) {
                continue;
            }
            match self.known.get(&piece) {
                None => return Some(piece),
                Some(Piece::Heard(_)) => {}
                Some(Piece::Failed { bytes, whole }) => {
                    let may = (arrived.complete && *whole < FAILURES)
                        || (!arrived.complete && arrived.bytes >= bytes.saturating_add(arrived.size / 50));
                    if may && retry.is_none() {
                        retry = Some(piece);
                    }
                }
            }
        }
        retry
    }
}

impl Speech {
    /// The next piece to hear, without claiming it.
    pub fn next(&self, arrived: &Arrived) -> Option<u32> {
        self.pieces.lock().expect("no holder panics").next(arrived)
    }

    /// Takes the next piece to hear.
    pub fn claim(self: &Arc<Self>, arrived: &Arrived) -> Option<Claim> {
        let mut pieces = self.pieces.lock().expect("no holder panics");
        let piece = pieces.next(arrived)?;
        pieces.hearing.insert(piece);
        Some(Claim { speech: self.clone(), piece })
    }

    /// Whether one of `pieces` is being heard for someone.
    pub fn busy(&self, arrived: &Arrived) -> bool {
        let pieces = self.pieces.lock().expect("no holder panics");
        arrived.pieces.iter().any(|(piece, _)| pieces.hearing.contains(piece))
    }

    /// Acts as if a piece had been heard, for tests.
    #[cfg(test)]
    pub fn keep(&self, piece: u32, scores: Vec<Option<u8>>) {
        self.pieces.lock().expect("no holder panics").known.insert(piece, Piece::Heard(scores));
    }

    /// Sees each piece that is done being heard from now on.
    pub fn done(&self) -> watch::Receiver<()> {
        self.done.subscribe()
    }

    /// The scores from second `from` up to `to`, with the frame the first one is for.
    pub fn scores(&self, from: f64, to: f64) -> (Vec<Option<u8>>, usize) {
        let lo = from.max(0.0);
        let first = (lo / PIECE).floor() as u32;
        let after = (to / PIECE).ceil() as u32;
        if to <= lo || after <= first {
            return (Vec::new(), first as usize * FRAMES_PER_PIECE);
        }
        let pieces = self.pieces.lock().expect("no holder panics");
        let Some(last) = (first..after).rev().find(|&p| pieces.has(p)) else {
            return (Vec::new(), first as usize * FRAMES_PER_PIECE);
        };
        let mut out = Vec::with_capacity((last - first + 1) as usize * FRAMES_PER_PIECE);
        for piece in first..=last {
            match pieces.known.get(&piece) {
                Some(Piece::Heard(scores)) => out.extend(scores.iter().copied()),
                _ => out.extend(std::iter::repeat_n(None, FRAMES_PER_PIECE)),
            }
        }
        (out, first as usize * FRAMES_PER_PIECE)
    }

    /// How many of `arrived.pieces` were heard.
    pub fn heard(&self, arrived: &Arrived) -> usize {
        let pieces = self.pieces.lock().expect("no holder panics");
        arrived.pieces.iter().filter(|(piece, _)| pieces.has(*piece)).count()
    }

    /// The pieces of `arrived` that were heard.
    pub fn heard_pieces(&self, arrived: &Arrived) -> Vec<u32> {
        let pieces = self.pieces.lock().expect("no holder panics");
        arrived.pieces.iter().filter(|(piece, _)| pieces.has(*piece)).map(|(piece, _)| *piece).collect()
    }

    /// Whether one of `arrived.pieces` is neither on disk nor heard.
    pub fn waits(&self, arrived: &Arrived) -> bool {
        let pieces = self.pieces.lock().expect("no holder panics");
        arrived.pieces.iter().any(|(piece, there)| !there && !pieces.has(*piece))
    }

    /// The unbroken stretch of heard sound around second `at`, in whole pieces, or None when the piece there was not
    /// heard.
    pub fn stretch(&self, at: f64) -> Option<(f64, f64)> {
        let piece = (at.max(0.0) / PIECE).floor() as u32;
        let pieces = self.pieces.lock().expect("no holder panics");
        let heard = |p: &u32| pieces.has(*p);
        if !heard(&piece) {
            return None;
        }
        let mut first = piece;
        while first > 0 && heard(&(first - 1)) {
            first -= 1;
        }
        let mut last = piece;
        while heard(&(last + 1)) {
            last += 1;
        }
        Some((first as f64 * PIECE, (last + 1) as f64 * PIECE))
    }

    /// No piece could be heard, though the whole file is there: 3 failures in all with the file complete.
    pub fn unreadable(&self) -> bool {
        gave_up(&self.pieces.lock().expect("no holder panics").known)
    }
}

impl Claim {
    /// Reads and hears the piece, and keeps the result.
    pub async fn hear(self, program: &Path, sound: &Sound, arrived: &Arrived) {
        let piece = self.piece;
        let started = Instant::now();
        let name = sound.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let result = read(program, sound, piece, arrived).await;
        let outcome = match &result {
            Ok(_) => SubtitleSyncAudioOutcome::Ok,
            Err((outcome, _)) => *outcome,
        };
        match result {
            Ok(heard) => {
                self.speech.pieces.lock().expect("no holder panics").known.insert(piece, Piece::Heard(heard));
            }
            Err((_, why)) => {
                log(&format!("speech: {name} piece {piece}: {why}"));
                let mut pieces = self.speech.pieces.lock().expect("no holder panics");
                let whole = match pieces.known.get(&piece) {
                    Some(Piece::Failed { whole, .. }) => *whole + u32::from(arrived.complete),
                    _ => u32::from(arrived.complete),
                };
                pieces.known.insert(piece, Piece::Failed { bytes: arrived.bytes, whole });
            }
        }
        metrics::subtitle_sync_audio(outcome, started.elapsed().as_secs_f64());
    }
}

fn gave_up(map: &HashMap<u32, Piece>) -> bool {
    let heard = map.values().filter(|piece| matches!(piece, Piece::Heard(_))).count();
    let failed: u32 = map
        .values()
        .filter_map(|piece| match piece {
            Piece::Failed { whole, .. } => Some(*whole),
            Piece::Heard(_) => None,
        })
        .sum();
    heard == 0 && failed >= FAILURES
}

async fn read(
    program: &Path,
    sound: &Sound,
    piece: u32,
    arrived: &Arrived,
) -> Result<Vec<Option<u8>>, (SubtitleSyncAudioOutcome, &'static str)> {
    let from = f64::from(piece) * PIECE;
    let begin = from.max(sound.start);
    let end = (from + PIECE).min(sound.end());
    if end <= begin {
        return Err((SubtitleSyncAudioOutcome::Failed, "nothing to read"));
    }
    let mut command = tokio::process::Command::new(program);
    command
        .args(ffmpeg::speech(&sound.path, sound.stream, begin - sound.start, end - begin))
        .stdin(Stdio::null())
        .kill_on_drop(true);
    crate::process::lowest_priority(&mut command);
    let output = match tokio::time::timeout(HEAR_WITHIN, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(_)) => return Err((SubtitleSyncAudioOutcome::Failed, "ffmpeg cannot run")),
        Err(_) => return Err((SubtitleSyncAudioOutcome::Timeout, "ffmpeg took too long")),
    };
    if !output.status.success() || !output.stderr.is_empty() || output.stdout.is_empty() {
        return Err((SubtitleSyncAudioOutcome::Failed, "ffmpeg could not read sound there"));
    }
    if !arrived.complete && output.stdout.len() as f64 / BYTES_A_SECOND + 1.0 < end - begin {
        return Err((SubtitleSyncAudioOutcome::Failed, "the sound is shorter than the piece"));
    }
    let stdout = output.stdout;
    let scores = tokio::task::spawn_blocking(move || {
        let samples: Vec<i16> = stdout.chunks_exact(2).map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]])).collect();
        torrential_sync::hear(&samples)
    })
    .await
    .map_err(|_| (SubtitleSyncAudioOutcome::Failed, "cannot score the sound"))?;
    let lead = ((begin - from) / FRAME).round().max(0.0) as usize;
    let mut heard = vec![None; lead.min(FRAMES_PER_PIECE)];
    heard.extend(scores.into_iter().map(Some));
    heard.resize(FRAMES_PER_PIECE, None);
    Ok(heard)
}

/// An audio track on disk. Times in seconds.
pub struct Sound {
    pub path: PathBuf,
    pub stream: u32,
    /// Where the file's own clock starts.
    pub start: f64,
    pub duration: f64,
}

impl Sound {
    /// Where the sound ends, on the file's own clock.
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    /// The pieces from `behind` seconds before a viewer at `at` to `ahead` after: the one they are in, those ahead, then
    /// those behind, nearest first.
    pub fn pieces_around(&self, at: f64, behind: f64, ahead: f64) -> Vec<u32> {
        let lo = (at - behind).max(self.start);
        let hi = (at + ahead).min(self.end());
        let first = (lo / PIECE).floor() as u32;
        let after = (hi / PIECE).ceil() as u32;
        if after <= first {
            return Vec::new();
        }
        let viewer = (at.max(0.0) / PIECE).floor() as u32;
        let mut pieces: Vec<u32> = (first..after).filter(|&p| p >= viewer).collect();
        pieces.extend((first..after).filter(|&p| p < viewer).rev());
        pieces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(speech: &Speech, piece: u32, score: u8) {
        speech.keep(piece, vec![Some(score); FRAMES_PER_PIECE]);
    }

    fn failed(speech: &Speech, piece: u32, bytes: u64, whole: u32) {
        speech.pieces.lock().expect("no holder panics").known.insert(piece, Piece::Failed { bytes, whole });
    }

    fn arrived(pieces: &[(u32, bool)], bytes: u64, complete: bool) -> Arrived {
        Arrived { pieces: pieces.to_vec(), bytes, size: 10_000, complete }
    }

    #[test]
    fn pieces_around_follow_the_viewer() {
        let sound = Sound { path: PathBuf::new(), stream: 0, start: 0.0, duration: 5400.0 };
        assert_eq!(sound.pieces_around(0.0, 120.0, 120.0), [0, 1, 2, 3]);
        assert_eq!(sound.pieces_around(300.0, 120.0, 120.0), [10, 11, 12, 13, 9, 8, 7, 6]);
        assert_eq!(sound.pieces_around(5390.0, 120.0, 120.0), [179, 178, 177, 176, 175]);
        let late = Sound { path: PathBuf::new(), stream: 0, start: 100.0, duration: 5400.0 };
        assert_eq!(late.pieces_around(100.0, 600.0, 60.0), [3, 4, 5]);
    }

    #[test]
    fn next_takes_fresh_pieces_before_failed_ones() {
        let speech = Speech::default();
        let all = arrived(&[(10, true), (11, true), (12, true), (9, true)], 100, true);
        assert_eq!(speech.next(&all), Some(10));
        failed(&speech, 10, 0, 0);
        assert_eq!(speech.next(&all), Some(11));
        heard(&speech, 11, 1);
        assert_eq!(speech.next(&all), Some(12));
        heard(&speech, 12, 1);
        assert_eq!(speech.next(&all), Some(9));
        heard(&speech, 9, 1);
        assert_eq!(speech.next(&all), Some(10));

        let skipped = Speech::default();
        assert_eq!(skipped.next(&arrived(&[(10, false), (11, true)], 100, false)), Some(11));
    }

    #[test]
    fn a_piece_is_heard_for_one_viewer_at_a_time() {
        let speech = Arc::new(Speech::default());
        let all = arrived(&[(10, true), (11, true)], 100, true);
        let (first, second) = (speech.claim(&all).unwrap(), speech.claim(&all).unwrap());
        assert_eq!((first.piece, second.piece), (10, 11));
        assert!(speech.claim(&all).is_none());
        drop(first);
        assert!(speech.busy(&all));
        assert_eq!(speech.next(&all), Some(10));
        let again = speech.claim(&all).unwrap();
        assert_eq!(again.piece, 10);
    }

    #[test]
    fn stretch_finds_the_unbroken_heard_sound() {
        let speech = Speech::default();
        for piece in [1, 2, 3, 5] {
            heard(&speech, piece, 1);
        }
        assert_eq!(speech.stretch(75.0), Some((30.0, 120.0)));
        assert_eq!(speech.stretch(130.0), None);
        assert_eq!(speech.stretch(150.0), Some((150.0, 180.0)));
        heard(&speech, 0, 1);
        assert_eq!(speech.stretch(0.0), Some((0.0, 120.0)));
    }

    #[test]
    fn next_waits_for_more_bytes_and_gives_up_after_three_whole_failures() {
        let speech = Speech::default();
        failed(&speech, 10, 1_000, 0);
        assert_eq!(speech.next(&arrived(&[(10, true)], 1_199, false)), None);
        assert_eq!(speech.next(&arrived(&[(10, true)], 1_200, false)), Some(10));

        failed(&speech, 10, 1_000, 2);
        assert_eq!(speech.next(&arrived(&[(10, true)], 1_000, true)), Some(10));
        failed(&speech, 10, 1_000, 3);
        assert_eq!(speech.next(&arrived(&[(10, true)], 10_000, true)), None);
        assert!(speech.unreadable());

        let before = Speech::default();
        failed(&before, 10, 100, 0);
        assert_eq!(before.next(&arrived(&[(10, true)], 10_000, true)), Some(10));
        assert!(!before.unreadable());

        let fresh = Speech::default();
        failed(&fresh, 10, 0, 1);
        failed(&fresh, 11, 0, 1);
        failed(&fresh, 12, 0, 1);
        assert!(fresh.unreadable());
        let all = arrived(&[(10, true), (11, true), (12, true), (13, true)], 10_000, true);
        assert_eq!(fresh.next(&all), None);
    }

    #[test]
    fn scores_keep_gaps_and_drop_trailing_unknown_pieces() {
        let speech = Speech::default();
        heard(&speech, 1, 1);
        heard(&speech, 3, 3);
        let (scores, first) = speech.scores(30.0, 150.0);
        assert_eq!(first, FRAMES_PER_PIECE);
        assert_eq!(scores.len(), 3 * FRAMES_PER_PIECE);
        assert!(scores[..FRAMES_PER_PIECE].iter().all(|s| *s == Some(1)));
        assert!(scores[FRAMES_PER_PIECE..2 * FRAMES_PER_PIECE].iter().all(|s| s.is_none()));
        assert!(scores[2 * FRAMES_PER_PIECE..].iter().all(|s| *s == Some(3)));
        assert!(speech.scores(120.0, 150.0).0.is_empty());
        assert!(speech.scores(0.0, 30.0).0.is_empty());
    }
}
