//! Wrong passwords for names that exist, by person, address and UTC hour, for the admin page's
//! "Needs a look" alerts. Addresses are kept 30 days.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, TransactionBehavior, params};
use torrential_core::Error;
use torrential_core::metrics::{self, WrongPasswordOutcome};

use super::super::db::{Db, sql_error};
use super::UserId;
use crate::log::log;

const FLUSH_EVERY: Duration = Duration::from_secs(60);
const CLEAN_EVERY: f64 = 86_400.0;
/// Addresses are kept 30 days.
const KEEP: i64 = 30 * 86_400;
/// Wrong passwords in this window need a look.
const WINDOW: i64 = 7 * 86_400;
/// This many wrong passwords for one person need a look.
const NEED: u32 = 5;
/// A sign-in from the same address this soon after wrong passwords marks them as got in.
const GOT_IN_WITHIN: i64 = 86_400;

const ADD: &str = "INSERT INTO wrong_passwords (user, address, hour, tries, first_at, last_at, got_in_at) \
                   SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 WHERE EXISTS (SELECT 1 FROM users WHERE id = ?1) \
                   ON CONFLICT (user, address, hour) DO UPDATE SET \
                   tries = tries + excluded.tries, \
                   first_at = min(first_at, excluded.first_at), \
                   last_at = max(last_at, excluded.last_at), \
                   got_in_at = coalesce(got_in_at, excluded.got_in_at)";

/// One person's wrong passwords that need a look.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub id: String,
    pub person: String,
    pub count: u32,
    pub first: i64,
    pub last: i64,
    pub from: Option<String>,
    pub several: bool,
    pub got_in: bool,
}

#[derive(Clone, Copy)]
struct Count {
    tries: u32,
    first_at: i64,
    last_at: i64,
    got_in_at: Option<i64>,
}

pub struct WrongPasswords {
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    conn: Mutex<Connection>,
    path: PathBuf,
    unsaved: Mutex<HashMap<(UserId, String, i64), Count>>,
}

impl WrongPasswords {
    pub fn open(db: &Db) -> Result<Self, Error> {
        Self::with_clock(db, || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()))
    }

    fn with_clock(db: &Db, clock: impl Fn() -> f64 + Send + Sync + 'static) -> Result<Self, Error> {
        let (conn, path) = (Mutex::new(db.open()?), db.path().to_path_buf());
        Ok(Self { clock: Box::new(clock), conn, path, unsaved: Mutex::default() })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unsaved(&self) -> MutexGuard<'_, HashMap<(UserId, String, i64), Count>> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, e: rusqlite::Error) -> Error {
        sql_error(&self.path, e)
    }

    fn store_failed(&self, error: &Error) {
        metrics::wrong_password(WrongPasswordOutcome::StoreFailed);
        log(&format!("cannot keep wrong passwords: {error}"));
    }

    /// One wrong password at `at` from `address` for `user`, or for a name no one has.
    pub fn wrong(&self, user: Option<&UserId>, address: IpAddr, at: i64) {
        let Some(user) = user else {
            metrics::wrong_password(WrongPasswordOutcome::UnknownName);
            return;
        };
        let hour = at.div_euclid(3600) * 3600;
        let mut unsaved = self.unsaved();
        let count = unsaved.entry((user.clone(), address.to_string(), hour)).or_insert(Count {
            tries: 0,
            first_at: at,
            last_at: at,
            got_in_at: None,
        });
        count.tries = count.tries.saturating_add(1);
        count.first_at = count.first_at.min(at);
        count.last_at = count.last_at.max(at);
        metrics::wrong_password(WrongPasswordOutcome::Kept);
    }

    /// `user` signed in from `address` at `at`: mark wrong passwords from that address in the day
    /// before as got in.
    pub fn got_in(&self, user: &UserId, address: IpAddr, at: i64) {
        let address = address.to_string();
        let earliest = at - GOT_IN_WITHIN;
        {
            let mut unsaved = self.unsaved();
            for ((owner, from, _), count) in unsaved.iter_mut() {
                if owner == user
                    && from == &address
                    && count.last_at <= at
                    && count.last_at >= earliest
                    && count.got_in_at.is_none()
                {
                    count.got_in_at = Some(at);
                }
            }
        }
        if let Err(error) = self.flush() {
            log(&format!("cannot keep wrong passwords: {error}"));
        }
        let result = self.conn().execute(
            "UPDATE wrong_passwords SET got_in_at = ?1 \
             WHERE user = ?2 AND address = ?3 AND got_in_at IS NULL AND last_at <= ?1 AND last_at >= ?4",
            params![at, user, address, earliest],
        );
        if let Err(error) = result {
            self.store_failed(&self.fail(error));
        }
    }

    /// Wrong passwords that need a look at `now`.
    pub fn alerts(&self, now: i64) -> Result<Vec<Alert>, Error> {
        self.flush()?;
        let since = now - WINDOW;
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT wp.user, users.name, wp.address, wp.tries, wp.first_at, wp.last_at, wp.got_in_at \
                 FROM wrong_passwords AS wp \
                 JOIN users ON users.id = wp.user \
                 LEFT JOIN dismissed_alerts AS da ON da.user = wp.user \
                 WHERE wp.last_at >= max(users.password_at, coalesce(da.at, 0), ?1) AND wp.last_at <= ?2 \
                 ORDER BY wp.user, wp.hour",
            )
            .map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map(params![since, now], |r| {
                Ok(Row {
                    user: r.get(0)?,
                    person: r.get(1)?,
                    address: r.get(2)?,
                    tries: r.get(3)?,
                    first_at: r.get(4)?,
                    last_at: r.get(5)?,
                    got_in_at: r.get(6)?,
                })
            })
            .map_err(|e| self.fail(e))?;
        let mut found: HashMap<UserId, Acc> = HashMap::new();
        for row in rows {
            let row = row.map_err(|e| self.fail(e))?;
            let acc = found.entry(row.user.clone()).or_insert_with(|| Acc {
                id: row.user.clone(),
                person: row.person.clone(),
                count: 0,
                first: row.first_at,
                last: row.last_at,
                addresses: HashMap::new(),
                got_in: false,
            });
            acc.count = acc.count.saturating_add(row.tries);
            acc.first = acc.first.min(row.first_at);
            acc.last = acc.last.max(row.last_at);
            *acc.addresses.entry(row.address).or_default() += row.tries;
            acc.got_in |= row.got_in_at.is_some();
        }
        let mut alerts: Vec<Alert> = found
            .into_values()
            .filter(|acc| acc.count >= NEED)
            .map(|acc| {
                let from = acc
                    .addresses
                    .iter()
                    .max_by(|(a, a_tries), (b, b_tries)| a_tries.cmp(b_tries).then_with(|| b.cmp(a)))
                    .map(|(address, _)| address.clone());
                Alert {
                    id: acc.id.0,
                    person: acc.person,
                    count: acc.count,
                    first: acc.first,
                    last: acc.last,
                    from,
                    several: acc.addresses.len() > 1,
                    got_in: acc.got_in,
                }
            })
            .collect();
        alerts.sort_by(|a, b| {
            b.count.cmp(&a.count).then_with(|| b.last.cmp(&a.last)).then_with(|| a.person.cmp(&b.person))
        });
        Ok(alerts)
    }

    /// Dismisses the alert for person `id` at `at`, clearing their earlier wrong passwords.
    pub fn dismiss(&self, id: &str, at: i64) -> Result<(), Error> {
        self.unsaved().retain(|(user, _, _), count| user.0.as_str() != id || count.last_at > at);
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        tx.execute(
            "INSERT INTO dismissed_alerts (user, at) SELECT id, ?2 FROM users WHERE id = ?1 \
             ON CONFLICT (user) DO UPDATE SET at = excluded.at",
            params![id, at],
        )
        .map_err(|e| self.fail(e))?;
        tx.execute("DELETE FROM wrong_passwords WHERE user = ?1 AND last_at <= ?2", params![id, at])
            .map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))
    }

    /// Clears the wrong passwords of `user`, after their password changes.
    pub(crate) fn clear(&self, user: &UserId) {
        self.unsaved().retain(|(owner, _, _), _| owner != user);
        let result = self.conn().execute("DELETE FROM wrong_passwords WHERE user = ?1", [user]);
        if let Err(error) = result {
            self.store_failed(&self.fail(error));
        }
    }

    /// Writes the wrong passwords counted since the last flush, in one transaction.
    pub fn flush(&self) -> Result<(), Error> {
        let result = self.write_unsaved();
        if result.is_err() {
            metrics::wrong_password(WrongPasswordOutcome::StoreFailed);
        }
        result
    }

    fn write_unsaved(&self) -> Result<(), Error> {
        let pending = std::mem::take(&mut *self.unsaved());
        if pending.is_empty() {
            return Ok(());
        }
        let write = (|| {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
            {
                let mut add = tx.prepare(ADD).map_err(|e| self.fail(e))?;
                for ((user, address, hour), count) in &pending {
                    add.execute(params![
                        user,
                        address,
                        hour,
                        count.tries,
                        count.first_at,
                        count.last_at,
                        count.got_in_at
                    ])
                    .map_err(|e| self.fail(e))?;
                }
            }
            tx.commit().map_err(|e| self.fail(e))
        })();
        if write.is_err() {
            let mut unsaved = self.unsaved();
            for (key, count) in pending {
                match unsaved.entry(key) {
                    Entry::Vacant(slot) => {
                        slot.insert(count);
                    }
                    Entry::Occupied(mut slot) => {
                        let mine = slot.get_mut();
                        mine.tries = mine.tries.saturating_add(count.tries);
                        mine.first_at = mine.first_at.min(count.first_at);
                        mine.last_at = mine.last_at.max(count.last_at);
                        mine.got_in_at = mine.got_in_at.or(count.got_in_at);
                    }
                }
            }
        }
        write
    }

    pub fn clean(&self) -> Result<(), Error> {
        let before = (self.clock)() as i64 - KEEP;
        self.conn()
            .execute("DELETE FROM wrong_passwords WHERE last_at < ?1", [before])
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    /// Flushes every minute, and deletes the addresses past 30 days once a day.
    pub async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        let mut cleaned = f64::NEG_INFINITY;
        loop {
            tick.tick().await;
            if let Err(error) = self.flush() {
                log(&format!("cannot keep wrong passwords: {error}"));
            }
            let now = (self.clock)();
            if now - cleaned >= CLEAN_EVERY {
                cleaned = now;
                if let Err(error) = self.clean() {
                    log(&format!("cannot delete old wrong passwords: {error}"));
                }
            }
        }
    }
}

struct Row {
    user: UserId,
    person: String,
    address: String,
    tries: u32,
    first_at: i64,
    last_at: i64,
    got_in_at: Option<i64>,
}

struct Acc {
    id: UserId,
    person: String,
    count: u32,
    first: i64,
    last: i64,
    addresses: HashMap<String, u32>,
    got_in: bool,
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use rusqlite::Connection;

    use super::super::{Accounts, Refused, Role};
    use super::*;
    use crate::daemon::db;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;
    const A: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10));
    const B: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 11));
    const PASSWORD: &str = "correct horse battery";
    const WRONG: &str = "incorrect horse battery";

    fn theo() -> UserId {
        UserId::from("theo")
    }

    struct Store {
        dir: tempfile::TempDir,
        wrong: WrongPasswords,
        now: Arc<Mutex<f64>>,
    }

    impl Store {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = db::connect(&dir.path().join("state.db")).unwrap();
            db.open()
                .unwrap()
                .execute_batch(
                    "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES \
                     ('ada', 'Ada', '', 'admin', 1, 1), ('theo', 'Theo', '', 'viewer', 2, 2);",
                )
                .unwrap();
            let now = Arc::new(Mutex::new(NOW as f64));
            let clock = now.clone();
            let wrong = WrongPasswords::with_clock(&db, move || *clock.lock().unwrap()).unwrap();
            Self { dir, wrong, now }
        }

        fn sql(&self) -> Connection {
            Connection::open(self.dir.path().join("state.db")).unwrap()
        }

        fn rows(&self) -> i64 {
            self.sql().query_row("SELECT count(*) FROM wrong_passwords", [], |r| r.get(0)).unwrap()
        }
    }

    #[test]
    fn four_tries_are_quiet_and_five_need_a_look() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..4 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        assert!(home.wrong.alerts(NOW).unwrap().is_empty());
        home.wrong.wrong(Some(&theo), A, NOW + 10);
        let alerts = home.wrong.alerts(NOW + 10).unwrap();
        assert_eq!(alerts.len(), 1);
        let alert = &alerts[0];
        assert_eq!(alert.id, "theo");
        assert_eq!(alert.person, "Theo");
        assert_eq!(alert.count, 5);
        assert_eq!((alert.first, alert.last), (NOW, NOW + 10));
        assert_eq!(alert.from.as_deref(), Some("192.168.1.10"));
        assert!(!alert.several);
        assert!(!alert.got_in);
    }

    #[test]
    fn two_addresses_count_together_and_name_the_busiest() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..3 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        for _ in 0..2 {
            home.wrong.wrong(Some(&theo), B, NOW + 1);
        }
        let alert = home.wrong.alerts(NOW + 1).unwrap().remove(0);
        assert_eq!(alert.count, 5);
        assert_eq!(alert.from.as_deref(), Some("192.168.1.10"));
        assert!(alert.several);
    }

    #[test]
    fn a_dismissal_clears_the_alert_and_five_more_need_a_look_again() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        home.wrong.flush().unwrap();
        home.wrong.dismiss("theo", NOW + 1).unwrap();
        assert!(home.wrong.alerts(NOW + 1).unwrap().is_empty());
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW + 2);
        }
        home.wrong.dismiss("theo", NOW + 3).unwrap();
        assert!(home.wrong.alerts(NOW + 3).unwrap().is_empty());
        for _ in 0..4 {
            home.wrong.wrong(Some(&theo), A, NOW + 4);
        }
        assert!(home.wrong.alerts(NOW + 4).unwrap().is_empty());
        home.wrong.wrong(Some(&theo), A, NOW + 5);
        let alerts = home.wrong.alerts(NOW + 5).unwrap();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].count, 5);
    }

    #[test]
    fn signing_in_from_the_same_address_within_a_day_marks_got_in() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        home.wrong.got_in(&theo, B, NOW + 10);
        assert!(!home.wrong.alerts(NOW + 10).unwrap()[0].got_in, "another address does not count");
        home.wrong.got_in(&theo, A, NOW + DAY);
        assert!(home.wrong.alerts(NOW + DAY).unwrap()[0].got_in, "exactly 24 hours later still counts");
    }

    #[test]
    fn signing_in_from_the_same_address_after_a_day_does_not_mark_got_in() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        home.wrong.got_in(&theo, A, NOW + DAY + 1);
        let alerts = home.wrong.alerts(NOW + DAY + 1).unwrap();
        assert_eq!(alerts.len(), 1);
        assert!(!alerts[0].got_in);
    }

    #[test]
    fn signing_in_marks_wrong_passwords_not_yet_flushed() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        home.wrong.got_in(&theo, A, NOW + 5);
        assert!(home.wrong.alerts(NOW + 5).unwrap()[0].got_in);
    }

    #[test]
    fn alerts_look_back_seven_days() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        assert_eq!(home.wrong.alerts(NOW + 7 * DAY).unwrap().len(), 1);
        assert!(home.wrong.alerts(NOW + 7 * DAY + 1).unwrap().is_empty());
    }

    #[test]
    fn addresses_are_kept_thirty_days() {
        let home = Store::new();
        let theo = theo();
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        home.wrong.flush().unwrap();
        assert_eq!(home.rows(), 1);
        *home.now.lock().unwrap() = (NOW + 30 * DAY - 1) as f64;
        home.wrong.clean().unwrap();
        assert_eq!(home.rows(), 1);
        *home.now.lock().unwrap() = (NOW + 30 * DAY + 1) as f64;
        home.wrong.clean().unwrap();
        assert_eq!(home.rows(), 0);
    }

    #[test]
    fn an_unknown_name_is_only_counted_and_never_an_alert() {
        let handle = crate::daemon::metrics::handle().expect("a metrics recorder");
        let home = Store::new();
        for _ in 0..5 {
            home.wrong.wrong(None, A, NOW);
        }
        assert!(home.wrong.alerts(NOW).unwrap().is_empty());
        assert_eq!(home.rows(), 0);
        let text = handle.render();
        assert!(text.contains("outcome=\"unknown_name\""), "{text}");
    }

    #[test]
    fn a_store_failure_is_counted_and_keeps_the_tries() {
        let handle = crate::daemon::metrics::handle().expect("a metrics recorder");
        let home = Store::new();
        let theo = theo();
        let conn = home.sql();
        conn.execute("DROP TABLE wrong_passwords", []).unwrap();
        drop(conn);
        for _ in 0..5 {
            home.wrong.wrong(Some(&theo), A, NOW);
        }
        assert!(home.wrong.flush().is_err());
        assert_eq!(home.wrong.unsaved().values().map(|count| count.tries).sum::<u32>(), 5);
        let text = handle.render();
        assert!(text.contains("outcome=\"store_failed\""), "{text}");
    }

    async fn accounts() -> (tempfile::TempDir, Accounts) {
        let dir = tempfile::tempdir().unwrap();
        let accounts = Accounts::open(&db::connect(&dir.path().join("state.db")).unwrap()).unwrap();
        (dir, accounts)
    }

    #[tokio::test]
    async fn sign_in_records_a_wrong_password_and_marks_got_in_from_the_same_address() {
        let (_dir, accounts) = accounts().await;
        accounts.add("Theo", PASSWORD, Role::Viewer, false, NOW - DAY).await.unwrap();
        for _ in 0..5 {
            assert_eq!(accounts.sign_in("Theo", WRONG, false, None, A, NOW).await.err(), Some(Refused::BadLogin));
        }
        let alerts = accounts.wrong_passwords().alerts(NOW).unwrap();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].count, 5);
        assert!(!alerts[0].got_in);
        accounts.sign_in("Theo", PASSWORD, false, None, B, NOW + 60).await.unwrap();
        assert!(!accounts.wrong_passwords().alerts(NOW + 60).unwrap()[0].got_in);
        accounts.sign_in("Theo", PASSWORD, false, None, A, NOW + 61).await.unwrap();
        assert!(accounts.wrong_passwords().alerts(NOW + 61).unwrap()[0].got_in);
    }

    #[tokio::test]
    async fn a_password_reset_clears_the_alert() {
        let (_dir, accounts) = accounts().await;
        let theo = accounts.add("Theo", PASSWORD, Role::Viewer, false, NOW - DAY).await.unwrap();
        for _ in 0..5 {
            assert_eq!(accounts.sign_in("Theo", WRONG, false, None, A, NOW).await.err(), Some(Refused::BadLogin));
        }
        assert_eq!(accounts.wrong_passwords().alerts(NOW).unwrap().len(), 1);
        accounts.set_password(&theo.id, "battery staple horse", false, NOW + 1).await.unwrap();
        assert!(accounts.wrong_passwords().alerts(NOW + 1).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failing_store_never_changes_a_sign_in_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let accounts = Accounts::open(&db::connect(&path).unwrap()).unwrap();
        accounts.add("Theo", PASSWORD, Role::Viewer, false, NOW - DAY).await.unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute("DROP TABLE wrong_passwords", []).unwrap();
        drop(conn);
        assert_eq!(accounts.sign_in("Theo", WRONG, false, None, A, NOW).await.err(), Some(Refused::BadLogin));
        let good = accounts.sign_in("Theo", PASSWORD, false, None, A, NOW + 1).await;
        assert_eq!(good.err(), None, "a failing store must not refuse the right password");
    }
}
