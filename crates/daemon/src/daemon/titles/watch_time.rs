//! How long each person watched, by the hour, for the admin page. Every screen that plays sends a
//! beat each `SAVE_EVERY`: where it is, and whether it plays. Nothing leaves this machine.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, TransactionBehavior, params};
use torrential_core::metrics::{self, WatchTimeOperation, WatchTimeOutcome};
use torrential_core::watching::SAVE_EVERY;
use torrential_core::{Error, TorrentId, VideoRef};

use super::super::accounts::UserId;
use super::super::db::{Db, sql_error};
use super::watching::Screen;
use crate::config::{Incognito, Telemetry};
use crate::log::log;

const FLUSH_EVERY: Duration = Duration::from_secs(60);
const CLEAN_EVERY: f64 = 86_400.0;
const ADD: &str = "INSERT INTO watch_time (user, hour, video, kind, seconds) \
                   SELECT ?1, ?2, ?3, ?4, min(?5, 3600) WHERE EXISTS (SELECT 1 FROM users WHERE id = ?1) \
                   ON CONFLICT (user, hour, video) DO UPDATE SET seconds = min(seconds + excluded.seconds, 3600)";

/// What a beat's time counts toward.
pub enum Watch {
    Title(VideoRef),
    Link(TorrentId),
    Incognito,
}

#[derive(Clone, Copy)]
struct Beat {
    at: f64,
    position: f64,
    playing: bool,
}

#[derive(Default)]
struct Unsaved {
    last: HashMap<(UserId, Screen), Beat>,
    /// By person, UTC hour and video, with the video's kind.
    seconds: HashMap<(UserId, i64, String), (&'static str, f64)>,
}

pub struct WatchTime {
    telemetry: Telemetry,
    /// Unix seconds.
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    conn: Mutex<Connection>,
    path: PathBuf,
    unsaved: Mutex<Unsaved>,
}

impl WatchTime {
    pub fn open(db: &Db, telemetry: Telemetry) -> Result<Self, Error> {
        Self::with_clock(db, telemetry, || {
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
        })
    }

    fn with_clock(
        db: &Db,
        telemetry: Telemetry,
        clock: impl Fn() -> f64 + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let (conn, path) = (Mutex::new(db.open()?), db.path().to_path_buf());
        Ok(Self { telemetry, clock: Box::new(clock), conn, path, unsaved: Mutex::default() })
    }

    pub fn on(&self) -> bool {
        self.telemetry.watch_time
    }

    fn unsaved(&self) -> MutexGuard<'_, Unsaved> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The time since `screen`'s last beat counts when both beats play and the video moved forward
    /// by at most 2.5 times that time, up to twice `SAVE_EVERY`. So pauses, buffering, seeks and a
    /// tab that slept count nothing.
    pub fn beat(&self, user: &UserId, screen: &Screen, watch: Watch, position: f64, playing: bool) {
        let (kind, video) = match watch {
            _ if !self.telemetry.watch_time => return,
            Watch::Title(video) => ("title", video.to_string()),
            Watch::Link(id) => ("link", id.to_hex()),
            Watch::Incognito if self.telemetry.incognito == Incognito::Hours => ("incognito", String::new()),
            Watch::Incognito => return,
        };
        let at = (self.clock)();
        let mut unsaved = self.unsaved();
        let Some(last) = unsaved.last.insert((user.clone(), screen.clone()), Beat { at, position, playing }) else {
            return;
        };
        let seconds = watched_between(last.at, last.position, last.playing, at, position, playing);
        if seconds > 0.0 {
            let hour = (at / 3600.0).floor() as i64 * 3600;
            let counted = &mut unsaved.seconds.entry((user.clone(), hour, video)).or_insert((kind, 0.0)).1;
            *counted += seconds;
        }
    }

    /// Writes the seconds counted since the last flush, in one transaction.
    pub fn flush(&self) -> Result<(), Error> {
        record_watch_time(WatchTimeOperation::Flush, self.write_unsaved())
    }

    fn write_unsaved(&self) -> Result<(), Error> {
        let seconds = {
            let mut unsaved = self.unsaved();
            let now = (self.clock)();
            unsaved.last.retain(|_, beat| now - beat.at < FLUSH_EVERY.as_secs_f64());
            std::mem::take(&mut unsaved.seconds)
        };
        if seconds.is_empty() {
            return Ok(());
        }
        let fail = |e| sql_error(&self.path, e);
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(fail)?;
        {
            let mut add = tx.prepare(ADD).map_err(fail)?;
            for ((user, hour, video), (kind, seconds)) in seconds {
                add.execute(params![user, hour, video, kind, seconds]).map_err(fail)?;
            }
        }
        tx.commit().map_err(fail)
    }

    fn clean(&self) -> Result<(), Error> {
        record_watch_time(WatchTimeOperation::Clean, self.clean_old())
    }

    fn clean_old(&self) -> Result<(), Error> {
        let Some(keep) = self.telemetry.keep else { return Ok(()) };
        let before = ((self.clock)() - keep.as_secs_f64()) as i64;
        self.conn()
            .execute("DELETE FROM watch_time WHERE hour < ?1", [before])
            .map(drop)
            .map_err(|e| sql_error(&self.path, e))
    }

    /// Flushes every minute, and deletes the hours past `keep` once a day.
    pub async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        let mut cleaned = f64::NEG_INFINITY;
        loop {
            tick.tick().await;
            if let Err(error) = self.flush() {
                log(&format!("cannot keep watch time: {error}"));
            }
            let now = (self.clock)();
            if now - cleaned >= CLEAN_EVERY {
                cleaned = now;
                if let Err(error) = self.clean() {
                    log(&format!("cannot delete old watch time: {error}"));
                }
            }
        }
    }

    /// Every person's seconds of each video in each hour from `from` to `to`, in Unix seconds.
    pub fn rows(&self, from: i64, to: i64) -> Result<Vec<Hour>, Error> {
        self.read(
            "SELECT user, hour, video, kind, seconds FROM watch_time WHERE hour >= ?1 AND hour < ?2",
            from,
            to,
            |r| Ok(Hour { user: r.get(0)?, hour: r.get(1)?, video: r.get(2)?, kind: r.get(3)?, seconds: r.get(4)? }),
        )
    }

    /// Every person's seconds in each hour from `from` to `to`, whatever they watched.
    pub fn totals(&self, from: i64, to: i64) -> Result<Vec<Total>, Error> {
        let sql = "SELECT user, hour, sum(seconds) FROM watch_time WHERE hour >= ?1 AND hour < ?2 GROUP BY user, hour";
        self.read(sql, from, to, |r| Ok(Total { user: r.get(0)?, hour: r.get(1)?, seconds: r.get(2)? }))
    }

    fn read<T>(
        &self,
        sql: &str,
        from: i64,
        to: i64,
        row: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, Error> {
        self.flush()?;
        let fail = |e| sql_error(&self.path, e);
        let conn = self.conn();
        let mut stmt = conn.prepare(sql).map_err(fail)?;
        let rows = stmt.query_map([from, to], row).map_err(fail)?;
        rows.map(|row| row.map_err(fail)).collect()
    }

    /// The films, episodes and link plays `user`, or each person, has watch time of from `from` to
    /// `to`, each counted once a person. Incognito plays are not counted.
    pub fn started(&self, from: i64, to: i64, user: Option<&UserId>) -> Result<u32, Error> {
        self.conn()
            .query_row(
                "SELECT count(*) FROM (SELECT DISTINCT user, video FROM watch_time WHERE hour >= ?1 AND hour < ?2 \
                 AND kind != 'incognito' AND (?3 IS NULL OR user = ?3))",
                params![from, to, user],
                |r| r.get(0),
            )
            .map_err(|e| sql_error(&self.path, e))
    }
}

/// The seconds between two beats that count as watching: both must play and the video must move
/// forward by more than nothing and at most 2.5 times the time between them, up to twice
/// `SAVE_EVERY`. So pauses, buffering, seeks and a tab that slept count nothing.
pub(super) fn watched_between(
    last_at: f64,
    last_position: f64,
    last_playing: bool,
    at: f64,
    position: f64,
    playing: bool,
) -> f64 {
    let (wall, moved) = (at - last_at, position - last_position);
    if last_playing && playing && moved > 0.0 && moved <= 2.5 * wall {
        wall.min(2.0 * SAVE_EVERY.as_secs_f64())
    } else {
        0.0
    }
}

fn record_watch_time(operation: WatchTimeOperation, result: Result<(), Error>) -> Result<(), Error> {
    let outcome = if result.is_ok() { WatchTimeOutcome::Ok } else { WatchTimeOutcome::Failed };
    metrics::watch_time_flush(operation, outcome);
    result
}

/// One person's seconds of one video in one UTC hour.
pub struct Hour {
    pub user: UserId,
    /// Unix seconds at the start of the hour.
    pub hour: i64,
    /// A `VideoRef`, a link play's infohash, or empty for incognito.
    pub video: String,
    /// `title`, `link` or `incognito`.
    pub kind: String,
    pub seconds: f64,
}

/// One person's seconds in one UTC hour.
pub struct Total {
    pub user: UserId,
    /// Unix seconds at the start of the hour.
    pub hour: i64,
    pub seconds: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = 1_764_000_000.0;

    struct Fake {
        time: WatchTime,
        now: Arc<Mutex<f64>>,
    }

    impl Fake {
        fn new(telemetry: Telemetry) -> (Fake, tempfile::TempDir) {
            let dir = tempfile::tempdir().unwrap();
            let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
            let add = "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('ada', 'ada', '', 'admin', 1, 1)";
            db.open().unwrap().execute(add, []).unwrap();
            let now = Arc::new(Mutex::new(HOUR));
            let clock = now.clone();
            let time = WatchTime::with_clock(&db, telemetry, move || *clock.lock().unwrap()).unwrap();
            (Fake { time, now }, dir)
        }

        /// A beat `after` seconds after the one before.
        fn beat(&self, after: f64, tab: &str, watch: Watch, position: f64, playing: bool) {
            *self.now.lock().unwrap() += after;
            self.time.beat(&UserId::from("ada"), &Screen::Tab(tab.into()), watch, position, playing);
        }

        fn film(&self, after: f64, position: f64, playing: bool) {
            self.beat(after, "a", film(), position, playing);
        }

        fn rows(&self) -> Vec<(String, String, f64)> {
            self.time.flush().unwrap();
            let conn = self.time.conn();
            let mut stmt = conn.prepare("SELECT video, kind, seconds FROM watch_time ORDER BY video").unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
        }
    }

    fn film() -> Watch {
        Watch::Title("tt0063350".parse().unwrap())
    }

    fn night(seconds: f64) -> Vec<(String, String, f64)> {
        vec![("tt0063350".into(), "title".into(), seconds)]
    }

    #[test]
    fn playing_counts_the_time_between_beats_up_to_twice_save_every() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 105.0, true);
        fake.film(5.0, 110.0, true);
        fake.film(12.0, 122.0, true);
        assert_eq!(fake.rows(), night(20.0));
        fake.film(5.0, 127.0, true);
        assert_eq!(fake.rows(), night(25.0), "a flush adds to the hour");
    }

    #[test]
    fn a_pause_counts_nothing() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 105.0, true);
        fake.film(2.0, 107.0, false);
        fake.film(40.0, 107.0, true);
        fake.film(5.0, 112.0, true);
        assert_eq!(fake.rows(), night(10.0));
    }

    #[test]
    fn a_seek_counts_nothing() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 700.0, true);
        fake.film(5.0, 600.0, true);
        fake.film(5.0, 605.0, true);
        assert_eq!(fake.rows(), night(5.0));
    }

    #[test]
    fn buffering_counts_nothing() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 100.0, true);
        fake.film(5.0, 100.0, true);
        fake.film(5.0, 105.0, true);
        assert_eq!(fake.rows(), night(5.0));
    }

    #[test]
    fn a_tab_that_slept_counts_nothing() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        fake.film(0.0, 100.0, true);
        fake.film(3_000.0, 100.0, true);
        assert_eq!(fake.rows(), []);
    }

    #[test]
    fn two_tabs_each_count_their_own_time() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        let link = || Watch::Link(TorrentId::from_bytes([7; 20]));
        fake.beat(0.0, "a", film(), 100.0, true);
        fake.beat(1.0, "b", link(), 2_000.0, true);
        fake.beat(4.0, "a", film(), 105.0, true);
        fake.beat(1.0, "b", link(), 2_005.0, true);
        let mut rows = vec![("07".repeat(20), "link".into(), 5.0)];
        rows.extend(night(5.0));
        assert_eq!(fake.rows(), rows);
    }

    #[test]
    fn incognito_counts_with_no_title_unless_set_to_none() {
        for (incognito, rows) in
            [(Incognito::Hours, vec![(String::new(), "incognito".into(), 5.0)]), (Incognito::None, vec![])]
        {
            let (fake, _dir) = Fake::new(Telemetry { incognito, ..Telemetry::default() });
            fake.beat(0.0, "a", Watch::Incognito, 100.0, true);
            fake.beat(5.0, "a", Watch::Incognito, 105.0, true);
            assert_eq!(fake.rows(), rows);
        }
    }

    #[test]
    fn nothing_counts_with_watch_time_off() {
        let (fake, _dir) = Fake::new(Telemetry { watch_time: false, ..Telemetry::default() });
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 105.0, true);
        assert_eq!(fake.rows(), []);
    }

    #[test]
    fn started_counts_each_persons_videos_once() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        let conn = fake.time.conn();
        let hour = HOUR as i64;
        conn.execute_batch(&format!(
            "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('bo', 'bo', '', 'viewer', 1, 1);
             INSERT INTO watch_time (user, hour, video, kind, seconds) VALUES
                 ('ada', {hour}, 'tt0063350', 'title', 600), ('ada', {next}, 'tt0063350', 'title', 600),
                 ('bo', {hour}, 'tt0063350', 'title', 600), ('bo', {hour}, 'tt9999901:1:1', 'title', 600),
                 ('bo', {hour}, '', 'incognito', 600), ('bo', {before}, 'tt0100258', 'title', 600);",
            next = hour + 3600,
            before = hour - 3600,
        ))
        .unwrap();
        drop(conn);
        let to = hour + 7200;
        assert_eq!(fake.time.started(hour, to, None).unwrap(), 3);
        assert_eq!(fake.time.started(hour, to, Some(&UserId::from("ada"))).unwrap(), 1);
        assert_eq!(fake.time.started(hour, to, Some(&UserId::from("bo"))).unwrap(), 2);
    }

    #[test]
    fn totals_add_up_each_persons_hour() {
        let (fake, _dir) = Fake::new(Telemetry::default());
        let link = || Watch::Link(TorrentId::from_bytes([7; 20]));
        fake.beat(0.0, "a", film(), 100.0, true);
        fake.beat(1.0, "b", link(), 2_000.0, true);
        fake.beat(4.0, "a", film(), 105.0, true);
        fake.beat(1.0, "b", link(), 2_005.0, true);
        let hour = HOUR as i64;
        let totals = fake.time.totals(hour, hour + 3600).unwrap();
        let totals: Vec<_> = totals.into_iter().map(|total| (total.user, total.hour, total.seconds)).collect();
        assert_eq!(totals, [(UserId::from("ada"), hour, 10.0)]);
    }

    #[test]
    fn hours_past_keep_are_deleted() {
        let keep = Duration::from_secs(86_400);
        let (fake, _dir) = Fake::new(Telemetry { keep: Some(keep), ..Telemetry::default() });
        fake.film(0.0, 100.0, true);
        fake.film(5.0, 105.0, true);
        *fake.now.lock().unwrap() += 82_800.0;
        fake.time.clean().unwrap();
        assert_eq!(fake.rows(), night(5.0));
        *fake.now.lock().unwrap() += 3_600.0;
        fake.time.clean().unwrap();
        assert_eq!(fake.rows(), []);
    }
}
