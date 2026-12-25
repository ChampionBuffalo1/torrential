//! The engine's SQLite database: its schema, how it migrates, and the one way to open it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use torrential_core::metrics::{self, StateErrorKind};
use torrential_core::{Error, ErrorCode};

use crate::log::log;

/// The schema version is how many of these ran. An older version goes on with a database that still
/// [`serves`] it, which it can tell only from the schema: a migration that changes what stored
/// values mean has to rename their column or table too. Once released, a migration stays in the
/// list, even when the change that needed it is reverted: databases already count it.
pub(super) const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE jobs (
    id TEXT PRIMARY KEY,
    info_hash TEXT NOT NULL,
    name TEXT,
    dir BLOB NOT NULL,
    selection TEXT NOT NULL,
    max_size INTEGER NOT NULL,
    magnet TEXT,
    intent TEXT NOT NULL CHECK (intent IN ('running', 'paused', 'done', 'failed')),
    finished_at INTEGER,
    error TEXT,
    added_at INTEGER NOT NULL,
    verified INTEGER NOT NULL DEFAULT 0,
    CHECK ((intent = 'done') = (finished_at IS NOT NULL)),
    CHECK ((intent = 'failed') = (error IS NOT NULL))
) STRICT;
CREATE TABLE aliases (
    hash TEXT PRIMARY KEY,
    job TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE
) STRICT;
CREATE TABLE metainfo (
    id TEXT PRIMARY KEY,
    bytes BLOB NOT NULL,
    saved_at INTEGER NOT NULL
) STRICT;
CREATE TABLE resume (
    job TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    bytes BLOB NOT NULL,
    saved_at INTEGER NOT NULL
) STRICT;
CREATE TABLE tombstones (
    id TEXT PRIMARY KEY,
    name TEXT,
    path BLOB,
    removed_at INTEGER NOT NULL
) STRICT;
CREATE TABLE results (
    id TEXT PRIMARY KEY,
    release TEXT NOT NULL,
    seen_at INTEGER NOT NULL
) STRICT;
"#,
    "ALTER TABLE jobs ADD COLUMN piece_map TEXT;",
    "ALTER TABLE jobs ADD COLUMN files_verified TEXT;",
    "ALTER TABLE jobs ADD COLUMN max_size_from_setup INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE results ADD COLUMN link TEXT;",
    r#"
CREATE TABLE job_titles (
    job TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    span TEXT NOT NULL,
    release TEXT,
    played INTEGER NOT NULL DEFAULT 0 CHECK (played IN (0, 1)),
    linked_at INTEGER NOT NULL
) STRICT;
CREATE INDEX job_titles_by_title ON job_titles(title);
CREATE TABLE watched (
    video TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    position REAL NOT NULL CHECK (position >= 0),
    duration REAL CHECK (duration IS NULL OR duration > 0),
    release TEXT,
    updated_at INTEGER NOT NULL
) STRICT;
CREATE INDEX watched_by_title ON watched(title, updated_at);
CREATE TABLE library (
    title TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('film', 'series')),
    name TEXT NOT NULL,
    year INTEGER,
    rating REAL,
    saved_at INTEGER NOT NULL
) STRICT;
"#,
    r#"
CREATE TABLE devices (
    id TEXT PRIMARY KEY,
    token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    name TEXT NOT NULL,
    added_at INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
) STRICT;
"#,
    r#"
CREATE TABLE plays (
    job TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    watched_at INTEGER NOT NULL,
    by_hand INTEGER NOT NULL DEFAULT 0 CHECK (by_hand IN (0, 1)),
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL
) STRICT;
CREATE TABLE plays_folder (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL
) STRICT;
CREATE TABLE deletions (
    job TEXT NOT NULL,
    play TEXT NOT NULL,
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL,
    bytes INTEGER NOT NULL
) STRICT;
"#,
    "ALTER TABLE devices ADD COLUMN seen_from TEXT;",
    "ALTER TABLE jobs ADD COLUMN unlisted INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE jobs ADD COLUMN incognito TEXT;",
    r#"
CREATE TABLE users (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 64),
    password TEXT NOT NULL,              -- the Argon2id PHC string
    role TEXT NOT NULL CHECK (role IN ('admin', 'viewer')),
    added_at INTEGER NOT NULL,
    password_at INTEGER NOT NULL,
    must_change INTEGER NOT NULL DEFAULT 0 CHECK (must_change IN (0, 1)),
    seen_at INTEGER
) STRICT;
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    remember INTEGER NOT NULL CHECK (remember IN (0, 1)),
    agent TEXT,
    added_at INTEGER NOT NULL,
    seen_at INTEGER NOT NULL,
    seen_from TEXT
) STRICT;
CREATE INDEX sessions_by_user ON sessions(user);
"#,
    "DROP TABLE devices;",
    r#"
DROP TABLE watched;
CREATE TABLE watched (
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    video TEXT NOT NULL,
    title TEXT NOT NULL,
    position REAL NOT NULL CHECK (position >= 0),
    duration REAL CHECK (duration IS NULL OR duration > 0),
    release TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (user, video)
) STRICT;
CREATE INDEX watched_by_title ON watched(user, title, updated_at);
DROP TABLE library;
CREATE TABLE library (
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('film', 'series')),
    name TEXT NOT NULL,
    year INTEGER,
    rating REAL,
    saved_at INTEGER NOT NULL,
    PRIMARY KEY (user, title)
) STRICT;
CREATE TABLE job_users (
    job TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    first INTEGER NOT NULL CHECK (first IN (0, 1)),
    added_at INTEGER NOT NULL,
    PRIMARY KEY (job, user)
) STRICT;
CREATE INDEX job_users_by_user ON job_users(user);
INSERT INTO job_users (job, user, first, added_at)
    SELECT jobs.id, admin.id, 1, unixepoch() FROM jobs,
        (SELECT id FROM users WHERE role = 'admin' ORDER BY added_at, rowid LIMIT 1) AS admin;
"#,
    r#"
CREATE TABLE watch_time (
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    hour INTEGER NOT NULL,              -- Unix seconds at the start of the UTC hour
    video TEXT NOT NULL,                -- the VideoRef, a link play's infohash, or '' for incognito
    kind TEXT NOT NULL CHECK (kind IN ('title', 'link', 'incognito')),
    seconds REAL NOT NULL CHECK (seconds >= 0 AND seconds <= 3600),
    PRIMARY KEY (user, hour, video)
) STRICT;
CREATE INDEX watch_time_by_hour ON watch_time(hour);
"#,
    r#"
CREATE TABLE prowlarr_indexers (
    id INTEGER PRIMARY KEY AUTOINCREMENT, -- the id the app gives the entry, which Prowlarr keeps
    app TEXT NOT NULL CHECK (app IN ('radarr', 'sonarr')),
    prowlarr_id INTEGER NOT NULL CHECK (prowlarr_id > 0),
    source TEXT NOT NULL,               -- the search source, named once and kept through renames
    name TEXT NOT NULL,                 -- without Prowlarr's " (Prowlarr)"
    base_url TEXT NOT NULL,
    api_path TEXT NOT NULL,
    api_key TEXT,                       -- Prowlarr's own
    protocol TEXT NOT NULL CHECK (protocol IN ('torrent', 'usenet')),
    sent TEXT NOT NULL CHECK (json_valid(sent)), -- the entry as Prowlarr sent it, which the app answers with
    added_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (app, prowlarr_id)
) STRICT;
"#,
    "ALTER TABLE prowlarr_indexers ADD COLUMN privacy TEXT;",
    r#"
CREATE TABLE play_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('title', 'link')),
    video TEXT NOT NULL,                -- the VideoRef, or a link play's infohash
    name TEXT,                          -- filled at the flush, for search
    detail TEXT,
    screen TEXT,
    started_at INTEGER NOT NULL,
    seen_at INTEGER NOT NULL,
    watched REAL NOT NULL CHECK (watched >= 0),
    position REAL NOT NULL CHECK (position >= 0),
    duration REAL,
    stalls INTEGER NOT NULL DEFAULT 0,
    ended TEXT NOT NULL CHECK (ended IN ('open', 'stopped', 'finished', 'failed')),
    why TEXT CHECK ((ended = 'failed') = (why IS NOT NULL))
) STRICT;
CREATE INDEX play_log_by_start ON play_log(started_at DESC, id DESC);
CREATE TABLE wrong_passwords (
    user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    address TEXT NOT NULL,
    hour INTEGER NOT NULL,              -- Unix seconds at the start of the UTC hour
    tries INTEGER NOT NULL CHECK (tries > 0),
    first_at INTEGER NOT NULL,
    last_at INTEGER NOT NULL,
    got_in_at INTEGER,
    PRIMARY KEY (user, address, hour)
) STRICT;
CREATE TABLE dismissed_alerts (
    user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    at INTEGER NOT NULL
) STRICT;
"#,
    r#"
CREATE TABLE keyframes (
    job TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    file INTEGER NOT NULL,
    stream INTEGER NOT NULL,
    size INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    times BLOB NOT NULL,
    PRIMARY KEY (job, file)
) STRICT;
"#,
];

/// How long a statement waits for another connection's lock before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The engine's database file, checked and migrated to this version's schema. The store, the
/// shelf and the accounts each open their own connection to it, so none can reach it unmigrated.
#[derive(Clone)]
pub struct Db {
    path: PathBuf,
}

/// Opens the database at `path`, making it if it is not there, checks one that was, and migrates
/// it. Before migrating, it keeps the old database as `state.v{N}.bak`.
pub fn connect(path: &Path) -> Result<Db, Error> {
    connect_with(path, MIGRATIONS)
}

pub(super) fn connect_with(path: &Path, migrations: &[&str]) -> Result<Db, Error> {
    let existed = path.exists();
    let db = Db { path: path.to_path_buf() };
    let conn = Connection::open(path).map_err(|e| corrupt(path, &e.to_string()))?;
    // Set before the first statement: switching to WAL and checking the file wait on other
    // connections like everything else.
    conn.busy_timeout(BUSY_TIMEOUT).map_err(|e| db.fail(e))?;
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0)).map_err(|e| db.fail(e))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(corrupt(path, &format!("SQLite could not switch to WAL mode and is in {mode} mode")));
    }
    db.configure(&conn)?;
    if existed {
        let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(|e| db.fail(e))?;
        if check != "ok" {
            return Err(corrupt(path, &check));
        }
    }
    db.migrate(&conn, migrations)?;
    Ok(db)
}

impl Db {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A new connection, set up like every other.
    pub fn open(&self) -> Result<Connection, Error> {
        let conn = Connection::open(&self.path).map_err(|e| self.fail(e))?;
        self.configure(&conn)?;
        Ok(conn)
    }

    pub fn fail(&self, e: rusqlite::Error) -> Error {
        sql_error(&self.path, e)
    }

    fn configure(&self, conn: &Connection) -> Result<(), Error> {
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;").map_err(|e| self.fail(e))?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(|e| self.fail(e))
    }

    fn migrate(&self, conn: &Connection, migrations: &[&str]) -> Result<(), Error> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| self.fail(e))?;
        let version = usize::try_from(version)
            .map_err(|_| corrupt(&self.path, &format!("schema version {version} is not valid")))?;
        if version > migrations.len() {
            if !serves(conn, migrations).map_err(|e| self.fail(e))? {
                return Err(newer(&self.path, version, migrations.len()));
            }
            log(&format!(
                "a newer torrential added to the state database (schema version {version}), which this version can still use"
            ));
            return Ok(());
        }
        if version == migrations.len() {
            return Ok(());
        }
        if version > 0 {
            let backup = self.path.with_extension(format!("v{version}.bak"));
            let _ = std::fs::remove_file(&backup);
            conn.execute("VACUUM INTO ?1", [backup.to_string_lossy()])
                .map_err(|e| migration_failed(&self.path, &format!("backup before migrating failed: {e}")))?;
        }
        let tx = conn.unchecked_transaction().map_err(|e| self.fail(e))?;
        for migration in &migrations[version..] {
            tx.execute_batch(migration).map_err(|e| migration_failed(&self.path, &format!("migration failed: {e}")))?;
        }
        tx.pragma_update(None, "user_version", migrations.len() as i64).map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))
    }
}

/// Whether the database a newer version migrated still has all that `migrations` make, and asks
/// nothing of a version that knows only those: tables, columns and plain indexes may be new.
fn serves(conn: &Connection, migrations: &[&str]) -> rusqlite::Result<bool> {
    let known = Connection::open_in_memory()?;
    for migration in migrations {
        known.execute_batch(migration)?;
    }
    let (known, found) = (Schema::read(&known)?, Schema::read(conn)?);
    let kept = known.objects.iter().all(|(name, object)| {
        found.objects.get(name).is_some_and(|now| {
            now.kind == object.kind
                && match object.kind.as_str() {
                    "table" => only_inserted(&object.sql, &now.sql),
                    _ => now.sql == object.sql,
                }
        })
    });
    let known_table = |table: &String| known.objects.contains_key(table);
    let asks = |(name, now): (&String, &Object)| {
        !known.objects.contains_key(name)
            && known_table(&now.table)
            && (now.kind == "trigger" || !now.sql.starts_with("CREATE INDEX"))
    };
    let filled = |column: &Column| known.columns.contains(column) || !column.required || !known_table(&column.table);
    let lets_go = |hold: &(String, String)| known.holds.contains(hold) || !known_table(&hold.1);
    Ok(kept
        && !found.objects.iter().any(asks)
        && known.columns.is_subset(&found.columns)
        && found.columns.iter().all(filled)
        && found.holds.iter().all(lets_go))
}

/// Whether `now` is `before` with text put in at one place, as `ADD COLUMN` does.
fn only_inserted(before: &str, now: &str) -> bool {
    let same =
        |a: &mut dyn Iterator<Item = u8>, b: &mut dyn Iterator<Item = u8>| a.zip(b).take_while(|(a, b)| a == b).count();
    let start = same(&mut before.bytes(), &mut now.bytes());
    let end = same(&mut before.bytes().rev(), &mut now.bytes().rev());
    now.len() >= before.len() && start + end >= before.len()
}

struct Object {
    kind: String,
    table: String,
    /// Empty for the index of a `UNIQUE` or a `PRIMARY KEY`.
    sql: String,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Column {
    table: String,
    name: String,
    kind: String,
    key: i64,
    default: Option<String>,
    /// An insert that does not name it fails.
    required: bool,
}

struct Schema {
    objects: BTreeMap<String, Object>,
    columns: BTreeSet<Column>,
    /// Each table whose rows keep those of another from being deleted, with that other.
    holds: BTreeSet<(String, String)>,
}

impl Schema {
    fn read(conn: &Connection) -> rusqlite::Result<Schema> {
        let objects = conn
            .prepare("SELECT name, type, tbl_name, coalesce(sql, '') FROM sqlite_schema")?
            .query_map([], |r| Ok((r.get(0)?, Object { kind: r.get(1)?, table: r.get(2)?, sql: r.get(3)? })))?
            .collect::<Result<_, _>>()?;
        let columns = conn
            .prepare(
                "SELECT t.name, c.name, c.type, c.pk, c.dflt_value, c.\"notnull\" AND c.dflt_value IS NULL
                 FROM sqlite_schema t, pragma_table_info(t.name) c WHERE t.type = 'table'",
            )?
            .query_map([], |r| {
                Ok(Column {
                    table: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    key: r.get(3)?,
                    default: r.get(4)?,
                    required: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let holds = conn
            .prepare(
                "SELECT t.name, f.\"table\" FROM sqlite_schema t, pragma_foreign_key_list(t.name) f
                 WHERE t.type = 'table' AND f.on_delete NOT IN ('CASCADE', 'SET NULL')",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(Schema { objects, columns, holds })
    }
}

pub fn sql_error(path: &Path, e: rusqlite::Error) -> Error {
    use rusqlite::ErrorCode as Sql;
    let sql = e.sqlite_error_code();
    match sql {
        Some(Sql::DatabaseCorrupt | Sql::NotADatabase) => corrupt(path, &e.to_string()),
        Some(Sql::DiskFull) => {
            metrics::state_error(StateErrorKind::DiskFull);
            Error::new(ErrorCode::StorageError, format!("the disk containing {} is full", path.display()))
                .with_hint("free some space on that disk")
        }
        Some(Sql::DatabaseBusy | Sql::DatabaseLocked) => {
            metrics::state_error(StateErrorKind::Busy);
            Error::new(ErrorCode::StateCorrupt, format!("{}: {e}", path.display()))
                .with_hint(format!("see {}", path.with_file_name("engine.log").display()))
        }
        Some(
            Sql::SystemIoFailure
            | Sql::CannotOpen
            | Sql::ReadOnly
            | Sql::PermissionDenied
            | Sql::FileLockingProtocolFailed,
        ) => {
            metrics::state_error(StateErrorKind::Io);
            Error::new(ErrorCode::StateCorrupt, format!("{}: {e}", path.display()))
                .with_hint(format!("see {}", path.with_file_name("engine.log").display()))
        }
        _ => {
            metrics::state_error(StateErrorKind::Corrupt);
            Error::new(ErrorCode::StateCorrupt, format!("{}: {e}", path.display()))
                .with_hint(format!("see {}", path.with_file_name("engine.log").display()))
        }
    }
}

pub fn corrupt(path: &Path, reason: &str) -> Error {
    metrics::state_error(StateErrorKind::Corrupt);
    Error::new(ErrorCode::StateCorrupt, format!("the state database {} is damaged: {reason}", path.display()))
        .with_hint(format!(
            "the state is never reset automatically; move {} aside to start fresh, or restore a backup",
            path.display()
        ))
}

fn migration_failed(path: &Path, reason: &str) -> Error {
    metrics::state_error(StateErrorKind::MigrationFailed);
    Error::new(ErrorCode::StateCorrupt, format!("the state database {} is damaged: {reason}", path.display()))
        .with_hint(format!(
            "the state is never reset automatically; move {} aside to start fresh, or restore a backup",
            path.display()
        ))
}

/// A newer torrential migrated the database past `known`. It kept the database it migrated from
/// as `state.v{known}.bak`, the state this version last wrote.
fn newer(path: &Path, version: usize, known: usize) -> Error {
    metrics::state_error(StateErrorKind::Corrupt);
    let backup = path.with_extension(format!("v{known}.bak"));
    let error = Error::new(
        ErrorCode::StateCorrupt,
        format!(
            "the state database {} is from a newer torrential (schema version {version}; this version reads up to {known})",
            path.display()
        ),
    );
    if backup.is_file() {
        error.with_hint(format!(
            "install the newer torrential again, or stop it and replace {} with {}, the state from before the update",
            path.display(),
            backup.display()
        ))
    } else {
        error.with_hint("install the newer torrential again")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_state_is_reported_never_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        std::fs::write(&path, b"this is not a database, but it is somebody's data").unwrap();
        let err = connect(&path).err().unwrap();
        assert_eq!(err.code, ErrorCode::StateCorrupt);
        assert_eq!(std::fs::read(&path).unwrap(), b"this is not a database, but it is somebody's data");
    }

    #[test]
    fn migrating_backs_up_the_old_database_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let db = connect(&path).unwrap();
        db.open().unwrap().execute("INSERT INTO tombstones (id, removed_at) VALUES ('a', 100)", []).unwrap();
        drop(connect_with(&path, &[MIGRATIONS, &["ALTER TABLE jobs ADD COLUMN note TEXT"]].concat()).unwrap());
        let shipped = MIGRATIONS.len() as i64;
        let version: i64 = db.open().unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, shipped + 1);
        let backup = Connection::open(dir.path().join(format!("state.v{shipped}.bak"))).unwrap();
        let rows: i64 = backup.query_row("SELECT count(*) FROM tombstones", [], |r| r.get(0)).unwrap();
        let backup_version: i64 = backup.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!((rows, backup_version), (1, shipped));
    }

    #[test]
    fn upgrading_adds_users_and_sessions_and_drops_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let users = MIGRATIONS.iter().position(|sql| sql.contains("CREATE TABLE users")).unwrap();
        let before = connect_with(&path, &MIGRATIONS[..users]).unwrap().open().unwrap();
        before
            .execute(
                "INSERT INTO devices (id, token_hash, name, added_at, seen_at) VALUES ('d', zeroblob(32), 'TV', 1, 1)",
                [],
            )
            .unwrap();
        drop(before);
        let conn = connect(&path).unwrap().open().unwrap();
        let devices: i64 =
            conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name = 'devices'", [], |r| r.get(0)).unwrap();
        assert_eq!(devices, 0);
        let add = |id: &str, name: &str| {
            conn.execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES (?1, ?2, '', 'admin', 1, 1)",
                [id, name],
            )
        };
        add("u", "maya").unwrap();
        assert!(add("v", "MAYA").is_err(), "names are unique without case");
        conn.execute(
            "INSERT INTO sessions (id, user, token_hash, remember, added_at, seen_at) VALUES ('s', 'u', zeroblob(32), 1, 1, 1)",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM users WHERE id = 'u'", []).unwrap();
        let sessions: i64 = conn.query_row("SELECT count(*) FROM sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(sessions, 0, "removing a user ends their sessions");
    }

    #[test]
    fn upgrading_empties_history_and_gives_the_jobs_to_the_oldest_admin() {
        let upgrade = |users: &str| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("state.db");
            let owners = MIGRATIONS.iter().position(|sql| sql.contains("CREATE TABLE job_users")).unwrap();
            let before = connect_with(&path, &MIGRATIONS[..owners]).unwrap().open().unwrap();
            before
                .execute_batch(&format!(
                    "{users}
                     INSERT INTO jobs (id, info_hash, dir, selection, max_size, intent, added_at)
                         VALUES ('j1', 'h1', x'', '[]', 0, 'running', 1), ('j2', 'h2', x'', '[]', 0, 'paused', 2);
                     INSERT INTO watched (video, title, position, updated_at) VALUES ('tt0063350', 'tt0063350', 60, 1);
                     INSERT INTO library (title, kind, name, saved_at) VALUES ('tt0063350', 'film', 'Night', 1);"
                ))
                .unwrap();
            drop(before);
            let conn = connect(&path).unwrap().open().unwrap();
            let count = |table: &str| -> i64 {
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
            };
            assert_eq!((count("watched"), count("library"), count("jobs")), (0, 0, 2));
            let mut owners = conn.prepare("SELECT job, user, first FROM job_users ORDER BY job").unwrap();
            owners
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<Vec<(String, String, i64)>, _>>()
                .unwrap()
        };
        let people = "INSERT INTO users (id, name, password, role, added_at, password_at) \
                      VALUES ('v', 'theo', '', 'viewer', 1, 1), ('b', 'bo', '', 'admin', 3, 3), ('a', 'ada', '', 'admin', 2, 2);";
        assert_eq!(upgrade(people), [("j1".into(), "a".into(), 1), ("j2".into(), "a".into(), 1)]);
        assert_eq!(upgrade(""), [], "with no admin, the jobs wait for the first");
    }

    #[test]
    fn upgrading_adds_watch_time_which_goes_with_its_person() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let tracked = MIGRATIONS.iter().position(|sql| sql.contains("CREATE TABLE watch_time")).unwrap();
        let before = connect_with(&path, &MIGRATIONS[..tracked]).unwrap().open().unwrap();
        before
            .execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('u', 'maya', '', 'viewer', 1, 1)",
                [],
            )
            .unwrap();
        drop(before);
        let conn = connect(&path).unwrap().open().unwrap();
        let add = |seconds: f64| {
            conn.execute(
                "INSERT OR REPLACE INTO watch_time (user, hour, video, kind, seconds) VALUES ('u', 3600, '', 'incognito', ?1)",
                [seconds],
            )
        };
        assert!(add(3601.0).is_err(), "an hour holds 3600 seconds at most");
        add(3600.0).unwrap();
        conn.execute("DELETE FROM users WHERE id = 'u'", []).unwrap();
        let rows: i64 = conn.query_row("SELECT count(*) FROM watch_time", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "removing a person removes their watch time");
    }

    #[test]
    fn upgrading_adds_play_log_wrong_passwords_and_dismissed_alerts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let starts = MIGRATIONS.iter().position(|sql| sql.contains("CREATE TABLE play_log")).unwrap();
        let before = connect_with(&path, &MIGRATIONS[..starts]).unwrap().open().unwrap();
        before
            .execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('u', 'maya', '', 'viewer', 1, 1)",
                [],
            )
            .unwrap();
        drop(before);
        let conn = connect(&path).unwrap().open().unwrap();
        for table in ["play_log", "wrong_passwords", "dismissed_alerts"] {
            let found: i64 =
                conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name = ?1", [table], |r| r.get(0)).unwrap();
            assert_eq!(found, 1, "the upgrade adds {table}");
        }
        let open = "INSERT INTO play_log (user, kind, video, started_at, seen_at, watched, position, ended) \
                    VALUES ('u', 'title', 'tt0063350', 1, 1, 0, 0, 'open')";
        conn.execute(open, []).unwrap();
        conn.execute("DELETE FROM users WHERE id = 'u'", []).unwrap();
        let rows: i64 = conn.query_row("SELECT count(*) FROM play_log", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "removing a person removes their plays");
    }

    #[test]
    fn a_version_goes_on_with_a_database_a_newer_one_only_added_to() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let add = "CREATE TABLE notes (
                       job TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                       note TEXT NOT NULL  -- what a person wrote; kept as it is
                   ) STRICT;
                   ALTER TABLE jobs ADD COLUMN seen INTEGER NOT NULL DEFAULT 0;";
        let newer = [MIGRATIONS, &[add]].concat();
        drop(connect(&path).unwrap());
        let conn = connect_with(&path, &newer).unwrap().open().unwrap();
        let job = "INSERT INTO jobs (id, info_hash, dir, selection, max_size, intent, added_at) \
                   VALUES (?1, ?1, x'', '[]', 0, 'running', 1)";
        conn.execute(job, ["a"]).unwrap();
        conn.execute("INSERT INTO notes VALUES ('a', 'hello')", []).unwrap();
        drop(conn);

        let conn = connect(&path).unwrap().open().unwrap();
        conn.execute(job, ["b"]).unwrap();
        conn.execute("DELETE FROM jobs WHERE id = 'a'", []).unwrap();
        drop(conn);

        let conn = connect_with(&path, &newer).unwrap().open().unwrap();
        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!((count("jobs"), count("notes")), (1, 0), "what the older version did is there");
        drop(conn);

        drop(connect_with(&path, &[&newer[..], &["DROP TABLE results"]].concat()).unwrap());
        for older in [MIGRATIONS, &newer[..]] {
            assert_eq!(connect_with(&path, older).err().unwrap().code, ErrorCode::StateCorrupt);
        }
    }

    #[test]
    fn a_database_serves_an_older_version_only_while_all_it_needs_is_there() {
        let serves_after = |migration: &str| {
            let conn = Connection::open_in_memory().unwrap();
            for sql in MIGRATIONS.iter().chain([&migration]) {
                conn.execute_batch(sql).unwrap();
            }
            serves(&conn, MIGRATIONS).unwrap()
        };
        for adds in [
            "",
            "ALTER TABLE jobs ADD COLUMN note TEXT",
            "ALTER TABLE users ADD COLUMN kid INTEGER NOT NULL DEFAULT 0 CHECK (kid IN (0, 1))",
            "CREATE INDEX jobs_by_name ON jobs(name)",
            "CREATE TABLE a (user TEXT NOT NULL UNIQUE REFERENCES users(id) ON DELETE SET NULL)",
        ] {
            assert!(serves_after(adds), "{adds}");
        }
        for changes in [
            "DROP TABLE results",
            "DROP INDEX watched_by_title",
            "ALTER TABLE jobs RENAME COLUMN name TO names",
            "ALTER TABLE jobs DROP COLUMN piece_map",
            "CREATE UNIQUE INDEX one_name ON jobs(name)",
            "CREATE TRIGGER t AFTER INSERT ON jobs BEGIN DELETE FROM results; END",
            "CREATE TABLE a (job TEXT REFERENCES jobs(id))",
            "ALTER TABLE jobs ADD COLUMN owner TEXT REFERENCES users(id)",
            "DROP TABLE tombstones; CREATE TABLE tombstones (id TEXT PRIMARY KEY, removed_at TEXT NOT NULL) STRICT",
        ] {
            assert!(!serves_after(changes), "{changes}");
        }
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        drop(connect(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE results; PRAGMA user_version = 99").unwrap();
        drop(conn);
        let known = MIGRATIONS.len();
        let err = connect(&path).err().unwrap();
        assert_eq!(err.code, ErrorCode::StateCorrupt);
        assert_eq!(
            err.message,
            format!(
                "the state database {} is from a newer torrential (schema version 99; this version reads up to {known})",
                path.display()
            )
        );
        assert_eq!(err.hint.as_deref(), Some("install the newer torrential again"));

        let backup = dir.path().join(format!("state.v{known}.bak"));
        std::fs::write(&backup, b"the state before the update").unwrap();
        let err = connect(&path).err().unwrap();
        assert_eq!(
            err.hint,
            Some(format!(
                "install the newer torrential again, or stop it and replace {} with {}, the state from before the update",
                path.display(),
                backup.display()
            ))
        );
    }
}
