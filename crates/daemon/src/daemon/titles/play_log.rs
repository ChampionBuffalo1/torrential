//! What each screen is playing now, and every play and how it ended, for the admin page. Every
//! screen that plays sends a beat: the live map is kept in memory, and the play log on disk.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{Connection, TransactionBehavior, params, params_from_iter};
use serde::{Deserialize, Serialize};
use torrential_core::metrics::{self, LiveStreamState, PlayLogEnd, PlayLogOperation, PlayLogOutcome};
use torrential_core::watching::finished;
use torrential_core::{Error, TorrentId, VideoRef};

use super::super::BoxFuture;
use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::db::{Db, sql_error};
use super::super::owner::Command;
use super::watch_time::watched_between;
use super::watching::Screen;
use crate::config::{Incognito, Telemetry};
use crate::log::log;

const FLUSH_EVERY: Duration = Duration::from_secs(60);
const CLEAN_EVERY: f64 = 86_400.0;
/// A stream is gone after this long without a beat.
const SILENT_AFTER: f64 = 90.0;
/// The same person, screen and video within this long continues the same play.
const CONTINUES_FOR: f64 = 30.0 * 60.0;
/// Repeated failures of one video by one person within this long keep one row.
const FAILURE_CONTINUES_FOR: f64 = 10.0 * 60.0;
/// A play under this many seconds of watching that never failed is dropped at the flush.
const DROPPED_BELOW: f64 = 5.0;

const INSERT: &str = "INSERT INTO play_log \
    (user, kind, video, name, detail, screen, started_at, seen_at, watched, position, duration, stalls, ended, why) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)";
const UPDATE: &str = "UPDATE play_log SET name = ?1, detail = ?2, screen = ?3, seen_at = ?4, \
    watched = ?5, position = ?6, duration = ?7, stalls = ?8, ended = ?9, why = ?10 WHERE id = ?11";
/// Groups the plays that share an entry on a page.
const ONE_ENTRY: &str = " GROUP BY p.user, p.kind, p.video, p.ended = 'failed'";

const DELETE_ENTRY: &str = "DELETE FROM play_log WHERE ended != 'open' \
    AND (user, kind, video, ended = 'failed') = \
    (SELECT user, kind, video, ended = 'failed' FROM play_log WHERE id = ?1) RETURNING id";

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

impl FailedWhy {
    fn as_str(self) -> &'static str {
        match self {
            Self::NoSource => "no_source",
            Self::NoPeers => "no_peers",
            Self::DiskFull => "disk_full",
            Self::Network => "network",
            Self::Other => "other",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "no_source" => Self::NoSource,
            "no_peers" => Self::NoPeers,
            "disk_full" => Self::DiskFull,
            "network" => Self::Network,
            "other" => Self::Other,
            _ => return None,
        })
    }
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

/// One page of the play log, newest first. Someone's plays of one video are a single entry, as
/// the latest left it. Failures to start have an entry of their own.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub plays: Vec<Play>,
    pub next: Option<Cursor>,
    pub totals: Option<Totals>,
}

#[derive(Default)]
struct LookedUp {
    titles: HashMap<VideoRef, String>,
    links: HashMap<TorrentId, String>,
}

type NamesFuture = BoxFuture<'static, LookedUp>;
type NameLookup = Arc<dyn Fn(Vec<VideoRef>, Vec<TorrentId>) -> NamesFuture + Send + Sync>;

#[derive(Clone)]
struct Live {
    id: u64,
    user: UserId,
    what: What,
    state: State,
    since: i64,
    started_at: i64,
    position: f64,
    duration: Option<f64>,
    last_seen: f64,
    screen_name: Option<String>,
    record: Option<u64>,
}

struct Record {
    id: Option<i64>,
    user: UserId,
    what: What,
    screen_key: Option<Screen>,
    screen_name: Option<String>,
    name: Option<String>,
    detail: Option<String>,
    started_at: i64,
    seen_at: i64,
    watched: f64,
    position: f64,
    duration: Option<f64>,
    stalls: u32,
    ended: End,
    dirty: bool,
    last_at: f64,
    last_position: f64,
    last_playing: bool,
}

/// A changed play as the flush found it, written without the state lock.
struct Saved {
    key: u64,
    id: Option<i64>,
    dropped: bool,
    user: UserId,
    kind: &'static str,
    video: String,
    name: Option<String>,
    detail: Option<String>,
    screen: Option<String>,
    started_at: i64,
    seen_at: i64,
    watched: f64,
    position: f64,
    duration: Option<f64>,
    stalls: u32,
    ended: End,
}

/// Writes `saved` in one transaction. Answers the id of each play it inserted, in order.
fn write_rows(conn: &mut Connection, path: &std::path::Path, saved: &[Saved]) -> Result<Vec<Option<i64>>, Error> {
    let fail = |e| sql_error(path, e);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(fail)?;
    let mut ids = Vec::with_capacity(saved.len());
    {
        let mut insert = tx.prepare(INSERT).map_err(fail)?;
        let mut update = tx.prepare(UPDATE).map_err(fail)?;
        let mut delete = tx.prepare("DELETE FROM play_log WHERE id = ?1").map_err(fail)?;
        for row in saved {
            let (ended, why) = end_columns(row.ended);
            let id = match (row.dropped, row.id) {
                (true, Some(id)) => {
                    delete.execute([id]).map_err(fail)?;
                    None
                }
                (true, None) => None,
                (false, Some(id)) => {
                    update
                        .execute(params![
                            row.name.as_deref(),
                            row.detail.as_deref(),
                            row.screen.as_deref(),
                            row.seen_at,
                            row.watched,
                            row.position,
                            row.duration,
                            row.stalls as i64,
                            ended,
                            why,
                            id,
                        ])
                        .map_err(fail)?;
                    None
                }
                (false, None) => {
                    insert
                        .execute(params![
                            &row.user,
                            row.kind,
                            row.video,
                            row.name.as_deref(),
                            row.detail.as_deref(),
                            row.screen.as_deref(),
                            row.started_at,
                            row.seen_at,
                            row.watched,
                            row.position,
                            row.duration,
                            row.stalls as i64,
                            ended,
                            why,
                        ])
                        .map_err(fail)?;
                    Some(tx.last_insert_rowid())
                }
            };
            ids.push(id);
        }
    }
    tx.commit().map_err(fail)?;
    Ok(ids)
}

#[derive(Default)]
struct Inner {
    live: HashMap<(UserId, Screen), Live>,
    records: HashMap<u64, Record>,
    next_live: u64,
    next_record: u64,
}

impl Inner {
    fn next_live_id(&mut self) -> u64 {
        self.next_live += 1;
        self.next_live
    }

    fn next_record_key(&mut self) -> u64 {
        self.next_record += 1;
        self.next_record
    }

    fn live_counts(&self) -> [usize; 3] {
        let mut counts = [0; 3];
        for live in self.live.values() {
            match live.state {
                State::Playing => counts[0] += 1,
                State::Buffering => counts[1] += 1,
                State::Paused => counts[2] += 1,
                State::Closed => {}
            }
        }
        counts
    }

    fn expire(&mut self, now: f64) {
        let gone: Vec<(UserId, Screen)> = self
            .live
            .iter()
            .filter(|(_, live)| now - live.last_seen >= SILENT_AFTER)
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            if let Some(live) = self.live.remove(&key) {
                if let Some(record) = live.record {
                    self.close(record);
                }
            }
        }
    }

    fn close(&mut self, key: u64) {
        if let Some(record) = self.records.get_mut(&key) {
            record.last_playing = false;
            if record.ended == End::Open {
                record.ended = ended_at(record.position, record.duration);
                record.dirty = true;
            }
        }
    }

    fn prune(&mut self, now: f64) {
        let live: HashSet<u64> = self.live.values().filter_map(|live| live.record).collect();
        self.records
            .retain(|key, record| record.dirty || live.contains(key) || now - record.seen_at as f64 <= CONTINUES_FOR);
    }

    fn unresolved(&self) -> (Vec<VideoRef>, Vec<TorrentId>) {
        let mut seen_titles = HashSet::new();
        let mut seen_links = HashSet::new();
        let mut videos = Vec::new();
        let mut links = Vec::new();
        for record in self.records.values() {
            match &record.what {
                What::Title(video) if record.name.is_none() && seen_titles.insert(video.clone()) => {
                    videos.push(video.clone());
                }
                What::Link(id) if record.name.is_none() && seen_links.insert(*id) => links.push(*id),
                _ => {}
            }
        }
        (videos, links)
    }

    /// Names the plays the lookup answered for, then copies out every changed play and marks it
    /// saved. A flush that fails marks them changed again.
    fn take_dirty(&mut self, looked_up: bool, names: &LookedUp) -> Result<Vec<Saved>, Error> {
        if looked_up {
            for record in self.records.values_mut() {
                match &record.what {
                    What::Title(video) if record.name.is_none() => {
                        let text = names.titles.get(video).cloned().unwrap_or_else(|| video.to_string());
                        let (name, detail) = split_title_name(video, &text);
                        record.name = Some(name);
                        record.detail = detail;
                        record.dirty = true;
                    }
                    What::Link(id) => {
                        if let Some(name) = names.links.get(id)
                            && record.name.as_deref() != Some(name)
                        {
                            record.name = Some(name.clone());
                            record.dirty = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        let live: HashSet<u64> = self.live.values().filter_map(|live| live.record).collect();
        let mut saved = Vec::new();
        for (key, record) in &self.records {
            if !record.dirty {
                continue;
            }
            let (kind, video) = what_columns(&record.what)?;
            saved.push(Saved {
                key: *key,
                id: record.id,
                dropped: !live.contains(key)
                    && record.watched < DROPPED_BELOW
                    && !matches!(record.ended, End::Failed(_)),
                user: record.user.clone(),
                kind,
                video,
                name: record.name.clone(),
                detail: record.detail.clone(),
                screen: record.screen_name.clone(),
                started_at: record.started_at,
                seen_at: record.seen_at,
                watched: record.watched,
                position: record.position,
                duration: record.duration,
                stalls: record.stalls,
                ended: record.ended,
            });
        }
        for row in &saved {
            if let Some(record) = self.records.get_mut(&row.key) {
                record.dirty = false;
            }
        }
        Ok(saved)
    }

    fn matching_record(&self, user: &UserId, screen: &Screen, what: &What, now: f64) -> Option<u64> {
        self.records
            .iter()
            .filter(|(_, record)| {
                record.user == *user
                    && record.screen_key.as_ref() == Some(screen)
                    && record.what == *what
                    && !matches!(record.ended, End::Failed(_))
                    && now - record.seen_at as f64 <= CONTINUES_FOR
            })
            .max_by_key(|(key, record)| (record.seen_at, **key))
            .map(|(key, _)| *key)
    }

    fn matching_failure(&self, user: &UserId, video: &VideoRef, now: f64) -> Option<u64> {
        self.records
            .iter()
            .filter(|(_, record)| {
                record.user == *user
                    && matches!(&record.what, What::Title(record_video) if record_video == video)
                    && matches!(record.ended, End::Failed(_))
                    && now - record.seen_at as f64 <= FAILURE_CONTINUES_FOR
            })
            .max_by_key(|(key, record)| (record.seen_at, **key))
            .map(|(key, _)| *key)
    }

    fn open_record(&self, user: &UserId, screen: &Screen, what: &What) -> Option<u64> {
        self.records
            .iter()
            .filter(|(_, record)| {
                record.user == *user
                    && record.screen_key.as_ref() == Some(screen)
                    && record.what == *what
                    && record.ended == End::Open
            })
            .max_by_key(|(key, record)| (record.seen_at, **key))
            .map(|(key, _)| *key)
    }

    fn continue_or_start(
        &mut self,
        user: &UserId,
        screen: &Screen,
        name: Option<&str>,
        what: &What,
        position: f64,
        duration: Option<f64>,
        now: f64,
        t: i64,
        playing: bool,
    ) -> u64 {
        if let Some(key) = self.matching_record(user, screen, what, now) {
            if let Some(record) = self.records.get_mut(&key) {
                apply_beat(record, position, duration, now, t, playing, name);
                record.ended = End::Open;
                record.dirty = true;
            }
            return key;
        }
        let key = self.next_record_key();
        self.records.insert(
            key,
            Record {
                id: None,
                user: user.clone(),
                what: what.clone(),
                screen_key: Some(screen.clone()),
                screen_name: name.map(str::to_string),
                name: None,
                detail: None,
                started_at: t,
                seen_at: t,
                watched: 0.0,
                position,
                duration,
                stalls: 0,
                ended: End::Open,
                dirty: true,
                last_at: now,
                last_position: position,
                last_playing: playing,
            },
        );
        key
    }

    fn start_live(
        &mut self,
        key: (UserId, Screen),
        user: &UserId,
        screen: &Screen,
        name: Option<&str>,
        heard: Heard,
        now: f64,
        t: i64,
        logged: bool,
    ) {
        let id = self.next_live_id();
        let mut live = Live {
            id,
            user: user.clone(),
            what: heard.what.clone(),
            state: heard.state,
            since: t,
            started_at: t,
            position: heard.position,
            duration: heard.duration,
            last_seen: now,
            screen_name: name.map(str::to_string),
            record: None,
        };
        if logged {
            let playing = heard.state == State::Playing;
            if heard.state == State::Playing {
                let record = self.continue_or_start(
                    user,
                    screen,
                    name,
                    &heard.what,
                    heard.position,
                    heard.duration,
                    now,
                    t,
                    playing,
                );
                live.record = Some(record);
            } else if let Some(record) = self.matching_record(user, screen, &heard.what, now) {
                if let Some(found) = self.records.get_mut(&record) {
                    apply_beat(found, heard.position, heard.duration, now, t, playing, name);
                    found.ended = End::Open;
                    found.dirty = true;
                }
                live.record = Some(record);
            }
        }
        self.live.insert(key, live);
    }

    fn hear(
        &mut self,
        user: &UserId,
        screen: &Screen,
        name: Option<&str>,
        heard: Heard,
        now: f64,
        telemetry: &Telemetry,
    ) {
        self.expire(now);
        let t = now.floor() as i64;
        let key = (user.clone(), screen.clone());
        let playing = heard.state == State::Playing;
        let logged = telemetry.watch_time && !matches!(heard.what, What::Incognito);

        if heard.state == State::Closed {
            if self.live.get(&key).is_some_and(|live| live.what != heard.what) {
                return;
            }
            if let Some(live) = self.live.remove(&key) {
                if let Some(record_key) = live.record {
                    if let Some(record) = self.records.get_mut(&record_key) {
                        apply_beat(record, heard.position, heard.duration, now, t, false, name);
                        record.ended = ended_at(record.position, record.duration);
                        record.dirty = true;
                    }
                }
            } else if logged
                && let Some(record_key) = self.open_record(user, screen, &heard.what)
                && let Some(record) = self.records.get_mut(&record_key)
            {
                apply_beat(record, heard.position, heard.duration, now, t, false, name);
                record.ended = ended_at(record.position, record.duration);
                record.dirty = true;
            }
            return;
        }

        if matches!(heard.what, What::Incognito) && telemetry.incognito == Incognito::None {
            if let Some(live) = self.live.remove(&key) {
                if let Some(record_key) = live.record {
                    self.close(record_key);
                }
            }
            return;
        }

        if let Some(live) = self.live.get(&key).cloned() {
            if live.what != heard.what {
                if let Some(record_key) = live.record {
                    self.close(record_key);
                }
                self.start_live(key, user, screen, name, heard, now, t, logged);
            } else {
                let mut live = live;
                let old_state = live.state;
                if old_state != heard.state {
                    live.since = t;
                }
                live.state = heard.state;
                live.position = heard.position;
                live.duration = heard.duration.or(live.duration);
                live.last_seen = now;
                if name.is_some() {
                    live.screen_name = name.map(str::to_string);
                }
                if logged {
                    if let Some(record_key) = live.record {
                        if let Some(record) = self.records.get_mut(&record_key) {
                            apply_beat(record, heard.position, heard.duration, now, t, playing, name);
                            if old_state == State::Playing && heard.state == State::Buffering {
                                record.stalls += 1;
                            }
                            record.ended = End::Open;
                            record.dirty = true;
                        }
                    } else if heard.state == State::Playing {
                        let record = self.continue_or_start(
                            user,
                            screen,
                            name,
                            &heard.what,
                            heard.position,
                            heard.duration,
                            now,
                            t,
                            playing,
                        );
                        live.record = Some(record);
                    } else if let Some(record_key) = self.matching_record(user, screen, &heard.what, now) {
                        if let Some(record) = self.records.get_mut(&record_key) {
                            apply_beat(record, heard.position, heard.duration, now, t, playing, name);
                            record.ended = End::Open;
                            record.dirty = true;
                        }
                        live.record = Some(record_key);
                    }
                }
                self.live.insert(key, live);
            }
        } else {
            self.start_live(key, user, screen, name, heard, now, t, logged);
        }
    }

    fn failed(&mut self, user: &UserId, video: &VideoRef, name: Option<&str>, why: FailedWhy, now: f64) {
        let t = now.floor() as i64;
        self.prune(now);
        if let Some(key) = self.matching_failure(user, video, now) {
            if let Some(record) = self.records.get_mut(&key) {
                record.ended = End::Failed(why);
                record.seen_at = t;
                if name.is_some() {
                    record.screen_name = name.map(str::to_string);
                }
                record.dirty = true;
            }
            return;
        }
        let key = self.next_record_key();
        self.records.insert(
            key,
            Record {
                id: None,
                user: user.clone(),
                what: What::Title(video.clone()),
                screen_key: None,
                screen_name: name.map(str::to_string),
                name: None,
                detail: None,
                started_at: t,
                seen_at: t,
                watched: 0.0,
                position: 0.0,
                duration: None,
                stalls: 0,
                ended: End::Failed(why),
                dirty: true,
                last_at: now,
                last_position: 0.0,
                last_playing: false,
            },
        );
    }

    fn streams(&mut self, now: f64) -> Vec<Stream> {
        self.expire(now);
        let mut lives: Vec<&Live> = self.live.values().collect();
        lives.sort_by(|a, b| {
            rank(a.state)
                .cmp(&rank(b.state))
                .then_with(|| b.started_at.cmp(&a.started_at))
                .then_with(|| b.id.cmp(&a.id))
        });
        lives
            .into_iter()
            .map(|live| match live.what {
                What::Incognito => Stream {
                    id: live.id.to_string(),
                    user: None,
                    what: None,
                    state: live.state,
                    since: live.since,
                    position: live.position,
                    duration: live.duration,
                    screen: None,
                },
                _ => Stream {
                    id: live.id.to_string(),
                    user: Some(live.user.clone()),
                    what: Some(live.what.clone()),
                    state: live.state,
                    since: live.since,
                    position: live.position,
                    duration: live.duration,
                    screen: live.screen_name.clone(),
                },
            })
            .collect()
    }
}

fn rank(state: State) -> u8 {
    match state {
        State::Buffering => 0,
        State::Playing => 1,
        State::Paused => 2,
        State::Closed => 3,
    }
}

fn ended_at(position: f64, duration: Option<f64>) -> End {
    if finished(position, duration) { End::Finished } else { End::Stopped }
}

fn apply_beat(
    record: &mut Record,
    position: f64,
    duration: Option<f64>,
    now: f64,
    t: i64,
    playing: bool,
    name: Option<&str>,
) {
    let added = watched_between(record.last_at, record.last_position, record.last_playing, now, position, playing);
    record.watched += added;
    record.last_at = now;
    record.last_position = position;
    record.last_playing = playing;
    record.position = position;
    record.duration = duration.or(record.duration);
    record.seen_at = t;
    if name.is_some() {
        record.screen_name = name.map(str::to_string);
    }
}

pub struct PlayLog {
    telemetry: Telemetry,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    conn: Mutex<Connection>,
    path: PathBuf,
    state: Mutex<Inner>,
    names: Mutex<Option<NameLookup>>,
}

impl PlayLog {
    pub fn open(db: &Db, telemetry: Telemetry) -> Result<Self, Error> {
        let log = Self::with_clock(db, telemetry, || {
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
        })?;
        log.recover()?;
        Ok(log)
    }

    fn with_clock(
        db: &Db,
        telemetry: Telemetry,
        clock: impl Fn() -> f64 + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let (conn, path) = (Mutex::new(db.open()?), db.path().to_path_buf());
        Ok(Self { telemetry, clock: Box::new(clock), conn, path, state: Mutex::default(), names: Mutex::default() })
    }

    fn state(&self) -> MutexGuard<'_, Inner> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn name_lookup(&self) -> Option<NameLookup> {
        self.names.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Looks title names up through `ctx.titles.names` and link names through the owner's downloads
    /// when flushing plays to disk.
    pub(crate) fn names_from(&self, ctx: Weak<Ctx>) {
        let lookup: NameLookup = Arc::new(move |videos: Vec<VideoRef>, links: Vec<TorrentId>| {
            let ctx = ctx.clone();
            Box::pin(async move {
                let Some(ctx) = ctx.upgrade() else { return LookedUp::default() };
                let titles = if videos.is_empty() { HashMap::new() } else { ctx.titles.names(videos).await };
                let links = if links.is_empty() {
                    HashMap::new()
                } else {
                    match ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await {
                        Ok(jobs) => jobs.into_iter().filter_map(|job| job.name.map(|name| (job.id, name))).collect(),
                        Err(_) => HashMap::new(),
                    }
                };
                LookedUp { titles, links }
            })
        });
        *self.names.lock().unwrap_or_else(PoisonError::into_inner) = Some(lookup);
    }

    #[cfg(test)]
    fn names_by(&self, names: impl Fn(Vec<VideoRef>) -> HashMap<VideoRef, String> + Send + Sync + 'static) {
        let names = Arc::new(names);
        self.lookup_by(move |videos, _| LookedUp { titles: names(videos), links: HashMap::new() });
    }

    #[cfg(test)]
    fn lookup_by(&self, lookup: impl Fn(Vec<VideoRef>, Vec<TorrentId>) -> LookedUp + Send + Sync + 'static) {
        let lookup = Arc::new(lookup);
        let installed: NameLookup = Arc::new(move |videos, links| {
            let found = lookup(videos, links);
            Box::pin(std::future::ready(found))
        });
        *self.names.lock().unwrap_or_else(PoisonError::into_inner) = Some(installed);
    }

    pub fn on(&self) -> bool {
        self.telemetry.watch_time
    }

    fn report_live(&self, counts: [usize; 3]) {
        metrics::live_streams(LiveStreamState::Playing, counts[0]);
        metrics::live_streams(LiveStreamState::Buffering, counts[1]);
        metrics::live_streams(LiveStreamState::Paused, counts[2]);
    }

    pub fn hear(&self, user: &UserId, screen: &Screen, name: Option<&str>, heard: Heard) {
        let now = (self.clock)();
        let counts = {
            let mut inner = self.state();
            inner.hear(user, screen, name, heard, now, &self.telemetry);
            inner.live_counts()
        };
        self.report_live(counts);
    }

    pub fn never_started(&self, user: &UserId, video: &VideoRef, name: Option<&str>, why: FailedWhy) {
        if !self.telemetry.watch_time {
            return;
        }
        let now = (self.clock)();
        self.state().failed(user, video, name, why, now);
    }

    pub fn live(&self) -> Vec<Stream> {
        let now = (self.clock)();
        let (streams, counts) = {
            let mut inner = self.state();
            let streams = inner.streams(now);
            (streams, inner.live_counts())
        };
        self.report_live(counts);
        streams
    }

    /// Saves the plays that ended, then reads a page of them, one entry per person and
    /// video. Plays still open are left out: they show under Playing now.
    pub async fn page(&self, asked: &Asked) -> Result<Page, Error> {
        if !self.telemetry.watch_time {
            let totals = asked.before.is_none().then(Totals::default);
            return Ok(Page { plays: Vec::new(), next: None, totals });
        }
        record_play_log(PlayLogOperation::Flush, self.flush_away().await)?;
        self.read_page(asked)
    }

    fn read_page(&self, asked: &Asked) -> Result<Page, Error> {
        let query = asked.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
        let pattern = query.map(like_pattern);
        let limit = asked.limit.clamp(1, 100);
        let fail = |e| sql_error(&self.path, e);
        let conn = self.conn();

        let join = if pattern.is_some() { " JOIN users u ON u.id = p.user" } else { "" };
        let mut args = vec![Value::Integer(asked.from)];
        let mut sql = String::from(
            // With a single max(), SQLite takes the bare columns from the row that holds it.
            "SELECT p.id, p.user, p.kind, p.video, p.name, p.detail, p.screen, max(p.started_at) AS latest, \
             sum(p.watched), p.position, p.duration, sum(p.stalls), p.ended, p.why FROM play_log p",
        );
        sql.push_str(join);
        sql.push_str(" WHERE p.started_at >= ? AND p.ended != 'open'");
        append_search(&mut sql, &mut args, pattern.as_deref());
        sql.push_str(ONE_ENTRY);
        if let Some(cursor) = asked.before {
            sql.push_str(" HAVING latest < ? OR (latest = ? AND p.id < ?)");
            args.push(Value::Integer(cursor.started_at));
            args.push(Value::Integer(cursor.started_at));
            args.push(Value::Integer(cursor.id));
        }
        sql.push_str(" ORDER BY latest DESC, p.id DESC LIMIT ?");
        args.push(Value::Integer(limit as i64 + 1));
        let mut stmt = conn.prepare(&sql).map_err(fail)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), RawPlay::read).map_err(fail)?;
        let raw: Vec<RawPlay> = rows.map(|row| row.map_err(fail)).collect::<Result<_, Error>>()?;
        let mut plays: Vec<Play> = Vec::with_capacity(raw.len());
        for row in raw {
            plays.push(row.into_play()?);
        }
        let more = plays.len() > limit;
        if more {
            plays.pop();
        }
        let next =
            if more { plays.last().map(|play| Cursor { started_at: play.started_at, id: play.id }) } else { None };

        let totals = if asked.before.is_none() {
            let mut day_args =
                vec![Value::Integer(asked.offset), Value::Integer(asked.offset), Value::Integer(asked.from)];
            let mut day_sql = String::from(
                "SELECT ((latest + ?) / 86400) * 86400 - ? AS day_start, count(*), json_group_array(DISTINCT user) \
                 FROM (SELECT p.user AS user, max(p.started_at) AS latest FROM play_log p",
            );
            day_sql.push_str(join);
            day_sql.push_str(" WHERE p.started_at >= ? AND p.ended != 'open'");
            append_search(&mut day_sql, &mut day_args, pattern.as_deref());
            day_sql.push_str(ONE_ENTRY);
            day_sql.push_str(") GROUP BY day_start ORDER BY day_start DESC");
            let mut stmt = conn.prepare(&day_sql).map_err(fail)?;
            let rows = stmt
                .query_map(params_from_iter(day_args.iter()), |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32, r.get::<_, String>(2)?))
                })
                .map_err(fail)?;
            let rows: Vec<(i64, u32, String)> = rows.map(|row| row.map_err(fail)).collect::<Result<_, Error>>()?;
            let mut days = Vec::with_capacity(rows.len());
            let mut people = HashSet::new();
            for (start, plays, users) in rows {
                days.push(Day { start, plays });
                let users: Vec<String> = serde_json::from_str(&users)
                    .map_err(|e| Error::internal(format!("play_log day users are not JSON: {e}")))?;
                people.extend(users);
            }
            let count: u32 = days.iter().map(|day| day.plays).sum();
            Some(Totals { plays: count, people: people.len() as u32, days })
        } else {
            None
        };

        Ok(Page { plays, next, totals })
    }

    /// Deletes the entry a page listed under `id`: every ended play that shares it, however old.
    /// An entry already gone is no error.
    pub async fn delete(&self, id: i64) -> Result<(), Error> {
        record_play_log(PlayLogOperation::Flush, self.flush_away().await)?;
        record_play_log(PlayLogOperation::Delete, self.delete_entry(id))
    }

    fn delete_entry(&self, id: i64) -> Result<(), Error> {
        let fail = |e| sql_error(&self.path, e);
        let conn = self.conn();
        let gone: HashSet<i64> = {
            let mut stmt = conn.prepare(DELETE_ENTRY).map_err(fail)?;
            let rows = stmt.query_map([id], |r| r.get(0)).map_err(fail)?;
            rows.collect::<rusqlite::Result<_>>().map_err(fail)?
        };
        // Watching on must start a new play, since an update of a deleted row saves nothing.
        self.state().records.retain(|_, record| {
            if !record.id.is_some_and(|id| gone.contains(&id)) {
                return true;
            }
            record.id = None;
            record.dirty = true;
            record.ended == End::Open
        });
        Ok(())
    }

    pub fn recover(&self) -> Result<(), Error> {
        record_play_log(PlayLogOperation::Recover, self.recover_open())
    }

    fn recover_open(&self) -> Result<(), Error> {
        let fail = |e| sql_error(&self.path, e);
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(fail)?;
        let rows: Vec<(i64, f64, f64, Option<f64>)> = {
            let mut stmt = tx
                .prepare("SELECT id, watched, position, duration FROM play_log WHERE ended = 'open'")
                .map_err(fail)?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(fail)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(fail)?
        };
        let mut ends = Vec::new();
        {
            let mut update = tx.prepare("UPDATE play_log SET ended = ?1 WHERE id = ?2").map_err(fail)?;
            let mut delete = tx.prepare("DELETE FROM play_log WHERE id = ?1").map_err(fail)?;
            for (id, watched, position, duration) in rows {
                if watched < DROPPED_BELOW {
                    delete.execute([id]).map_err(fail)?;
                    ends.push(PlayLogEnd::Dropped);
                    continue;
                }
                let end = ended_at(position, duration);
                let (ended, _) = end_columns(end);
                update.execute(params![ended, id]).map_err(fail)?;
                if let Some(end) = row_end(end) {
                    ends.push(end);
                }
            }
        }
        tx.commit().map_err(fail)?;
        for end in ends {
            metrics::play_log_row(end);
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<(), Error> {
        record_play_log(PlayLogOperation::Flush, self.flush_sync())
    }

    fn begin_flush(&self) -> (Option<NameLookup>, Vec<VideoRef>, Vec<TorrentId>) {
        let now = (self.clock)();
        let lookup = self.name_lookup();
        let (videos, links, counts) = {
            let mut inner = self.state();
            inner.expire(now);
            inner.prune(now);
            let (videos, links) = if lookup.is_some() { inner.unresolved() } else { (Vec::new(), Vec::new()) };
            (videos, links, inner.live_counts())
        };
        self.report_live(counts);
        (lookup, videos, links)
    }

    fn flush_sync(&self) -> Result<(), Error> {
        let (lookup, videos, links) = self.begin_flush();
        let looked_up = lookup.is_some();
        let found = match lookup {
            Some(lookup) if !videos.is_empty() || !links.is_empty() => wait(lookup(videos, links)),
            _ => LookedUp::default(),
        };
        self.finish_flush(looked_up, found)
    }

    async fn flush_away(&self) -> Result<(), Error> {
        let (lookup, videos, links) = self.begin_flush();
        let looked_up = lookup.is_some();
        let found = match lookup {
            Some(lookup) if !videos.is_empty() || !links.is_empty() => lookup(videos, links).await,
            _ => LookedUp::default(),
        };
        self.finish_flush(looked_up, found)
    }

    /// Writes the changed plays. The connection is held from the snapshot until the new ids are
    /// back, so flushes run one at a time, while beats only wait for the snapshot.
    fn finish_flush(&self, looked_up: bool, names: LookedUp) -> Result<(), Error> {
        let mut conn = self.conn();
        let saved = self.state().take_dirty(looked_up, &names)?;
        if saved.is_empty() {
            return Ok(());
        }
        let written = write_rows(&mut conn, &self.path, &saved);
        let mut inner = self.state();
        let ids = match written {
            Ok(ids) => ids,
            Err(error) => {
                for row in &saved {
                    if let Some(record) = inner.records.get_mut(&row.key) {
                        record.dirty = true;
                    }
                }
                return Err(error);
            }
        };
        let live: HashSet<u64> = inner.live.values().filter_map(|live| live.record).collect();
        for (row, id) in saved.iter().zip(ids) {
            let Some(record) = inner.records.get_mut(&row.key) else { continue };
            if row.dropped {
                record.id = None;
                if !record.dirty && !live.contains(&row.key) {
                    inner.records.remove(&row.key);
                }
            } else if let Some(id) = id {
                record.id = Some(id);
            }
        }
        drop(inner);
        drop(conn);
        for row in &saved {
            let end = if row.dropped { Some(PlayLogEnd::Dropped) } else { row_end(row.ended) };
            if let Some(end) = end {
                metrics::play_log_row(end);
            }
        }
        Ok(())
    }

    pub fn clean(&self) -> Result<(), Error> {
        record_play_log(PlayLogOperation::Clean, self.clean_old())
    }

    fn clean_old(&self) -> Result<(), Error> {
        let Some(keep) = self.telemetry.keep else { return Ok(()) };
        let before = ((self.clock)() - keep.as_secs_f64()) as i64;
        self.conn()
            .execute("DELETE FROM play_log WHERE started_at < ?1", [before])
            .map(drop)
            .map_err(|e| sql_error(&self.path, e))
    }

    /// Flushes every minute, and deletes the plays past `keep` once a day.
    pub async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        let mut cleaned = f64::NEG_INFINITY;
        loop {
            tick.tick().await;
            if let Err(error) = record_play_log(PlayLogOperation::Flush, self.flush_away().await) {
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

struct RawPlay {
    id: i64,
    user: UserId,
    kind: String,
    video: String,
    name: Option<String>,
    detail: Option<String>,
    screen: Option<String>,
    started_at: i64,
    watched: f64,
    position: f64,
    duration: Option<f64>,
    stalls: u32,
    ended: String,
    why: Option<String>,
}

impl RawPlay {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            user: row.get(1)?,
            kind: row.get(2)?,
            video: row.get(3)?,
            name: row.get(4)?,
            detail: row.get(5)?,
            screen: row.get(6)?,
            started_at: row.get(7)?,
            watched: row.get(8)?,
            position: row.get(9)?,
            duration: row.get(10)?,
            stalls: row.get::<_, i64>(11)? as u32,
            ended: row.get(12)?,
            why: row.get(13)?,
        })
    }

    fn into_play(self) -> Result<Play, Error> {
        let what = match self.kind.as_str() {
            "title" => What::Title(self.video.parse().map_err(|e| bad_row(self.id, e))?),
            "link" => What::Link(self.video.parse().map_err(|e| bad_row(self.id, e))?),
            other => return Err(Error::internal(format!("play_log row {} has kind {other:?}", self.id))),
        };
        let ended = match self.ended.as_str() {
            "open" => End::Open,
            "stopped" => End::Stopped,
            "finished" => End::Finished,
            "failed" => {
                let why =
                    self.why.as_deref().and_then(FailedWhy::parse).ok_or_else(|| {
                        Error::internal(format!("play_log row {} has no valid failure reason", self.id))
                    })?;
                End::Failed(why)
            }
            other => return Err(Error::internal(format!("play_log row {} ended with {other:?}", self.id))),
        };
        Ok(Play {
            id: self.id,
            user: self.user,
            what,
            name: self.name,
            detail: self.detail,
            screen: self.screen,
            started_at: self.started_at,
            watched: self.watched,
            position: self.position,
            duration: self.duration,
            stalls: self.stalls,
            ended,
        })
    }
}

fn bad_row(id: i64, error: Error) -> Error {
    Error::internal(format!("play_log row {id} is malformed: {error}"))
}

fn what_columns(what: &What) -> Result<(&'static str, String), Error> {
    match what {
        What::Title(video) => Ok(("title", video.to_string())),
        What::Link(id) => Ok(("link", id.to_hex())),
        What::Incognito => Err(Error::internal("an incognito stream cannot enter the play log")),
    }
}

fn end_columns(end: End) -> (&'static str, Option<&'static str>) {
    match end {
        End::Open => ("open", None),
        End::Stopped => ("stopped", None),
        End::Finished => ("finished", None),
        End::Failed(why) => ("failed", Some(why.as_str())),
    }
}

fn row_end(end: End) -> Option<PlayLogEnd> {
    match end {
        End::Open => None,
        End::Stopped => Some(PlayLogEnd::Stopped),
        End::Finished => Some(PlayLogEnd::Finished),
        End::Failed(_) => Some(PlayLogEnd::Failed),
    }
}

fn append_search(sql: &mut String, args: &mut Vec<Value>, pattern: Option<&str>) {
    if let Some(pattern) = pattern {
        sql.push_str(" AND (p.name LIKE ? ESCAPE '\\' OR p.detail LIKE ? ESCAPE '\\' OR u.name LIKE ? ESCAPE '\\')");
        args.push(Value::Text(pattern.to_string()));
        args.push(Value::Text(pattern.to_string()));
        args.push(Value::Text(pattern.to_string()));
    }
}

fn like_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// Splits the name `titles.names` gives a video into its name and detail: the year of a film, or
/// the season and episode of a series.
fn split_title_name(video: &VideoRef, text: &str) -> (String, Option<String>) {
    if let Some(episode) = video.episode {
        let suffix = format!(" {episode}");
        let name = text.strip_suffix(&suffix).unwrap_or(text).to_string();
        return (name, Some(format!("S{}E{}", episode.season, episode.episode)));
    }
    if let Some(rest) = text.strip_suffix(')')
        && let Some((name, year)) = rest.rsplit_once(" (")
        && !year.is_empty()
        && year.chars().all(|c| c.is_ascii_digit())
    {
        return (name.to_string(), Some(year.to_string()));
    }
    (text.to_string(), None)
}

fn record_play_log(operation: PlayLogOperation, result: Result<(), Error>) -> Result<(), Error> {
    let outcome = if result.is_ok() { PlayLogOutcome::Ok } else { PlayLogOutcome::Failed };
    metrics::play_log(operation, outcome);
    result
}

struct NoopWaker;

impl Wake for NoopWaker {
    fn wake(self: Arc<Self>) {}
}

fn waker() -> Waker {
    Waker::from(Arc::new(NoopWaker))
}

fn poll_once<F: Future>(future: F) -> Option<F::Output> {
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Runs the name lookup to completion outside any lock. The periodic flush awaits it directly;
/// the synchronous callers (shutdown and reads) bridge to it here.
fn wait(future: NamesFuture) -> LookedUp {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| handle.block_on(future))
        }
        Ok(_) => poll_once(future).unwrap_or_default(),
        Err(_) => block_on(future),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const HOUR: f64 = 1_764_000_000.0;

    struct Fake {
        log: Arc<PlayLog>,
        now: Arc<Mutex<f64>>,
        dir: tempfile::TempDir,
    }

    impl Fake {
        fn new(telemetry: Telemetry) -> Fake {
            Self::with_telemetry_and_names(telemetry, None)
        }

        fn named(telemetry: Telemetry, names: &[(&str, &str)]) -> Fake {
            Self::with_telemetry_and_names(telemetry, Some(namer(names)))
        }

        fn with_telemetry_and_names(
            telemetry: Telemetry,
            names: Option<Box<dyn Fn(Vec<VideoRef>) -> HashMap<VideoRef, String> + Send + Sync>>,
        ) -> Fake {
            let dir = tempfile::tempdir().unwrap();
            let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
            db.open()
                .unwrap()
                .execute(
                    "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES \
                     ('ada', 'Ada', '', 'admin', 1, 1), ('bo', 'Bear_100%', '', 'viewer', 2, 2)",
                    [],
                )
                .unwrap();
            let now = Arc::new(Mutex::new(HOUR));
            let clock = now.clone();
            let log = PlayLog::with_clock(&db, telemetry, move || *clock.lock().unwrap()).unwrap();
            if let Some(names) = names {
                log.names_by(names);
            }
            Fake { log: Arc::new(log), now, dir }
        }

        fn advance(&self, seconds: f64) {
            *self.now.lock().unwrap() += seconds;
        }

        fn at(&self) -> f64 {
            *self.now.lock().unwrap()
        }

        fn hear(&self, user: &str, screen: &str, what: What, state: State, position: f64) {
            self.hear_with(user, screen, what, state, position, Some(1000.0));
        }

        fn hear_with(&self, user: &str, screen: &str, what: What, state: State, position: f64, duration: Option<f64>) {
            self.log.hear(
                &UserId::from(user),
                &Screen::Tab(screen.into()),
                Some("Firefox on Linux"),
                Heard { what, state, position, duration },
            );
        }

        /// A beat `after` seconds after the one before.
        fn beat(&self, after: f64, screen: &str, what: What, state: State, position: f64) {
            self.advance(after);
            self.hear("ada", screen, what, state, position);
        }

        fn flush(&self) -> Result<(), Error> {
            self.log.flush()
        }

        fn page(&self, asked: &Asked) -> Page {
            read(&self.log, asked)
        }

        /// Every ended play as stored, before a page joins them into entries.
        fn rows(&self) -> Vec<Play> {
            self.flush().unwrap();
            let conn = self.log.conn();
            let mut stmt = conn
                .prepare(
                    "SELECT id, user, kind, video, name, detail, screen, started_at, watched, position, duration, \
                     stalls, ended, why FROM play_log WHERE ended != 'open' ORDER BY started_at DESC, id DESC",
                )
                .unwrap();
            let rows = stmt.query_map([], RawPlay::read).unwrap();
            rows.map(|row| row.unwrap().into_play().unwrap()).collect()
        }
    }

    fn read(log: &PlayLog, asked: &Asked) -> Page {
        block_on(log.page(asked)).unwrap()
    }

    fn namer(known: &[(&str, &str)]) -> Box<dyn Fn(Vec<VideoRef>) -> HashMap<VideoRef, String> + Send + Sync> {
        let known: Vec<(VideoRef, String)> =
            known.iter().map(|(video, name)| (video.parse().unwrap(), (*name).to_string())).collect();
        Box::new(move |videos| {
            videos
                .into_iter()
                .map(|video| {
                    let text = known
                        .iter()
                        .find(|(id, _)| *id == video)
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| video.to_string());
                    (video, text)
                })
                .collect()
        })
    }

    fn film(id: &str) -> What {
        What::Title(id.parse().unwrap())
    }

    fn episode(id: &str) -> What {
        What::Title(id.parse().unwrap())
    }

    fn link() -> What {
        What::Link(TorrentId::from_bytes([7; 20]))
    }

    fn asked() -> Asked {
        Asked { from: 0, offset: 0, q: None, limit: 100, before: None }
    }

    fn one(fake: &Fake) -> Play {
        let plays = fake.rows();
        assert_eq!(plays.len(), 1, "expected one play, got {plays:#?}");
        plays.into_iter().next().unwrap()
    }

    #[test]
    fn a_stream_is_gone_after_90_seconds_of_silence_or_at_once_on_closed() {
        let fake = Fake::new(Telemetry::default());
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 0.0);
        fake.beat(5.0, "a", film("tt0063350"), State::Playing, 5.0);
        assert_eq!(fake.log.live().len(), 1);
        fake.advance(89.0);
        assert_eq!(fake.log.live().len(), 1, "89 s of silence keeps the stream");
        fake.advance(1.0);
        assert!(fake.log.live().is_empty(), "90 s of silence removes it");
        let play = one(&fake);
        assert_eq!(play.ended, End::Stopped);

        let fake = Fake::new(Telemetry::default());
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 0.0);
        fake.beat(5.0, "a", film("tt0063350"), State::Playing, 5.0);
        fake.beat(0.0, "a", film("tt0063350"), State::Closed, 5.0);
        assert!(fake.log.live().is_empty(), "Closed removes it at once");
        assert_eq!(one(&fake).ended, End::Stopped);
    }

    #[test]
    fn deleting_an_entry_takes_all_its_plays_and_watching_on_logs_a_new_one() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        let watch = |user: &str, what: &What| {
            fake.hear(user, "a", what.clone(), State::Playing, 0.0);
            fake.advance(10.0);
            fake.hear(user, "a", what.clone(), State::Playing, 10.0);
            fake.hear(user, "a", what.clone(), State::Closed, 10.0);
        };
        watch("ada", &video);
        fake.advance(31.0 * 60.0);
        watch("ada", &video);
        watch("ada", &film("tt0100258"));
        watch("bo", &video);
        fake.log.never_started(&UserId::from("ada"), &"tt0063350".parse().unwrap(), None, FailedWhy::NoPeers);
        assert_eq!(fake.rows().len(), 5);

        let entry = |play: &Play| play.user == UserId::from("ada") && play.what == video && play.ended == End::Stopped;
        let id = fake.page(&asked()).plays.iter().find(|play| entry(play)).unwrap().id;
        block_on(fake.log.delete(id)).unwrap();
        let left = fake.rows();
        assert_eq!(left.len(), 3, "the other title, the other person and the failure stay");
        assert!(!left.iter().any(entry));
        block_on(fake.log.delete(id)).unwrap();
        assert_eq!(fake.rows().len(), 3, "deleting it again changes nothing");

        watch("ada", &video);
        let again = fake.rows().into_iter().find(entry).expect("watching on is logged");
        assert_eq!(again.watched, 10.0, "without the time that was deleted");
    }

    #[test]
    fn the_same_person_screen_and_video_within_30_minutes_continues_the_same_play() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        fake.hear("ada", "a", video.clone(), State::Playing, 0.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 5.0);
        fake.beat(0.0, "a", video.clone(), State::Closed, 5.0);
        let first = one(&fake);
        assert_eq!(first.watched, 5.0);

        fake.beat(29.0 * 60.0, "a", video.clone(), State::Playing, 5.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 10.0);
        fake.beat(0.0, "a", video.clone(), State::Closed, 10.0);
        let continued = one(&fake);
        assert_eq!((continued.id, continued.started_at), (first.id, first.started_at));
        assert_eq!(continued.watched, 10.0);

        let other = film("tt0100258");
        fake.beat(1.0, "a", other.clone(), State::Playing, 0.0);
        fake.beat(5.0, "a", other.clone(), State::Playing, 5.0);
        fake.beat(0.0, "a", other.clone(), State::Closed, 5.0);
        assert_eq!(fake.rows().len(), 2, "another video starts a new play");

        fake.beat(31.0 * 60.0, "a", video.clone(), State::Playing, 10.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 15.0);
        fake.beat(0.0, "a", video.clone(), State::Closed, 15.0);
        assert_eq!(fake.rows().len(), 3, "after 30 minutes the same video starts a new play");

        let first = fake.rows().into_iter().filter(|p| p.what == video).count();
        assert_eq!(first, 2);

        fake.beat(1.0, "b", video.clone(), State::Playing, 0.0);
        fake.beat(5.0, "b", video.clone(), State::Playing, 5.0);
        fake.beat(0.0, "b", video.clone(), State::Closed, 5.0);
        assert_eq!(fake.rows().len(), 4, "another screen starts a new play");
    }

    #[test]
    fn stalls_count_changes_from_playing_to_buffering_only() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        fake.hear("ada", "a", video.clone(), State::Buffering, 0.0);
        fake.beat(5.0, "a", video.clone(), State::Buffering, 0.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 0.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 5.0);
        fake.beat(5.0, "a", video.clone(), State::Buffering, 5.0);
        fake.beat(5.0, "a", video.clone(), State::Buffering, 5.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 5.0);
        fake.beat(5.0, "a", video.clone(), State::Playing, 10.0);
        fake.beat(5.0, "a", video.clone(), State::Buffering, 10.0);
        fake.beat(0.0, "a", video.clone(), State::Closed, 10.0);
        let play = one(&fake);
        assert_eq!(play.stalls, 2, "buffering before the first Playing is not a stall");
        assert_eq!(play.watched, 10.0);
    }

    #[test]
    fn watched_grows_by_the_shared_rule() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        let beat = |after: f64, position: f64, state: State| {
            fake.beat(after, "a", video.clone(), state, position);
        };
        beat(0.0, 100.0, State::Playing);
        beat(5.0, 105.0, State::Playing);
        beat(5.0, 110.0, State::Playing);
        beat(12.0, 122.0, State::Playing);
        beat(2.0, 122.0, State::Paused);
        beat(40.0, 122.0, State::Playing);
        beat(5.0, 127.0, State::Playing);
        beat(5.0, 700.0, State::Playing);
        beat(5.0, 600.0, State::Playing);
        beat(5.0, 605.0, State::Playing);
        beat(0.0, 605.0, State::Closed);
        let play = one(&fake);
        assert_eq!(play.watched, 30.0);
    }

    #[test]
    fn a_play_enters_the_log_at_its_first_playing_beat_and_short_ones_are_dropped() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        fake.hear("ada", "buffer", video.clone(), State::Buffering, 0.0);
        fake.beat(5.0, "buffer", video.clone(), State::Buffering, 0.0);
        fake.flush().unwrap();
        assert!(fake.rows().is_empty(), "buffering alone logs nothing");

        fake.advance(0.0);
        fake.hear("ada", "short", video.clone(), State::Playing, 0.0);
        fake.beat(3.0, "short", video.clone(), State::Playing, 3.0);
        fake.beat(0.0, "short", video.clone(), State::Closed, 3.0);

        fake.hear("ada", "long", video.clone(), State::Playing, 0.0);
        fake.beat(5.0, "long", video.clone(), State::Playing, 5.0);
        fake.beat(0.0, "long", video.clone(), State::Closed, 5.0);

        fake.log.never_started(
            &UserId::from("ada"),
            &"tt0100258".parse().unwrap(),
            Some("Firefox on Linux"),
            FailedWhy::NoPeers,
        );
        let plays = fake.rows();
        assert_eq!(plays.len(), 2, "short play dropped, failed play kept: {plays:#?}");
        assert!(plays.iter().any(|play| play.watched == 5.0 && play.ended == End::Stopped));
        assert!(
            plays.iter().any(|play| play.ended == End::Failed(FailedWhy::NoPeers) && play.name.is_none()),
            "the failed play is kept"
        );
    }

    #[test]
    fn repeated_failures_within_10_minutes_keep_one_row() {
        let fake = Fake::new(Telemetry::default());
        let video: VideoRef = "tt0063350".parse().unwrap();
        let other: VideoRef = "tt0100258".parse().unwrap();
        let fail = |video: &VideoRef, why: FailedWhy| {
            fake.log.never_started(&UserId::from("ada"), video, Some("Firefox on Linux"), why);
        };
        fail(&video, FailedWhy::NoSource);
        fake.advance(9.0 * 60.0);
        fail(&video, FailedWhy::NoPeers);
        let plays = fake.rows();
        assert_eq!(plays.len(), 1);
        assert_eq!(plays[0].ended, End::Failed(FailedWhy::NoPeers));
        assert_eq!(plays[0].screen.as_deref(), Some("Firefox on Linux"));

        fake.advance(11.0 * 60.0);
        fail(&video, FailedWhy::Other);
        fail(&other, FailedWhy::DiskFull);
        let plays = fake.rows();
        assert_eq!(plays.len(), 3);
        assert_eq!(plays.iter().filter(|play| play.what == What::Title(video.clone())).count(), 2);
        assert_eq!(plays.iter().filter(|play| play.what == What::Title(other.clone())).count(), 1);
    }

    #[test]
    fn a_play_left_open_by_a_crash_is_closed_at_the_next_start_with_its_saved_position() {
        let fake = Fake::new(Telemetry::default());
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 500.0);
        fake.beat(5.0, "a", film("tt0063350"), State::Playing, 505.0);
        fake.hear("ada", "b", film("tt0100258"), State::Playing, 999.0);
        fake.log.flush().unwrap();
        assert!(fake.rows().is_empty(), "plays still open are not listed");
        let dir = fake.dir;
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        let reopened = PlayLog::open(&db, Telemetry::default()).unwrap();
        let plays = read(&reopened, &asked()).plays;
        assert_eq!(plays.len(), 1, "the open play under 5 s is dropped: {plays:#?}");
        assert_eq!(plays[0].ended, End::Stopped);
        assert_eq!((plays[0].watched, plays[0].position), (5.0, 505.0));
    }

    #[test]
    fn recovery_finishes_a_play_left_in_its_credits_and_is_idempotent() {
        let fake = Fake::new(Telemetry::default());
        fake.hear_with("ada", "a", film("tt0063350"), State::Playing, 990.0, Some(1000.0));
        fake.advance(5.0);
        fake.hear_with("ada", "a", film("tt0063350"), State::Playing, 995.0, Some(1000.0));
        fake.log.flush().unwrap();
        let dir = fake.dir;
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        let reopened = PlayLog::open(&db, Telemetry::default()).unwrap();
        reopened.recover().unwrap();
        let plays = read(&reopened, &asked()).plays;
        assert_eq!(plays.len(), 1);
        assert_eq!(plays[0].ended, End::Finished);
        assert_eq!(plays[0].position, 995.0);
    }

    #[test]
    fn an_incognito_beat_touches_only_the_live_map() {
        let fake = Fake::new(Telemetry::default());
        fake.hear("ada", "a", What::Incognito, State::Playing, 100.0);
        let streams = fake.log.live();
        assert_eq!(streams.len(), 1);
        let stream = &streams[0];
        assert!(stream.user.is_none() && stream.what.is_none() && stream.screen.is_none());
        assert!(!stream.id.contains("ada") && !stream.id.contains("a"), "id names nothing");
        assert!(fake.rows().is_empty(), "incognito never enters the play log");

        let fake = Fake::new(Telemetry { incognito: Incognito::None, ..Telemetry::default() });
        fake.hear("ada", "a", What::Incognito, State::Playing, 100.0);
        assert!(fake.log.live().is_empty(), "incognito none shows nothing");

        let fake = Fake::new(Telemetry { watch_time: false, ..Telemetry::default() });
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 100.0);
        assert_eq!(fake.log.live().len(), 1, "live streams still show with watch time off");
        assert!(fake.rows().is_empty(), "no plays are logged with watch time off");
    }

    #[test]
    fn live_lists_troubled_first_then_latest_started_and_tracks_state_changes() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        fake.hear("ada", "a", video.clone(), State::Playing, 0.0);
        fake.advance(10.0);
        fake.hear("bo", "b", video.clone(), State::Playing, 0.0);
        fake.advance(10.0);
        fake.hear("bo", "b2", video.clone(), State::Paused, 0.0);
        fake.advance(10.0);
        fake.hear("ada", "c", film("tt0100258"), State::Buffering, 0.0);

        let streams = fake.log.live();
        let order: Vec<_> = streams.iter().map(|s| (s.state, s.user.clone().unwrap())).collect();
        assert_eq!(
            order,
            vec![
                (State::Buffering, UserId::from("ada")),
                (State::Playing, UserId::from("bo")),
                (State::Playing, UserId::from("ada")),
                (State::Paused, UserId::from("bo")),
            ]
        );
        assert_eq!(streams[1].screen.as_deref(), Some("Firefox on Linux"));
        assert_eq!(streams[1].what, Some(video.clone()));
        assert_eq!(streams[0].duration, Some(1000.0));

        let id = streams[1].id.clone();
        let since = streams[1].since;
        fake.advance(5.0);
        fake.hear("bo", "b", video.clone(), State::Playing, 5.0);
        let streams = fake.log.live();
        let same = streams.iter().find(|s| s.id == id).unwrap();
        assert_eq!(same.since, since, "a repeated state keeps since");
        assert_eq!(same.position, 5.0);
        fake.hear("bo", "b", video, State::Buffering, 5.0);
        let streams = fake.log.live();
        let changed = streams.iter().find(|s| s.id == id).unwrap();
        assert_eq!(changed.state, State::Buffering);
        assert_eq!(changed.since, fake.at() as i64, "a new state updates since");
    }

    #[test]
    fn names_and_details_come_from_the_lookup_at_flush_outside_any_lock() {
        let calls = Arc::new(AtomicUsize::new(0));
        let dir = tempfile::tempdir().unwrap();
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        db.open()
            .unwrap()
            .execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('ada', 'Ada', '', 'admin', 1, 1)",
                [],
            )
            .unwrap();
        let now = Arc::new(Mutex::new(HOUR));
        let clock = now.clone();
        let log = Arc::new(PlayLog::with_clock(&db, Telemetry::default(), move || *clock.lock().unwrap()).unwrap());
        let weak = Arc::downgrade(&log);
        let calls_in = calls.clone();
        log.names_by(move |videos| {
            calls_in.fetch_add(1, Ordering::SeqCst);
            if let Some(log) = weak.upgrade() {
                let _ = log.live();
            }
            namer(&[("tt0063350", "Night of the Living Dead (1968)"), ("tt9999901:1:2", "Harbor Lights S01E02")])(
                videos,
            )
        });
        let ada = UserId::from("ada");
        let screen = Screen::Tab("a".into());
        log.hear(
            &ada,
            &screen,
            Some("Firefox on Linux"),
            Heard { what: film("tt0063350"), state: State::Playing, position: 0.0, duration: Some(1000.0) },
        );
        *now.lock().unwrap() += 5.0;
        log.hear(
            &ada,
            &Screen::Tab("b".into()),
            Some("Firefox on Linux"),
            Heard { what: episode("tt9999901:1:2"), state: State::Playing, position: 0.0, duration: Some(1000.0) },
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0, "beats do not look names up");
        log.flush().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "the flush looks names up once");
        log.flush().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "a second flush reuses the stored names");

        *now.lock().unwrap() += 5.0;
        for (tab, what) in [("a", film("tt0063350")), ("b", episode("tt9999901:1:2"))] {
            for state in [State::Playing, State::Closed] {
                let heard = Heard { what: what.clone(), state, position: 5.0, duration: Some(1000.0) };
                log.hear(&ada, &Screen::Tab(tab.into()), Some("Firefox on Linux"), heard);
            }
        }
        let plays = read(&log, &asked()).plays;
        let film_play = plays.iter().find(|play| play.what == film("tt0063350")).unwrap();
        assert_eq!(film_play.name.as_deref(), Some("Night of the Living Dead"));
        assert_eq!(film_play.detail.as_deref(), Some("1968"));
        let episode_play = plays.iter().find(|play| play.what == episode("tt9999901:1:2")).unwrap();
        assert_eq!(episode_play.name.as_deref(), Some("Harbor Lights"));
        assert_eq!(episode_play.detail.as_deref(), Some("S1E2"));
    }

    #[test]
    fn page_search_matches_title_detail_or_person_whatever_the_case_and_escaping_wildcards() {
        let fake = Fake::named(
            Telemetry::default(),
            &[("tt0063350", "Night of the Living Dead (1968)"), ("tt9999901:1:2", "Harbor Lights S01E02")],
        );
        fake.beat(0.0, "a", film("tt0063350"), State::Playing, 0.0);
        fake.beat(5.0, "a", film("tt0063350"), State::Playing, 5.0);
        fake.beat(0.0, "a", film("tt0063350"), State::Closed, 5.0);
        fake.log.never_started(
            &UserId::from("bo"),
            &"tt9999901:1:2".parse().unwrap(),
            Some("Safari on iPad"),
            FailedWhy::NoPeers,
        );

        let search =
            |q: &str| read(&fake.log, &Asked { from: 0, offset: 0, q: Some(q.into()), limit: 100, before: None });
        assert_eq!(search("LIVING").plays.len(), 1);
        assert_eq!(search("harbor").plays.len(), 1);
        assert_eq!(search("1968").plays.len(), 1);
        assert_eq!(search("ADA").plays.len(), 1);
        assert_eq!(search("bear_100%").plays.len(), 1, "person matches, wildcards are plain");
        assert_eq!(search("100%").plays.len(), 1, "percent is a plain character");
        assert_eq!(search("_").plays.len(), 1, "underscore is a plain character");
        let none = search("no such play");
        assert!(none.plays.is_empty());
        assert_eq!(none.totals.unwrap().plays, 0);
    }

    #[test]
    fn page_is_newest_first_paged_by_cursor_with_totals_and_local_days() {
        let fake = Fake::named(
            Telemetry::default(),
            &[("tt0063350", "Night of the Living Dead (1968)"), ("tt9999901:1:2", "Harbor Lights S01E02")],
        );
        let offset = -300;
        let local_day = |t: i64| (t + offset).div_euclid(86_400) * 86_400 - offset;
        let now = HOUR as i64;
        let older = local_day(now) - 3_600;
        let boundary = local_day(now);

        // Play 1, oldest, on the previous local day.
        *fake.now.lock().unwrap() = older as f64;
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 0.0);
        fake.advance(5.0);
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 5.0);
        fake.advance(0.0);
        fake.hear("ada", "a", film("tt0063350"), State::Closed, 5.0);

        // Play 2, Bo, at local midnight.
        *fake.now.lock().unwrap() = boundary as f64;
        fake.hear("bo", "b", episode("tt9999901:1:2"), State::Playing, 0.0);
        fake.advance(5.0);
        fake.hear("bo", "b", episode("tt9999901:1:2"), State::Playing, 5.0);
        fake.advance(0.0);
        fake.hear("bo", "b", episode("tt9999901:1:2"), State::Closed, 5.0);

        // Play 3, Ada, later the same day.
        *fake.now.lock().unwrap() = (boundary + 3_600) as f64;
        fake.hear("ada", "c", link(), State::Playing, 0.0);
        fake.advance(5.0);
        fake.hear("ada", "c", link(), State::Playing, 5.0);
        fake.advance(0.0);
        fake.hear("ada", "c", link(), State::Closed, 5.0);

        let first = fake.page(&Asked { from: 0, offset, q: None, limit: 2, before: None });
        assert_eq!(first.plays.len(), 2);
        assert!(first.plays[0].started_at > first.plays[1].started_at);
        let cursor = first.next.unwrap();
        let totals = first.totals.unwrap();
        assert_eq!((totals.plays, totals.people), (3, 2));
        assert_eq!(
            totals.days,
            vec![Day { start: boundary, plays: 2 }, Day { start: local_day(now) - 86_400, plays: 1 }]
        );

        let second = fake.page(&Asked { from: 0, offset, q: None, limit: 2, before: Some(cursor) });
        assert_eq!(second.plays.len(), 1);
        assert!(second.next.is_none());
        assert!(second.totals.is_none());
        assert!(second.plays[0].started_at < first.plays[1].started_at);
        assert_eq!(second.plays[0].started_at, older);

        let filtered = fake.page(&Asked { from: boundary + 1, offset, q: None, limit: 100, before: None });
        assert_eq!(filtered.plays.len(), 1);
        assert_eq!(filtered.plays[0].what, link());
        assert_eq!(filtered.plays[0].name, None, "a link play stays unnamed until its download has a name");
    }

    #[test]
    fn a_page_joins_one_persons_plays_of_a_video_but_not_another_persons_or_a_failure() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        let watch = |user: &str, from: f64| {
            fake.advance(86_400.0);
            let started = fake.at() as i64;
            fake.hear(user, "a", video.clone(), State::Playing, from);
            fake.advance(10.0);
            fake.hear(user, "a", video.clone(), State::Playing, from + 10.0);
            fake.hear(user, "a", video.clone(), State::Closed, from + 10.0);
            started
        };
        fake.log.never_started(&UserId::from("ada"), &"tt0063350".parse().unwrap(), None, FailedWhy::NoPeers);
        watch("ada", 0.0);
        let bo = watch("bo", 0.0);
        let ada = watch("ada", 10.0);

        let page = |before| fake.page(&Asked { from: 0, offset: 0, q: None, limit: 1, before });
        let first = page(None);
        let totals = first.totals.unwrap();
        assert_eq!((totals.plays, totals.people), (3, 2));
        assert_eq!(totals.days.iter().map(|day| day.plays).collect::<Vec<_>>(), [1, 1, 1]);
        let play = &first.plays[0];
        assert_eq!((play.user.clone(), play.started_at), (UserId::from("ada"), ada));
        assert_eq!((play.watched, play.position), (20.0, 20.0));

        let second = page(first.next);
        assert_eq!((second.plays[0].user.clone(), second.plays[0].started_at), (UserId::from("bo"), bo));
        assert_eq!(second.plays[0].watched, 10.0);

        let third = page(second.next);
        assert_eq!(third.plays[0].ended, End::Failed(FailedWhy::NoPeers));
        assert!(third.next.is_none(), "the earlier play is not listed again");
    }

    #[test]
    fn link_plays_take_their_downloads_name_at_the_flush_and_search_by_it() {
        let name = Arc::new(Mutex::new(None::<String>));
        let fake = Fake::new(Telemetry::default());
        let current = name.clone();
        fake.log.lookup_by(move |_, links| {
            let named = current.lock().unwrap().clone();
            LookedUp {
                titles: HashMap::new(),
                links: links.into_iter().filter_map(|id| named.clone().map(|name| (id, name))).collect(),
            }
        });
        fake.hear("ada", "a", link(), State::Playing, 0.0);
        fake.beat(5.0, "a", link(), State::Playing, 5.0);
        fake.beat(0.0, "a", link(), State::Closed, 5.0);
        let play = one(&fake);
        assert_eq!(play.what, link());
        assert_eq!(play.name, None, "no download name yet");

        let search =
            |q: &str| read(&fake.log, &Asked { from: 0, offset: 0, q: Some(q.into()), limit: 100, before: None });
        *name.lock().unwrap() = Some("Film.mp4".into());
        let found = search("Film.mp4");
        assert_eq!(found.plays.len(), 1);
        assert_eq!(found.plays[0].name.as_deref(), Some("Film.mp4"));

        *name.lock().unwrap() = None;
        let kept = search("Film.mp4");
        assert_eq!(kept.plays[0].name.as_deref(), Some("Film.mp4"), "a named play is not asked about again");
    }

    #[test]
    fn a_play_still_open_is_not_listed_until_it_closes() {
        let fake = Fake::new(Telemetry::default());
        let video = film("tt0063350");
        fake.hear("ada", "a", video.clone(), State::Playing, 0.0);
        fake.beat(10.0, "a", video.clone(), State::Playing, 10.0);
        let open = fake.page(&asked());
        assert!(open.plays.is_empty(), "a live play shows under Playing now only");
        assert_eq!(open.totals.unwrap().plays, 0);

        fake.beat(5.0, "a", video, State::Closed, 15.0);
        let closed = fake.page(&asked());
        assert_eq!(closed.plays.len(), 1);
        assert_eq!(closed.plays[0].ended, End::Stopped);
        assert_eq!(closed.totals.unwrap().plays, 1);
    }

    #[test]
    fn a_closed_beat_for_another_video_leaves_the_stream_playing() {
        let fake = Fake::new(Telemetry::default());
        let first = episode("tt9999901:1:1");
        let second = episode("tt9999901:1:2");
        fake.hear("ada", "a", second.clone(), State::Playing, 0.0);
        fake.beat(10.0, "a", second.clone(), State::Playing, 10.0);
        fake.beat(0.0, "a", first, State::Closed, 900.0);
        let streams = fake.log.live();
        assert_eq!(streams.len(), 1);
        assert_eq!((streams[0].what.clone(), streams[0].position), (Some(second.clone()), 10.0));

        fake.beat(5.0, "a", second, State::Closed, 15.0);
        let play = one(&fake);
        assert_eq!((play.position, play.ended), (15.0, End::Stopped));
    }

    #[test]
    fn plays_past_keep_are_deleted() {
        let keep = Duration::from_secs(86_400);
        let fake = Fake::new(Telemetry { keep: Some(keep), ..Telemetry::default() });
        fake.hear("ada", "a", film("tt0063350"), State::Playing, 0.0);
        fake.beat(5.0, "a", film("tt0063350"), State::Playing, 5.0);
        fake.beat(0.0, "a", film("tt0063350"), State::Closed, 5.0);
        assert_eq!(fake.rows().len(), 1);
        fake.advance(82_800.0);
        fake.log.clean().unwrap();
        assert_eq!(fake.rows().len(), 1);
        fake.advance(3_600.0);
        fake.log.clean().unwrap();
        assert_eq!(fake.rows().len(), 0);
    }

    #[test]
    #[ignore = "fills 100,000 plays; run with --ignored to time admin/plays"]
    fn a_first_page_of_100000_plays_answers_within_500_ms() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        let conn = db.open().unwrap();
        conn.execute(
            "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES \
             ('ada', 'Ada', '', 'admin', 1, 1), ('bo', 'Bo', '', 'viewer', 2, 2), ('cy', 'Cy', '', 'viewer', 3, 3)",
            [],
        )
        .unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO play_log (user, kind, video, name, detail, screen, started_at, seen_at, \
                     watched, position, duration, stalls, ended) VALUES (?1, 'title', ?2, ?3, ?4, 'Firefox on Linux', \
                     ?5, ?5, 60.0, 60.0, 3600.0, 0, 'stopped')",
                )
                .unwrap();
            let users = ["ada", "bo", "cy"];
            for i in 0..100_000_i64 {
                let started = 1_764_000_000 + i * 6;
                insert
                    .execute(params![
                        users[(i % 3) as usize],
                        format!("tt{:07}", i % 1000),
                        format!("Film number {}", i % 1000),
                        format!("{}", 1990 + i % 30),
                        started,
                    ])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        drop(conn);
        let log = PlayLog::open(&db, Telemetry::default()).unwrap();
        let asked = Asked { from: 0, offset: -300, q: None, limit: 25, before: None };
        let started = std::time::Instant::now();
        let page = read(&log, &asked);
        let elapsed = started.elapsed();
        assert_eq!(page.plays.len(), 25);
        assert_eq!(page.totals.as_ref().unwrap().plays, 3_000);
        assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
        eprintln!("admin/plays first page over 100,000 plays: {elapsed:?}");
    }
}
