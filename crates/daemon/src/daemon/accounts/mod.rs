//! The people who sign in to the web app: their accounts, the sessions their browsers hold, and
//! the limits on guessing their passwords.

mod limits;
mod password;
mod screen;
#[cfg(test)]
mod tests;
pub(crate) mod turnstile;
pub(crate) mod wrong_passwords;

pub(crate) use limits::Tries;
pub(crate) use screen::screen;

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, Transaction, TransactionBehavior, named_params, params};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, watch};
use torrential_core::metrics::{self, AuthEvent};
use torrential_core::{Error, ErrorCode};

use super::db::{Db, sql_error};
use super::gate::{Token, hex, random};
use crate::log::log;
use limits::Limits;

/// How often a session's last request is written to the database, in seconds.
pub(crate) const SEEN_EVERY: i64 = 60;
/// Passwords hashed at once, each taking 19 MiB.
const HASHES: usize = 4;
/// How long a password waits for its turn to be hashed.
const BUSY: Duration = Duration::from_secs(5);
/// Sessions still open at `:now`: 400 days from sign-in with "Keep me signed in", and otherwise
/// until 12 hours pass with no request.
const LIVE: &str =
    "CASE sessions.remember WHEN 1 THEN sessions.added_at + 400 * 86400 ELSE sessions.seen_at + 12 * 3600 END > :now";
/// Makes the oldest admin the one who started each download that has no one, at time `?1`. Incognito
/// downloads stay no one's.
const CLAIM: &str = "INSERT INTO job_users (job, user, first, added_at) \
     SELECT jobs.id, admin.id, 1, ?1 FROM jobs, \
     (SELECT id FROM users WHERE role = 'admin' ORDER BY added_at, rowid LIMIT 1) AS admin \
     WHERE jobs.incognito IS NULL AND NOT EXISTS (SELECT 1 FROM job_users WHERE job = jobs.id AND first = 1) \
     ON CONFLICT (job, user) DO UPDATE SET first = 1";
/// What `user` reads, then the password's PHC string.
const USER: &str = "users.id, users.name, users.role, users.added_at, users.password_at, users.must_change, \
                    users.seen_at, users.password";

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(transparent)]
pub struct UserId(String);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) enum Role {
    Admin,
    Viewer,
}

impl Role {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Viewer => "viewer",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct User {
    pub id: UserId,
    pub name: String,
    pub role: Role,
    pub added_at: i64,
    pub password_at: i64,
    /// An admin set the password, so the person chooses their own before anything else.
    pub must_change: bool,
    pub seen_at: Option<i64>,
}

/// A person's sessions still open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SessionCounts {
    pub sessions: u32,
    /// The IP addresses those sessions last came from.
    pub ips: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Session {
    pub id: String,
    pub user: UserId,
    pub name: String,
    pub role: Role,
    pub remember: bool,
    pub must_change: bool,
}

/// A session still open, as the admin page lists it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct LiveSession {
    pub id: String,
    pub name: String,
    /// The browser's User-Agent at sign-in.
    pub agent: Option<String>,
    pub added_at: i64,
    pub seen_at: i64,
    /// The address of its last request.
    pub seen_from: Option<String>,
}

#[derive(PartialEq, Debug)]
pub(crate) enum Refused {
    TooManyTries,
    /// The username had too many wrong passwords in a row, so it waits this many seconds.
    Wait(i64),
    BadLogin,
    Failed(Error),
}

impl From<Error> for Refused {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyTries => {
                f.write_str("Too many sign-in tries from this device, so wait a minute and try again.")
            }
            Self::Wait(seconds) => {
                let minutes = (seconds + 59) / 60;
                let unit = if minutes == 1 { "minute" } else { "minutes" };
                write!(f, "Too many wrong passwords for that username, so wait {minutes} {unit} and try again.")
            }
            Self::BadLogin => f.write_str("Invalid username or password"),
            Self::Failed(error) => f.write_str(&error.message),
        }
    }
}

pub(crate) struct Accounts {
    conn: Mutex<Connection>,
    path: PathBuf,
    limits: Mutex<Limits>,
    hashing: Arc<Semaphore>,
    /// Counts ended sessions, so a connection can end once its session does.
    ended: watch::Sender<u64>,
    wrong_passwords: Arc<wrong_passwords::WrongPasswords>,
}

impl Accounts {
    pub(crate) fn open(db: &Db) -> Result<Self, Error> {
        Ok(Self {
            conn: Mutex::new(db.open()?),
            path: db.path().to_path_buf(),
            limits: Mutex::default(),
            hashing: Arc::new(Semaphore::new(HASHES)),
            ended: watch::Sender::new(0),
            wrong_passwords: Arc::new(wrong_passwords::WrongPasswords::open(db)?),
        })
    }

    pub(crate) fn wrong_passwords(&self) -> Arc<wrong_passwords::WrongPasswords> {
        self.wrong_passwords.clone()
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn limits(&self) -> MutexGuard<'_, Limits> {
        self.limits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, e: rusqlite::Error) -> Error {
        sql_error(&self.path, e)
    }

    async fn hashing<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
        let permit = tokio::time::timeout(BUSY, self.hashing.clone().acquire_owned())
            .await
            .map_err(|_| Error::new(ErrorCode::Interrupted, "torrential is busy, so try again in a moment"))?
            .expect("the semaphore is never closed");
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        })
        .await
        .map_err(|e| Error::internal(format!("hashing a password failed: {e}")))
    }

    async fn hash(&self, name: &str, password: &str) -> Result<String, Error> {
        password::check(name, password)?;
        let password = password.to_string();
        self.hashing(move || password::hash(&password)).await?
    }

    pub(crate) async fn add(
        &self,
        name: &str,
        password: &str,
        role: Role,
        must_change: bool,
        now: i64,
    ) -> Result<User, Error> {
        self.add_where(name, password, role, must_change, now, "1").await
    }

    /// The first account, an admin, made only while there is no other.
    pub(crate) async fn add_first(&self, name: &str, password: &str, now: i64) -> Result<User, Error> {
        self.add_where(name, password, Role::Admin, false, now, "NOT EXISTS (SELECT 1 FROM users)").await
    }

    async fn add_where(
        &self,
        name: &str,
        password: &str,
        role: Role,
        must_change: bool,
        now: i64,
        only: &str,
    ) -> Result<User, Error> {
        check_name(name)?;
        let hash = self.hash(name, password).await?;
        let user = User {
            id: UserId(new_id()?),
            name: name.to_string(),
            role,
            added_at: now,
            password_at: now,
            must_change,
            seen_at: None,
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        let added = tx.execute(
            &format!(
                "INSERT INTO users (id, name, password, role, added_at, password_at, must_change) \
                 SELECT ?1, ?2, ?3, ?4, ?5, ?5, ?6 WHERE {only}"
            ),
            params![user.id, user.name, hash, role, now, must_change],
        );
        if added.map_err(|e| self.taken(e, name))? == 0 {
            return Err(Error::new(ErrorCode::Usage, "torrential is set up already, so sign in"));
        }
        if role == Role::Admin {
            tx.execute(CLAIM, [now]).map_err(|e| self.fail(e))?;
        }
        tx.commit().map_err(|e| self.fail(e))?;
        Ok(user)
    }

    pub(crate) fn any(&self) -> Result<bool, Error> {
        self.conn().query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |r| r.get(0)).map_err(|e| self.fail(e))
    }

    pub(crate) fn find(&self, name: &str) -> Result<Option<User>, Error> {
        Ok(self.stored(name)?.map(|(user, _)| user))
    }

    fn stored(&self, name: &str) -> Result<Option<(User, String)>, Error> {
        let sql = format!("SELECT {USER} FROM users WHERE name = ?1");
        self.conn().query_row(&sql, [name], |r| Ok((user(r)?, r.get(7)?))).optional().map_err(|e| self.fail(e))
    }

    /// Everyone, in the order they were added, with their sessions open at `now`.
    pub(crate) fn users(&self, now: i64) -> Result<Vec<(User, SessionCounts)>, Error> {
        let sql = format!(
            "SELECT {USER}, count(sessions.id), count(DISTINCT sessions.seen_from) FROM users \
             LEFT JOIN sessions ON sessions.user = users.id AND {LIVE} \
             GROUP BY users.id ORDER BY users.added_at, users.rowid"
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql).map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map(named_params! {":now": now}, |r| {
                Ok((user(r)?, SessionCounts { sessions: r.get(8)?, ips: r.get(9)? }))
            })
            .map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))).collect()
    }

    /// The screens each person's sessions open at `now` are on, each named once, A to Z.
    pub(crate) fn screens(&self, now: i64) -> Result<HashMap<UserId, BTreeSet<String>>, Error> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT user, agent FROM sessions WHERE agent IS NOT NULL AND {LIVE}"))
            .map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map(named_params! {":now": now}, |r| Ok((r.get::<_, UserId>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| self.fail(e))?;
        let mut screens: HashMap<UserId, BTreeSet<String>> = HashMap::new();
        for row in rows {
            let (user, agent) = row.map_err(|e| self.fail(e))?;
            screens.entry(user).or_default().extend(screen(&agent));
        }
        Ok(screens)
    }

    /// The admin added first, who owns what was there before accounts and what this user's
    /// torrential plays.
    pub(crate) fn oldest_admin(&self) -> Result<Option<UserId>, Error> {
        self.conn()
            .query_row("SELECT id FROM users WHERE role = 'admin' ORDER BY added_at, rowid LIMIT 1", [], |r| r.get(0))
            .optional()
            .map_err(|e| self.fail(e))
    }

    pub(crate) async fn set_password(
        &self,
        id: &UserId,
        password: &str,
        must_change: bool,
        now: i64,
    ) -> Result<(), Error> {
        let name: Option<String> = self
            .conn()
            .query_row("SELECT name FROM users WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(|e| self.fail(e))?;
        let hash = self.hash(&name.ok_or_else(gone)?, password).await?;
        let changed = self
            .conn()
            .execute(
                "UPDATE users SET password = ?1, password_at = ?2, must_change = ?3 WHERE id = ?4",
                params![hash, now, must_change, id],
            )
            .map_err(|e| self.fail(e))?;
        if changed == 0 {
            Err(gone())
        } else {
            self.wrong_passwords.clear(id);
            Ok(())
        }
    }

    /// Keeps the password the admin set for `id`, so they are not asked to choose their own.
    pub(crate) fn keep_password(&self, id: &UserId) -> Result<(), Error> {
        let changed =
            self.conn().execute("UPDATE users SET must_change = 0 WHERE id = ?1", [id]).map_err(|e| self.fail(e))?;
        if changed == 0 { Err(gone()) } else { Ok(()) }
    }

    /// Changes the password of `session`'s person when `current` is theirs, and ends their other
    /// sessions. Guessing `current` is limited as signing in is.
    pub(crate) async fn change_password(
        &self,
        session: &Session,
        current: &str,
        new: &str,
        from: IpAddr,
        now: i64,
    ) -> Result<(), Refused> {
        if let Err(refused) = self.limits().admit(&session.name, from, now) {
            match &refused {
                Refused::TooManyTries => metrics::auth_event(AuthEvent::TooManyTries),
                Refused::Wait(_) => metrics::auth_event(AuthEvent::UserWait),
                _ => {}
            }
            return Err(refused);
        }
        let phc: String = self
            .conn()
            .query_row("SELECT password FROM users WHERE id = ?1", [&session.user], |r| r.get(0))
            .optional()
            .map_err(|e| self.fail(e))?
            .ok_or_else(gone)?;
        let typed = current.to_string();
        if !self.hashing(move || password::verify(&typed, &phc)).await? {
            metrics::auth_event(AuthEvent::BadLogin);
            log(&format!("refused a password change for {:?} from {from}: wrong password", session.name));
            self.limits().wrong(&session.name, now);
            return Err(Refused::BadLogin);
        }
        self.limits().right(&session.name);
        self.set_password(&session.user, new, false, now).await?;
        Ok(self.end_others(&session.user, &session.id)?)
    }

    pub(crate) fn set_role(&self, id: &UserId, role: Role, now: i64) -> Result<(), Error> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        if role == Role::Viewer {
            self.keep_an_admin(&tx, id)?;
        }
        let changed =
            tx.execute("UPDATE users SET role = ?1 WHERE id = ?2", params![role, id]).map_err(|e| self.fail(e))?;
        if changed == 0 {
            return Err(gone());
        }
        if role == Role::Admin {
            tx.execute(CLAIM, [now]).map_err(|e| self.fail(e))?;
        }
        tx.execute("DELETE FROM sessions WHERE user = ?1", [id]).map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))?;
        self.ended();
        Ok(())
    }

    /// Removes an account with its history, sessions and watch time. The downloads it started
    /// become the oldest admin's.
    pub(crate) fn rename(&self, id: &UserId, name: &str) -> Result<(), Error> {
        check_name(name)?;
        let changed = self
            .conn()
            .execute("UPDATE users SET name = ?1 WHERE id = ?2", params![name, id])
            .map_err(|e| self.taken(e, name))?;
        if changed == 0 { Err(gone()) } else { Ok(()) }
    }

    fn taken(&self, e: rusqlite::Error, name: &str) -> Error {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
            return Error::new(ErrorCode::Usage, format!("someone already has the username {name}"));
        }
        self.fail(e)
    }

    pub(crate) fn remove(&self, id: &UserId, now: i64) -> Result<(), Error> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        self.keep_an_admin(&tx, id)?;
        tx.execute("DELETE FROM users WHERE id = ?1", [id]).map_err(|e| self.fail(e))?;
        tx.execute(CLAIM, [now]).map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))?;
        self.ended();
        Ok(())
    }

    fn keep_an_admin(&self, tx: &Transaction, id: &UserId) -> Result<(), Error> {
        let last: Option<bool> = tx
            .query_row(
                "SELECT role = 'admin' AND (SELECT count(*) FROM users WHERE role = 'admin') = 1 \
                 FROM users WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| self.fail(e))?;
        match last {
            None => Err(gone()),
            Some(true) => {
                Err(Error::new(ErrorCode::Usage, "this is the only admin, so make another person an admin first"))
            }
            Some(false) => Ok(()),
        }
    }

    /// Opens a session for `name` when `password` is theirs. Each address and each username,
    /// whether or not anyone has it, is limited in how often it may try.
    pub(crate) async fn sign_in(
        &self,
        name: &str,
        password: &str,
        remember: bool,
        agent: Option<&str>,
        from: IpAddr,
        now: i64,
    ) -> Result<(Session, Token), Refused> {
        if let Err(refused) = self.limits().admit(name, from, now) {
            match &refused {
                Refused::TooManyTries => metrics::auth_event(AuthEvent::TooManyTries),
                Refused::Wait(_) => metrics::auth_event(AuthEvent::UserWait),
                _ => {}
            }
            log(&format!("refused a sign-in for {name:?} from {from}: {refused}"));
            return Err(refused);
        }
        let stored = self.stored(name)?;
        let (typed, phc) = (password.to_string(), stored.as_ref().map_or(password::DUMMY, |(_, phc)| phc).to_string());
        let (right, weak) = self.hashing(move || (password::verify(&typed, &phc), password::weak(&phc))).await?;
        let user = match stored {
            Some((user, _)) if right => user,
            _ => {
                metrics::auth_event(AuthEvent::BadLogin);
                self.wrong_passwords.wrong(stored.as_ref().map(|(user, _)| &user.id), from, now);
                let reason = if stored.is_some() { "wrong password" } else { "no such user" };
                log(&format!("refused a sign-in for {name:?} from {from}: {reason}"));
                if let Some(wait) = self.limits().wrong(name, now) {
                    log(&format!("{name:?} waits {wait} s before the next sign-in"));
                }
                return Err(Refused::BadLogin);
            }
        };
        self.limits().right(name);
        if weak {
            let password = password.to_string();
            let hash = self.hashing(move || password::hash(&password)).await??;
            self.conn()
                .execute("UPDATE users SET password = ?1 WHERE id = ?2", params![hash, user.id])
                .map_err(|e| self.fail(e))?;
        }
        let opened = self.start(&user, remember, agent, from, now)?;
        self.wrong_passwords.got_in(&user.id, from, now);
        metrics::auth_event(AuthEvent::LoginOk);
        Ok(opened)
    }

    pub(crate) fn start(
        &self,
        user: &User,
        remember: bool,
        agent: Option<&str>,
        from: IpAddr,
        now: i64,
    ) -> Result<(Session, Token), Error> {
        let (id, token) = (new_id()?, Token::new()?);
        let conn = self.conn();
        conn.execute(&format!("DELETE FROM sessions WHERE NOT ({LIVE})"), named_params! {":now": now})
            .map_err(|e| self.fail(e))?;
        conn.execute(
            "INSERT INTO sessions (id, user, token_hash, remember, agent, added_at, seen_at, seen_from) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
            params![id, user.id, token.key().0.as_slice(), remember, agent, now, from.to_string()],
        )
        .map_err(|e| self.fail(e))?;
        conn.execute("UPDATE users SET seen_at = ?1 WHERE id = ?2", params![now, user.id]).map_err(|e| self.fail(e))?;
        let session = Session {
            id,
            user: user.id.clone(),
            name: user.name.clone(),
            role: user.role,
            remember,
            must_change: user.must_change,
        };
        Ok((session, token))
    }

    /// The open session whose token a cookie holds, which counts as seen at `from` `now`.
    pub(crate) fn session(&self, token: &str, from: IpAddr, now: i64) -> Result<Option<Session>, Error> {
        let Some(key) = Token::parse(token).map(|token| token.key()) else { return Ok(None) };
        let conn = self.conn();
        let sql = format!(
            "SELECT sessions.id, sessions.user, users.name, users.role, sessions.remember, users.must_change, \
             sessions.seen_at, sessions.seen_from FROM sessions JOIN users ON users.id = sessions.user \
             WHERE sessions.token_hash = :hash AND {LIVE}"
        );
        let found = conn
            .query_row(&sql, named_params! {":hash": key.0.as_slice(), ":now": now}, |r| {
                let session = Session {
                    id: r.get(0)?,
                    user: r.get(1)?,
                    name: r.get(2)?,
                    role: r.get(3)?,
                    remember: r.get(4)?,
                    must_change: r.get(5)?,
                };
                Ok((session, r.get::<_, i64>(6)?, r.get::<_, Option<String>>(7)?))
            })
            .optional()
            .map_err(|e| self.fail(e))?;
        let Some((session, seen_at, seen_from)) = found else { return Ok(None) };
        let from = from.to_string();
        if now - seen_at >= SEEN_EVERY || seen_from.as_deref() != Some(&from) {
            conn.execute(
                "UPDATE sessions SET seen_at = ?1, seen_from = ?2 WHERE id = ?3",
                params![now, from, session.id],
            )
            .map_err(|e| self.fail(e))?;
            conn.execute("UPDATE users SET seen_at = ?1 WHERE id = ?2", params![now, session.user])
                .map_err(|e| self.fail(e))?;
        }
        Ok(Some(session))
    }

    /// The sessions open at `now`, the last seen first: everyone's, or only those of `user`.
    pub(crate) fn sessions(&self, user: Option<&UserId>, now: i64) -> Result<Vec<LiveSession>, Error> {
        let sql = format!(
            "SELECT sessions.id, users.name, sessions.agent, sessions.added_at, sessions.seen_at, sessions.seen_from \
             FROM sessions JOIN users ON users.id = sessions.user \
             WHERE {LIVE} AND (:user IS NULL OR sessions.user = :user) \
             ORDER BY sessions.seen_at DESC, sessions.added_at DESC, sessions.rowid DESC"
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql).map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map(named_params! {":now": now, ":user": user}, |r| {
                Ok(LiveSession {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    agent: r.get(2)?,
                    added_at: r.get(3)?,
                    seen_at: r.get(4)?,
                    seen_from: r.get(5)?,
                })
            })
            .map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))).collect()
    }

    /// Ends session `id`, and gives whose it was, or `None` when it had ended already.
    pub(crate) fn end(&self, id: &str) -> Result<Option<String>, Error> {
        let sql =
            "DELETE FROM sessions WHERE id = ?1 RETURNING (SELECT name FROM users WHERE users.id = sessions.user)";
        let whose = self.conn().query_row(sql, [id], |r| r.get(0)).optional().map_err(|e| self.fail(e))?;
        self.ended();
        Ok(whose)
    }

    pub(crate) fn end_others(&self, user: &UserId, keep: &str) -> Result<(), Error> {
        self.conn()
            .execute("DELETE FROM sessions WHERE user = ?1 AND id != ?2", params![user, keep])
            .map_err(|e| self.fail(e))?;
        self.ended();
        Ok(())
    }

    /// Ends every session of `user`, and gives how many were open.
    pub(crate) fn end_all(&self, user: &UserId) -> Result<usize, Error> {
        let ended = self.conn().execute("DELETE FROM sessions WHERE user = ?1", [user]).map_err(|e| self.fail(e))?;
        self.ended();
        Ok(ended)
    }

    fn ended(&self) {
        self.ended.send_modify(|count| *count += 1);
    }

    /// Returns once session `id` has ended.
    pub(crate) async fn closed(&self, id: &str) {
        let mut ended = self.ended.subscribe();
        let open = || {
            let found = self.conn().query_row("SELECT 1 FROM sessions WHERE id = ?1", [id], |_| Ok(())).optional();
            found.is_ok_and(|found| found.is_some())
        };
        while open() {
            if ended.changed().await.is_err() {
                return;
            }
        }
    }
}

fn user(r: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        name: r.get(1)?,
        role: r.get(2)?,
        added_at: r.get(3)?,
        password_at: r.get(4)?,
        must_change: r.get(5)?,
        seen_at: r.get(6)?,
    })
}

fn check_name(name: &str) -> Result<(), Error> {
    if name.trim() != name || !(1..=64).contains(&name.chars().count()) {
        return Err(Error::new(ErrorCode::Usage, "a username is 1 to 64 characters, with no space at either end"));
    }
    Ok(())
}

fn gone() -> Error {
    Error::new(ErrorCode::NotFound, "that account is gone")
}

fn new_id() -> Result<String, Error> {
    let mut bytes = [0; 8];
    random(&mut bytes)?;
    Ok(hex(&bytes))
}

#[cfg(test)]
impl From<&str> for UserId {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl ToSql for UserId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

impl FromSql for UserId {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        String::column_result(value).map(Self)
    }
}

impl ToSql for Role {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for Role {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "admin" => Ok(Self::Admin),
            "viewer" => Ok(Self::Viewer),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}
