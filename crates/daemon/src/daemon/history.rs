//! What each person did, newest first: the plays, downloads, saves, sign-ins and new accounts the
//! admin page's Last activity lists, read across the engine's tables.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, Params, params};
use torrential_core::Error;
use torrential_core::watching::finished;

use super::accounts::UserId;
use super::db::{Db, sql_error};

/// Everything Last activity lists, one row each: when, whose, which kind (the order same-second
/// rows show in), and what the kind needs. A download's first player started it if they played it
/// within the hour it was added; later, it was handed to them or no one had played it.
const DONE: &str = "WITH done (at, user, kind, a, b, position, duration) AS ( \
    SELECT updated_at, user, 0, video, NULL, position, duration FROM watched \
    UNION ALL SELECT jobs.added_at, job_users.user, 1, coalesce(jobs.name, jobs.id), \
        json_extract(jobs.error, '$.message'), NULL, NULL \
        FROM job_users JOIN jobs ON jobs.id = job_users.job WHERE job_users.first = 1 AND jobs.incognito IS NULL \
        AND job_users.added_at < jobs.added_at + 3600 \
    UNION ALL SELECT saved_at, user, 2, name, NULL, NULL, NULL FROM library \
    UNION ALL SELECT added_at, user, 3, agent, NULL, NULL, NULL FROM sessions \
    UNION ALL SELECT added_at, id, 4, NULL, seen_at IS NOT NULL, NULL, NULL FROM users)";

/// One thing a person did.
pub(crate) struct Done {
    /// Unix seconds.
    pub at: i64,
    pub user: UserId,
    pub did: Did,
}

pub(crate) enum Did {
    Watched {
        video: String,
        position: f64,
        duration: Option<f64>,
    },
    /// `error` is why it failed: its error's message.
    Started {
        name: String,
        error: Option<String>,
    },
    Saved {
        name: String,
    },
    SignedIn {
        agent: Option<String>,
    },
    Added {
        signed_in: bool,
    },
}

/// The history, on a connection of its own to the engine's database.
pub struct History {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl History {
    pub fn open(db: &Db) -> Result<History, Error> {
        Ok(History { conn: Mutex::new(db.open()?), path: db.path().to_path_buf() })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, e: rusqlite::Error) -> Error {
        sql_error(&self.path, e)
    }

    /// Each person's newest, newest first.
    pub(crate) fn newest(&self) -> Result<Vec<Done>, Error> {
        let sql = format!(
            "{DONE} SELECT at, user, kind, a, b, position, duration FROM \
             (SELECT *, row_number() OVER (PARTITION BY user ORDER BY at DESC, kind) AS place FROM done) \
             WHERE place = 1 ORDER BY at DESC, kind"
        );
        self.read(&sql, [], usize::MAX).map(|(newest, _)| newest)
    }

    /// `user`'s from `from` to before `before`, newest first: `limit` of them, and any more in the
    /// last one's second, so the next page can start before it. Then whether there are more.
    pub(crate) fn page(&self, user: &UserId, from: i64, before: i64, limit: usize) -> Result<(Vec<Done>, bool), Error> {
        let sql = format!(
            "{DONE} SELECT at, user, kind, a, b, position, duration FROM done \
             WHERE user = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC, kind"
        );
        self.read(&sql, params![user, from, before], limit)
    }

    fn read(&self, sql: &str, params: impl Params, limit: usize) -> Result<(Vec<Done>, bool), Error> {
        let conn = self.conn();
        let mut stmt = conn.prepare(sql).map_err(|e| self.fail(e))?;
        let mut page = Vec::new();
        for row in stmt.query_map(params, done).map_err(|e| self.fail(e))? {
            let row = row.map_err(|e| self.fail(e))?;
            if page.len() >= limit && page.last().is_some_and(|last: &Done| last.at != row.at) {
                return Ok((page, true));
            }
            page.push(row);
        }
        Ok((page, false))
    }

    /// How many films and episodes each person last left in their credits from `from` to `to`.
    pub(crate) fn finished(&self, from: i64, to: i64) -> Result<HashMap<UserId, u32>, Error> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT user, position, duration FROM watched WHERE updated_at >= ?1 AND updated_at < ?2")
            .map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map([from, to], |r| Ok((r.get::<_, UserId>(0)?, r.get::<_, f64>(1)?, r.get::<_, Option<f64>>(2)?)))
            .map_err(|e| self.fail(e))?;
        let mut counts = HashMap::new();
        for row in rows {
            let (user, position, duration) = row.map_err(|e| self.fail(e))?;
            if finished(position, duration) {
                *counts.entry(user).or_default() += 1;
            }
        }
        Ok(counts)
    }
}

fn done(r: &rusqlite::Row) -> rusqlite::Result<Done> {
    let did = match r.get::<_, i64>(2)? {
        0 => Did::Watched { video: r.get(3)?, position: r.get(5)?, duration: r.get(6)? },
        1 => Did::Started { name: r.get(3)?, error: r.get(4)? },
        2 => Did::Saved { name: r.get(3)? },
        3 => Did::SignedIn { agent: r.get(3)? },
        _ => Did::Added { signed_in: r.get(4)? },
    };
    Ok(Done { at: r.get(0)?, user: r.get(1)?, did })
}
