//! Reads text subtitle tracks embedded in a video, a run of pieces at a time.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use torrential_sync::{Line, PIECE};

use super::ffmpeg;
use super::speech::Sound;
use crate::log::log;

const READ_WITHIN: Duration = Duration::from_secs(20);
const RUN_PIECES: usize = 10;

/// The lines of one embedded text subtitle track, by piece.
#[derive(Default)]
pub struct Written {
    pieces: Mutex<BTreeMap<u32, Vec<Line>>>,
}

impl Written {
    /// Reads the pieces not known yet, grouping neighbours into runs of at most ten.
    pub async fn read(&self, program: &Path, sound: &Sound, stream: u32, pieces: &[u32]) {
        let unknown: Vec<u32> = {
            let known = self.pieces.lock().expect("no holder panics");
            pieces.iter().copied().filter(|piece| !known.contains_key(piece)).collect()
        };
        for run in runs(&unknown) {
            let first = f64::from(run[0]) * PIECE;
            let last = f64::from(*run.last().expect("a run is not empty") + 1) * PIECE;
            let begin = first.max(sound.start);
            let end = last.min(sound.end());
            let result = if end <= begin {
                Err("nothing to read")
            } else {
                read_run(program, sound, stream, begin - sound.start, end - begin).await
            };
            match result {
                Ok(vtt) => {
                    let lines: Vec<Line> = crate::playback::subtitle::spoken(&vtt)
                        .into_iter()
                        .map(|line| Line { start: line.start + begin, end: line.end + begin })
                        .collect();
                    let mut known = self.pieces.lock().expect("no holder panics");
                    for (piece, lines) in by_piece(&lines, &run) {
                        known.insert(piece, lines);
                    }
                }
                Err(why) => {
                    let name = sound.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    log(&format!("written: {name} stream {stream} pieces {}-{}: {why}", run[0], *run.last().unwrap()));
                }
            }
        }
    }

    /// All known lines, in order of start.
    pub fn lines(&self) -> Vec<Line> {
        let pieces = self.pieces.lock().expect("no holder panics");
        let mut lines: Vec<Line> = pieces.values().flatten().copied().collect();
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines
    }
}

async fn read_run(program: &Path, sound: &Sound, stream: u32, t: f64, length: f64) -> Result<String, &'static str> {
    let mut command = tokio::process::Command::new(program);
    command.args(ffmpeg::written(&sound.path, stream, t, length)).stdin(Stdio::null()).kill_on_drop(true);
    crate::process::lowest_priority(&mut command);
    let output = match tokio::time::timeout(READ_WITHIN, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(_)) => return Err("ffmpeg cannot run"),
        Err(_) => return Err("ffmpeg took too long"),
    };
    if !output.status.success() || !output.stderr.is_empty() {
        return Err("ffmpeg could not read the subtitles there");
    }
    String::from_utf8(output.stdout).map_err(|_| "ffmpeg wrote text that is not UTF-8")
}

/// Groups sorted neighbours into runs of at most ten consecutive pieces.
fn runs(pieces: &[u32]) -> Vec<Vec<u32>> {
    let mut sorted: Vec<u32> = pieces.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut runs: Vec<Vec<u32>> = Vec::new();
    for piece in sorted {
        let joins =
            runs.last_mut().filter(|run| run.len() < RUN_PIECES && run.last().is_some_and(|&last| piece == last + 1));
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
    fn neighbours_join_into_runs_of_at_most_ten() {
        assert_eq!(runs(&[5]), vec![vec![5]]);
        assert_eq!(runs(&[5, 6, 7]), vec![vec![5, 6, 7]]);
        assert_eq!(runs(&[7, 5, 6, 6, 9]), vec![vec![5, 6, 7], vec![9]]);
        let long: Vec<u32> = (0..23).collect();
        assert_eq!(runs(&long), vec![(0..10).collect(), (10..20).collect(), vec![20, 21, 22]]);
        let split: Vec<u32> = [0, 1, 2, 4, 5].to_vec();
        assert_eq!(runs(&split), vec![vec![0, 1, 2], vec![4, 5]]);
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
