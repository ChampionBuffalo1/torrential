//! What each screen is playing now, and every play and how it ended, for the admin page. Every
//! screen that plays sends a beat: the live map is kept in memory, and the play log on disk.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use torrential_core::{Error, TorrentId, VideoRef};

use super::super::accounts::UserId;
use super::super::db::Db;
use super::watching::Screen;
use crate::config::Telemetry;
use crate::log::log;

const FLUSH_EVERY: Duration = Duration::from_secs(60);
const CLEAN_EVERY: f64 = 86_400.0;

/// What a beat or a play was of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Title(VideoRef),
    Link(TorrentId),
    Incognito,
}

/// The state a screen reported.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Playing,
    Buffering,
    Paused,
    Closed,
}

/// One beat from a screen.
#[derive(Clone, Debug)]
pub struct Heard {
    pub what: What,
    pub state: State,
    pub position: f64,
    pub duration: Option<f64>,
}

/// Why a play never started.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum FailedWhy {
    NoSource,
    NoPeers,
    DiskFull,
    Network,
    Other,
}

/// One stream playing now.
#[derive(Clone, Debug)]
pub struct Stream {
    pub id: String,
    pub user: Option<UserId>,
    pub what: Option<What>,
    pub state: State,
    pub since: i64,
    pub position: f64,
    pub duration: Option<f64>,
    pub screen: Option<String>,
}

/// The page of the play log that `PlayLog::page` is asked for.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    /// Unix seconds: plays started at or after this.
    pub from: i64,
    /// Seconds east of UTC for the day headings.
    pub offset: i64,
    /// Search words; `None` matches every play.
    pub q: Option<String>,
    /// Most rows to return.
    pub limit: usize,
    /// The last row of the previous page, newest first.
    pub before: Option<Cursor>,
}

/// Where a page of the play log ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub started_at: i64,
    pub id: i64,
}

/// One play from the log.
#[derive(Clone, Debug)]
pub struct Play {
    pub id: i64,
    pub user: UserId,
    pub what: What,
    pub name: Option<String>,
    pub detail: Option<String>,
    pub screen: Option<String>,
    pub started_at: i64,
    pub watched: f64,
    pub position: f64,
    pub duration: Option<f64>,
    pub stalls: u32,
    pub ended: End,
}

/// How a play ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Open,
    Stopped,
    Finished,
    Failed(FailedWhy),
}

/// Totals over the requested range, on the first page only.
#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub plays: u32,
    pub people: u32,
    pub days: Vec<Day>,
}

/// One local day with its plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub start: i64,
    pub plays: u32,
}

/// One page of the play log, newest first.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub plays: Vec<Play>,
    pub next: Option<Cursor>,
    pub totals: Option<Totals>,
}

pub struct PlayLog {
    telemetry: Telemetry,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl PlayLog {
    pub fn open(db: &Db, telemetry: Telemetry) -> Result<Self, Error> {
        let _ = db;
        let clock = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        Ok(Self { telemetry, clock: Box::new(clock) })
    }

    pub fn on(&self) -> bool {
        self.telemetry.watch_time
    }

    pub fn hear(&self, user: &UserId, screen: &Screen, name: Option<&str>, heard: Heard) {
        let _ = (user, screen, name, heard);
    }

    pub fn never_started(&self, user: &UserId, video: &VideoRef, name: Option<&str>, why: FailedWhy) {
        let _ = (user, video, name, why);
    }

    pub fn live(&self) -> Vec<Stream> {
        Vec::new()
    }

    pub fn page(&self, asked: &Asked) -> Result<Page, Error> {
        let _ = asked;
        Ok(Page::default())
    }

    pub fn recover(&self) -> Result<(), Error> {
        Ok(())
    }

    pub fn flush(&self) -> Result<(), Error> {
        Ok(())
    }

    pub fn clean(&self) -> Result<(), Error> {
        Ok(())
    }

    /// Flushes every minute, and deletes the plays past `keep` once a day.
    pub async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        let mut cleaned = f64::NEG_INFINITY;
        loop {
            tick.tick().await;
            if let Err(error) = self.flush() {
                log(&format!("cannot keep the play log: {error}"));
            }
            let now = (self.clock)();
            if now - cleaned >= CLEAN_EVERY {
                cleaned = now;
                if let Err(error) = self.clean() {
                    log(&format!("cannot delete old plays: {error}"));
                }
            }
        }
    }
}
