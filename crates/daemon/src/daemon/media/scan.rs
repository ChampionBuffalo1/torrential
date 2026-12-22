use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Semaphore, watch};
use torrential_core::metrics::{self, KeyframeScanOutcome};
use torrential_core::{Error, ErrorCode, TorrentId};

use super::super::db::{Db, sql_error};
use super::super::owner::StreamFile;
use super::{Kept, ffmpeg, keyframes, name};
use crate::log::{log, persist};

const PLAY_WAITS: Duration = Duration::from_secs(60);
const LEAST_TIME: Duration = Duration::from_secs(60);
const SLOWEST_BYTES_A_SECOND: u64 = 10_000_000;
const FAILURES_KEPT: usize = 64;

type Times = Option<Arc<[f64]>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    id: TorrentId,
    index: u32,
    stream: u32,
    size: u64,
    modified: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Scanned {
    Found(Arc<[f64]>),
    Unusable,
    Running,
}

impl From<Times> for Scanned {
    fn from(times: Times) -> Self {
        times.map_or(Self::Unusable, Self::Found)
    }
}

pub struct Scans(Arc<Inner>);

struct Inner {
    conn: Mutex<Connection>,
    path: PathBuf,
    turn: Semaphore,
    running: Mutex<HashMap<Key, watch::Receiver<Option<Times>>>>,
    failed: Mutex<Kept<Key, ()>>,
}

impl Scans {
    pub fn open(db: &Db) -> Result<Self, Error> {
        Ok(Self(Arc::new(Inner {
            conn: Mutex::new(db.open()?),
            path: db.path().to_path_buf(),
            turn: Semaphore::new(1),
            running: Mutex::default(),
            failed: Mutex::new(Kept::new(FAILURES_KEPT)),
        })))
    }

    pub async fn keyframes(
        &self,
        ffprobe: &Path,
        id: TorrentId,
        index: u32,
        stream: u32,
        file: &StreamFile,
    ) -> Result<Scanned, Error> {
        let key = Key { id, index, stream, size: file.size, modified: modified(&file.path).await? };
        let mut scan = {
            let mut running = self.0.running.lock().expect("no holder panics");
            match running.get(&key) {
                Some(scan) => scan.clone(),
                None => {
                    if let Some(known) = self.0.known(&key)? {
                        metrics::keyframe_scan(KeyframeScanOutcome::CacheHit);
                        return Ok(known.into());
                    }
                    let (done, scan) = watch::channel(None);
                    running.insert(key.clone(), scan.clone());
                    let (inner, ffprobe, file) = (self.0.clone(), ffprobe.to_path_buf(), file.clone());
                    tokio::spawn(async move { inner.run(&ffprobe, key, &file, done).await });
                    scan
                }
            }
        };
        match tokio::time::timeout(PLAY_WAITS, scan.wait_for(Option::is_some)).await {
            Ok(Ok(times)) => Ok(times.clone().flatten().into()),
            Ok(Err(_)) => Ok(Scanned::Unusable),
            Err(_) => Ok(Scanned::Running),
        }
    }
}

impl Inner {
    async fn run(&self, ffprobe: &Path, key: Key, file: &StreamFile, done: watch::Sender<Option<Times>>) {
        let queued = Instant::now();
        let _turn = self.turn.acquire().await;
        metrics::keyframe_scan_queue(queued.elapsed().as_secs_f64());
        let name = name(file);
        log(&format!("keyframes: ffprobe scans {name}, which has no index"));
        let started = Instant::now();
        let limit = LEAST_TIME + Duration::from_secs(file.size / SLOWEST_BYTES_A_SECOND);
        let scanned = tokio::time::timeout(limit, scan(ffprobe, key.stream, &file.path))
            .await
            .unwrap_or_else(|_| Err((KeyframeScanOutcome::Timeout, format!("took over {} s", limit.as_secs()))));
        let took = started.elapsed().as_secs_f64();
        let (outcome, times) = match scanned {
            Ok(times) => {
                log(&format!("keyframes: found {} in {name} in {took:.1} s", times.len()));
                (KeyframeScanOutcome::Ok, Some(Arc::from(times)))
            }
            Err((outcome, why)) => {
                log(&format!("keyframes: the scan of {name} gave no list after {took:.1} s: {why}"));
                (outcome, None)
            }
        };
        metrics::keyframe_scan(outcome);
        metrics::keyframe_scan_duration(outcome, took);
        if matches!(outcome, KeyframeScanOutcome::Failed | KeyframeScanOutcome::Timeout) {
            self.failed.lock().expect("no holder panics").put(key.clone(), ());
        } else if !persist("save the keyframes ffprobe found", self.save(&key, times.as_deref().unwrap_or_default())) {
            log(&format!("keyframes: {name} is scanned again by the next play"));
        }
        self.running.lock().expect("no holder panics").remove(&key);
        done.send_replace(Some(times));
    }

    fn known(&self, key: &Key) -> Result<Option<Times>, Error> {
        if self.failed.lock().expect("no holder panics").get(key).is_some() {
            return Ok(Some(None));
        }
        let conn = self.conn.lock().expect("no holder panics");
        let saved: Option<Vec<u8>> = conn
            .query_row(
                "SELECT times FROM keyframes \
                 WHERE job = ?1 AND file = ?2 AND stream = ?3 AND size = ?4 AND modified = ?5",
                params![key.id.to_hex(), key.index, key.stream, key.size as i64, key.modified],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| sql_error(&self.path, e))?;
        Ok(saved.map(|bytes| {
            let times: Vec<f64> = bytes.as_chunks::<8>().0.iter().map(|time| f64::from_le_bytes(*time)).collect();
            (!times.is_empty()).then(|| times.into())
        }))
    }

    fn save(&self, key: &Key, times: &[f64]) -> Result<(), Error> {
        let bytes: Vec<u8> = times.iter().flat_map(|time| time.to_le_bytes()).collect();
        let conn = self.conn.lock().expect("no holder panics");
        conn.execute(
            "INSERT OR REPLACE INTO keyframes (job, file, stream, size, modified, times) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key.id.to_hex(), key.index, key.stream, key.size as i64, key.modified, bytes],
        )
        .map(|_| ())
        .map_err(|e| sql_error(&self.path, e))
    }
}

async fn modified(path: &Path) -> Result<i64, Error> {
    let modified = tokio::fs::metadata(path)
        .await
        .and_then(|metadata| metadata.modified())
        .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot read {}: {e}", path.display())))?;
    Ok(modified.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos() as i64))
}

async fn scan(ffprobe: &Path, stream: u32, path: &Path) -> Result<Vec<f64>, (KeyframeScanOutcome, String)> {
    let failed = |why: String| (KeyframeScanOutcome::Failed, why);
    let mut command = tokio::process::Command::new(ffprobe);
    command
        .args(ffmpeg::packets(path, stream))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::process::lowest_priority(&mut command);
    let mut child = command.spawn().map_err(|e| failed(crate::ffmpeg::cannot_run(ffprobe, &e).message))?;
    let stdout = child.stdout.take().ok_or_else(|| failed("its output cannot be read".to_string()))?;
    let mut lines = BufReader::new(stdout).lines();
    let mut packets = Packets::default();
    while let Some(line) = lines.next_line().await.map_err(|e| failed(e.to_string()))? {
        packets.read(&line);
    }
    let status = child.wait().await.map_err(|e| failed(e.to_string()))?;
    if !status.success() {
        return Err(failed(format!("ffprobe ended with {status}")));
    }
    metrics::keyframe_scan_untimed(packets.untimed);
    packets.keyframes()
}

#[derive(Default)]
struct Packets {
    times: Vec<f64>,
    untimed: u64,
    backwards: Option<(f64, f64)>,
}

impl Packets {
    fn read(&mut self, line: &str) {
        let mut fields = line.trim().split(',');
        let (Some(time), Some(flags)) = (fields.next(), fields.next()) else { return };
        if !flags.contains('K') {
            return;
        }
        let Some(time) = time.parse::<f64>().ok().filter(|time| time.is_finite()) else {
            self.untimed += 1;
            return;
        };
        if let Some(&last) = self.times.last()
            && time < last
        {
            self.backwards.get_or_insert((last, time));
        }
        self.times.push(time);
    }

    fn keyframes(self) -> Result<Vec<f64>, (KeyframeScanOutcome, String)> {
        if let Some((from, to)) = self.backwards {
            let why = format!("its keyframes go back from {from:.3} to {to:.3} s");
            return Err((KeyframeScanOutcome::Backwards, why));
        }
        keyframes::tidy(self.times)
            .ok_or_else(|| (KeyframeScanOutcome::NoKeyframes, "ffprobe found no keyframe with a time".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(csv: &str) -> (Result<Vec<f64>, KeyframeScanOutcome>, u64) {
        let mut packets = Packets::default();
        csv.lines().for_each(|line| packets.read(line));
        let untimed = packets.untimed;
        (packets.keyframes().map_err(|(outcome, _)| outcome), untimed)
    }

    #[test]
    fn keyframes_are_read_from_packets_whatever_else_their_flags_and_lines_hold() {
        let csv = "1.483333,K__\n1.608333,___\n1.525000,___\n\n4.483333,K_D\n4.483333,K__,\r\n\nN/A,K__\nnan,K__\n\
                   inf,K_C\n7.400000,_D_\n7.483333,K__\njunk\n";
        assert_eq!(read(csv), (Ok(vec![1.483333, 4.483333, 7.483333]), 3));
    }

    #[test]
    fn a_scan_without_a_timed_keyframe_or_whose_times_go_back_gives_no_list() {
        assert_eq!(read("").0, Err(KeyframeScanOutcome::NoKeyframes));
        assert_eq!(read("0.04,___\nN/A,K__\n").0, Err(KeyframeScanOutcome::NoKeyframes));
        assert_eq!(read("0.0,K__\n5.0,K__\n10.0,K__\n0.0,K__\n5.0,K__\n").0, Err(KeyframeScanOutcome::Backwards));
        assert_eq!(read("0.0,K__\n5.0,K__\n4.96,___\n10.0,K__\n").0, Ok(vec![0.0, 5.0, 10.0]));
    }
}
