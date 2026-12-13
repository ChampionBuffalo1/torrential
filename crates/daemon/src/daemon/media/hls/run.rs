//! One ffmpeg writing one rendition to its stdout, and the task that reads it.
//!
//! The task cuts what ffmpeg writes into segments and hands them to the play. It reads only while
//! the play has room ahead of its player. Otherwise it waits, ffmpeg blocks on its full pipe, and
//! so stops reading the torrent too: no signals, and it works the same on every system.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Child;
use tokio::task::JoinHandle;
use torrential_core::Error;

use super::splitter::{Broken, Event, Splitter};

/// How long a reader with no room waits before it asks again.
const HOLD: Duration = Duration::from_millis(100);
/// Bytes read from ffmpeg at a time.
const CHUNK: usize = 64 * 1024;
/// Bytes of what ffmpeg prints that are kept, the latest. With `-v error` it prints little.
const KEPT: usize = 16 * 1024;
/// Lines of what ffmpeg printed that a failure's message carries.
const LINES: usize = 20;

/// What a reader tells the play, which answers how to go on.
pub enum Report {
    /// May it read more?
    Room,
    /// What it found in the bytes it read.
    Found(Vec<Event>),
    /// ffmpeg is done, one way or another. The reader stops after this.
    Ended(Outcome),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Go,
    /// No room: ask again shortly.
    Hold,
    /// The play no longer wants this run.
    Stop,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// ffmpeg exited cleanly at the end of the file.
    Clean,
    /// ffmpeg failed: why, for the player, and the last lines it printed, for the log.
    Failed { why: String, printed: String },
    /// ffmpeg wrote something the splitter refuses.
    Broken(String),
}

/// What hears a run's reports: the play, under its lock.
pub type Listener = Arc<dyn Fn(Report) -> Flow + Send + Sync>;

/// A running ffmpeg. Dropping it stops the reader, whose dropped child ffmpeg is killed.
pub struct Run {
    /// Tells this run's reports from those of runs before it.
    pub serial: u64,
    /// The segment it was started for.
    pub first: u32,
    /// The segment it collects now.
    pub next: u32,
    /// Segments it made that were fit to serve.
    pub made: u32,
    pub started: Instant,
    /// Whether it ended. An ended run is kept until the next starts, for what it says of its end.
    pub ended: bool,
    reader: JoinHandle<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Run {
    /// Starts `program` with `args`, whose output is cut at `starts` for a run started for segment
    /// `first`. `listener` hears what it makes.
    pub fn start(
        program: &Path,
        args: &[String],
        starts: Arc<[f64]>,
        first: u32,
        serial: u64,
        listener: Listener,
    ) -> Result<Run, Error> {
        let child = tokio::process::Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| crate::ffmpeg::cannot_run(program, &e))?;
        let reader = tokio::spawn(read(child, Splitter::new(starts, first), listener));
        Ok(Run { serial, first, next: first, made: 0, started: Instant::now(), ended: false, reader })
    }
}

/// Reads ffmpeg's output while the play has room for it, until ffmpeg is done or the play stops
/// wanting it.
async fn read(mut child: Child, mut splitter: Splitter, listener: Listener) {
    let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        listener(Report::Ended(failed("ffmpeg's output could not be read".to_string())));
        return;
    };
    let printed = Arc::new(Mutex::new(Vec::new()));
    let hearing = tokio::spawn(keep(stderr, printed.clone()));
    let mut buffer = vec![0; CHUNK];
    loop {
        match listener(Report::Room) {
            Flow::Stop => return,
            Flow::Hold => {
                tokio::time::sleep(HOLD).await;
                continue;
            }
            Flow::Go => {}
        }
        let read = match stdout.read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) => {
                listener(Report::Ended(failed(format!("ffmpeg's output could not be read: {e}"))));
                return;
            }
        };
        match splitter.push(&buffer[..read]) {
            Ok(events) if events.is_empty() => {}
            Ok(events) => {
                if listener(Report::Found(events)) == Flow::Stop {
                    return;
                }
            }
            Err(Broken(why)) => {
                listener(Report::Ended(Outcome::Broken(why)));
                return;
            }
        }
    }
    let status = child.wait().await;
    // Everything ffmpeg printed is read once it has exited, so a failure's reason is whole.
    let _ = hearing.await;
    let outcome = match status {
        Ok(status) if status.success() => match splitter.finish() {
            Ok(events) => {
                if !events.is_empty() && listener(Report::Found(events)) == Flow::Stop {
                    return;
                }
                Outcome::Clean
            }
            Err(Broken(why)) => Outcome::Broken(why),
        },
        Ok(status) => {
            let printed = String::from_utf8_lossy(&printed.lock().expect("no holder panics")).into_owned();
            Outcome::Failed {
                why: format!("ffmpeg cannot convert this file: {}", crate::ffmpeg::complaint(&printed)),
                printed: format!("{status}: {}", last_lines(&printed)),
            }
        }
        Err(e) => failed(format!("ffmpeg could not be waited for: {e}")),
    };
    listener(Report::Ended(outcome));
}

fn failed(why: String) -> Outcome {
    Outcome::Failed { why, printed: String::new() }
}

/// Keeps the latest `KEPT` bytes ffmpeg prints.
async fn keep(mut stderr: tokio::process::ChildStderr, printed: Arc<Mutex<Vec<u8>>>) {
    let mut buffer = [0; 1024];
    while let Ok(read @ 1..) = stderr.read(&mut buffer).await {
        let mut printed = printed.lock().expect("no holder panics");
        printed.extend_from_slice(&buffer[..read]);
        if printed.len() > KEPT {
            let over = printed.len() - KEPT;
            printed.drain(..over);
        }
    }
}

/// The last `LINES` lines ffmpeg printed, on one line.
fn last_lines(printed: &str) -> String {
    let lines: Vec<&str> = printed.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let shown = lines[lines.len().saturating_sub(LINES)..].join(" | ");
    if shown.is_empty() { "it printed nothing".to_string() } else { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_carries_the_last_lines_ffmpeg_printed_on_one_line() {
        let many: String = (1..=25).map(|n| format!("line {n}\n")).collect();
        let shown = last_lines(&format!("{many}\n  \n"));
        assert!(shown.starts_with("line 6 | line 7"), "{shown}");
        assert!(shown.ends_with("line 24 | line 25"), "{shown}");
        assert_eq!(last_lines(""), "it printed nothing");
    }
}
