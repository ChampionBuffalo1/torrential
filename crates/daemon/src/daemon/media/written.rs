//! The lines of a text subtitle inside a video, read from what is on disk.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use tokio::time::Instant;
use torrential_core::metrics::{self, SubtitleSyncAudioOutcome};
use torrential_sync::{Line, PIECE};

use super::ffmpeg;
use super::speech::Sound;
use crate::log::log;

const READ_WITHIN: Duration = Duration::from_secs(20);
/// Two minutes, so a slow disk gets through one in time.
const RUN_PIECES: usize = 4;

/// Times a piece may take too long, the last ones alone, before it counts as empty.
const TRIES: u8 = 3;

/// The lines of one text track inside a video, by the piece they start in.
pub struct Written {
    stream: u32,
    pieces: Mutex<BTreeMap<u32, Vec<Line>>>,
    /// How often reading a piece took too long.
    late: Mutex<BTreeMap<u32, u8>>,
    /// Held while reading, so nothing is read twice.
    reading: tokio::sync::Mutex<()>,
}

/// What reads the lines, and until when the page waits for them.
pub struct Reader<'a> {
    pub program: &'a Path,
    pub sound: &'a Arc<Sound>,
    /// Bounds how many ffmpeg run at once.
    pub turns: &'a Arc<Semaphore>,
    pub deadline: Instant,
}

impl Written {
    pub fn new(stream: u32) -> Written {
        Written { stream, pieces: Mutex::default(), late: Mutex::default(), reading: tokio::sync::Mutex::default() }
    }

    /// Reads the lines of `pieces` that are not known. Returns whether all are by the deadline.
    pub async fn read(self: &Arc<Self>, reader: Reader<'_>, pieces: &[u32]) -> bool {
        if self.unknown(pieces).is_empty() {
            return true;
        }
        let Reader { program, sound, turns, deadline } = reader;
        let (written, program, sound, turns) = (self.clone(), program.to_path_buf(), sound.clone(), turns.clone());
        let wanted = pieces.to_vec();
        // A task, so a part that was started is kept when the page stops waiting.
        let reading = tokio::spawn(async move { written.fill(&program, &sound, &turns, &wanted, deadline).await });
        let _ = tokio::time::timeout_at(deadline, reading).await;
        self.unknown(pieces).is_empty()
    }

    async fn fill(&self, program: &Path, sound: &Sound, turns: &Semaphore, pieces: &[u32], deadline: Instant) {
        let _reading = self.reading.lock().await;
        let unknown = self.unknown(pieces);
        let late = self.late.lock().expect("no holder panics").clone();
        for run in runs(&unknown, |piece| late.contains_key(&piece)) {
            let Ok(_turn) = turns.acquire().await else { return };
            // The page may ask about another place by now.
            if Instant::now() >= deadline {
                return;
            }
            let begin = (f64::from(run[0]) * PIECE).max(sound.start);
            let end = (f64::from(run[run.len() - 1] + 1) * PIECE).min(sound.end());
            let started = Instant::now();
            let read = read(program, sound, self.stream, begin, end).await;
            let outcome = read.as_ref().map_or_else(|(outcome, _)| *outcome, |_| SubtitleSyncAudioOutcome::Ok);
            metrics::subtitle_sync_lines(outcome, started.elapsed().as_secs_f64());
            let lines = read.unwrap_or_else(|(_, why)| {
                let name = sound.path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
                log(&format!("subtitle: {name} stream {} from {begin:.0} s: {why}", self.stream));
                Vec::new()
            });
            if outcome == SubtitleSyncAudioOutcome::Timeout && self.again(&run) {
                continue;
            }
            // A part that cannot be read stays empty, so it is not tried again and again.
            self.pieces.lock().expect("no holder panics").extend(by_piece(&lines, &run));
        }
    }

    /// Notes that reading `run` took too long. Returns whether to try it again.
    fn again(&self, run: &[u32]) -> bool {
        let mut late = self.late.lock().expect("no holder panics");
        run.iter().fold(true, |again, &piece| {
            let times = late.entry(piece).or_default();
            *times += 1;
            again && *times < TRIES
        })
    }

    fn unknown(&self, pieces: &[u32]) -> Vec<u32> {
        let known = self.pieces.lock().expect("no holder panics");
        pieces.iter().copied().filter(|piece| !known.contains_key(piece)).collect()
    }

    /// All known lines, in order of start.
    pub fn lines(&self) -> Vec<Line> {
        let pieces = self.pieces.lock().expect("no holder panics");
        let mut lines: Vec<Line> = pieces.values().flatten().copied().collect();
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines
    }
}

type Failed = (SubtitleSyncAudioOutcome, &'static str);

/// The lines of `stream` from second `begin` to `end` of the file's own clock.
async fn read(program: &Path, sound: &Sound, stream: u32, begin: f64, end: f64) -> Result<Vec<Line>, Failed> {
    use SubtitleSyncAudioOutcome::{Failed, Timeout};
    if end <= begin {
        return Ok(Vec::new());
    }
    let mut command = tokio::process::Command::new(program);
    command
        .args(ffmpeg::written(stream, sound.stream))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::process::lowest_priority(&mut command);
    let run = async {
        let mut child = command.spawn()?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        // One that stopped early says so by its status.
        let _ = stdin.write_all(ffmpeg::part(&sound.path, begin, end).as_bytes()).await;
        drop(stdin);
        child.wait_with_output().await
    };
    let output = match tokio::time::timeout(READ_WITHIN, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(_)) => return Err((Failed, "ffmpeg cannot run")),
        Err(_) => return Err((Timeout, "ffmpeg took too long")),
    };
    // What it says on stderr is no failure: it complains about parts that are not on disk yet.
    if !output.status.success() {
        return Err((Failed, "ffmpeg could not read the subtitles there"));
    }
    let vtt = String::from_utf8_lossy(&output.stdout);
    let lines = crate::playback::subtitle::spoken(&vtt).into_iter();
    Ok(lines.map(|line| Line { start: line.start + begin, end: line.end + begin }).collect())
}

/// Sorted runs of at most `RUN_PIECES` neighbours. A piece that is `alone` is a run of its own.
fn runs(pieces: &[u32], alone: impl Fn(u32) -> bool) -> Vec<Vec<u32>> {
    let mut sorted: Vec<u32> = pieces.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut runs: Vec<Vec<u32>> = Vec::new();
    for piece in sorted {
        let joins = runs.last_mut().filter(|run| {
            run.len() < RUN_PIECES
                && !alone(piece)
                && !alone(run[0])
                && run.last().is_some_and(|&last| piece == last + 1)
        });
        match joins {
            Some(run) => run.push(piece),
            None => runs.push(vec![piece]),
        }
    }
    runs
}

/// Puts each line in the piece its start is in, and drops lines outside the run.
fn by_piece(lines: &[Line], run: &[u32]) -> BTreeMap<u32, Vec<Line>> {
    let mut out: BTreeMap<u32, Vec<Line>> = run.iter().map(|&piece| (piece, Vec::new())).collect();
    for &line in lines {
        if line.start < 0.0 {
            continue;
        }
        let piece = (line.start / PIECE).floor() as u32;
        if let Some(at) = out.get_mut(&piece) {
            at.push(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_join_into_runs_of_at_most_four() {
        let none = |_| false;
        assert_eq!(runs(&[5], none), vec![vec![5]]);
        assert_eq!(runs(&[5, 6, 7], none), vec![vec![5, 6, 7]]);
        assert_eq!(runs(&[7, 5, 6, 6, 9], none), vec![vec![5, 6, 7], vec![9]]);
        let long: Vec<u32> = (0..10).collect();
        assert_eq!(runs(&long, none), vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![8, 9]]);
        let split: Vec<u32> = [0, 1, 2, 4, 5].to_vec();
        assert_eq!(runs(&split, none), vec![vec![0, 1, 2], vec![4, 5]]);
        assert_eq!(runs(&[1, 2, 3, 4], |piece| piece == 2), vec![vec![1], vec![2], vec![3, 4]]);
    }

    #[test]
    fn a_piece_that_takes_too_long_is_tried_three_times() {
        let written = Written::new(3);
        assert!(written.again(&[1, 2]));
        assert!(written.again(&[1]));
        assert!(!written.again(&[1]));
        assert!(written.again(&[2]));
    }

    #[test]
    fn lines_are_sorted_into_the_piece_of_their_start_and_other_pieces_dropped() {
        let lines = [
            Line { start: 35.0, end: 36.0 },
            Line { start: 5.0, end: 7.0 },
            Line { start: 95.0, end: 97.0 },
            Line { start: 65.0, end: 66.0 },
        ];
        let found = by_piece(&lines, &[0, 2, 3]);
        assert_eq!(
            found,
            BTreeMap::from([
                (0, vec![Line { start: 5.0, end: 7.0 }]),
                (2, vec![Line { start: 65.0, end: 66.0 }]),
                (3, vec![Line { start: 95.0, end: 97.0 }]),
            ]),
            "a line at 35 s belongs to piece 1, which was not read, and an empty piece is kept"
        );
    }
}
