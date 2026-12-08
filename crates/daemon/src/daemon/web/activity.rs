//! `GET /api/admin/activity?person=&range=7d|30d|90d|year&offset=<minutes>&before=&limit=`: each
//! person's figures for the admin page's People table, and its Last activity. The range is the
//! Watching section's, in the browser's days.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;
use torrential_core::watching::finished;
use torrential_core::{Error, VideoRef};

use super::super::accounts::{User, UserId, screen};
use super::super::ctx::Ctx;
use super::super::history::{Did, Done};
use super::super::http::Request;
use super::watch_time::Span;
use super::{number, users, value};

const DAY: i64 = 86_400;
/// Days of watch time each person's trend reads, today last.
const TREND_DAYS: i64 = 14;
const LIMIT: usize = 50;
const MOST: usize = 200;

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Activity {
    /// False with `telemetry.watch_time: false` in config.yaml, which leaves every `hours` at 0.
    watch_time: bool,
    /// Everyone, in the order they were added.
    people: Vec<Person>,
    /// With no `person`, each person's latest, newest first. With one, what they did in the range,
    /// newest first, from `before`.
    rows: Vec<Row>,
    /// One person did more before the last row: ask again with `before` its `at`.
    more: bool,
}

/// A person's figures. Their role, sign-ins and IPs are on `GET /api/admin/users`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityPerson"))]
pub(super) struct Person {
    name: String,
    /// Hours watched in the range.
    hours: f64,
    /// Films and episodes last left in their credits in the range.
    finished: u32,
    /// Hours watched each of the last 14 days, oldest first, today last.
    days: Vec<f64>,
    /// Hours watched yesterday up to this time of day.
    yesterday_so_far: f64,
    /// The screens their open sessions are on, A to Z.
    screens: Vec<String>,
    /// Unix seconds of their newest row.
    last: i64,
}

#[derive(Serialize, PartialEq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityRow"))]
pub(super) struct Row {
    /// Unix seconds.
    at: i64,
    /// Whose.
    name: String,
    kind: Kind,
    what: String,
    /// The screen, where the row records one.
    #[serde(rename = "where")]
    place: Option<String>,
    ip: Option<String>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityKind"))]
pub(super) enum Kind {
    Play,
    Download,
    Library,
    SignIn,
    Account,
}

pub(super) async fn activity(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let now = torrential_core::time::now();
    let span = Span::parse(request, now)?;
    let picked = request.param("person").map(|name| users::named(ctx, &name)).transpose()?;
    let before = number::<i64>(request, "before")?.unwrap_or(i64::MAX);
    let limit = number::<usize>(request, "limit")?.unwrap_or(LIMIT).clamp(1, MOST);
    let users: Vec<User> = ctx.accounts.users(now)?.into_iter().map(|(user, _)| user).collect();
    let latest = ctx.history.newest()?;
    let last: HashMap<&UserId, i64> = latest.iter().map(|done| (&done.user, done.at)).collect();
    let people = people(ctx, &users, &last, &span, now)?;
    let (done, more) = match picked {
        None => (latest, false),
        Some(user) => ctx.history.page(&user.id, span.start(), before, limit)?,
    };
    let names = ctx.titles.names(done.iter().filter_map(|done| watched(&done.did)).collect()).await;
    let whose: HashMap<&UserId, &str> = users.iter().map(|user| (&user.id, user.name.as_str())).collect();
    let rows = done.into_iter().filter_map(|done| row(done, &whose, &names)).collect();
    value(Activity { watch_time: ctx.titles.watch_time.on(), people, rows, more })
}

/// Everyone's figures, in the order of `users`.
fn people(
    ctx: &Ctx,
    users: &[User],
    last: &HashMap<&UserId, i64>,
    span: &Span,
    now: i64,
) -> Result<Vec<Person>, Error> {
    let place: HashMap<&UserId, usize> = users.iter().enumerate().map(|(i, user)| (&user.id, i)).collect();
    let first = span.today() - TREND_DAYS + 1;
    let mut hours = vec![0.0; users.len()];
    let mut trend = vec![vec![0.0; TREND_DAYS as usize]; users.len()];
    let mut yesterday = vec![0.0; users.len()];
    let watch_time = &ctx.titles.watch_time;
    if watch_time.on() {
        for row in watch_time.rows(span.start().min(span.utc(first)), span.end())? {
            let Some(&i) = place.get(&row.user) else { continue };
            let (day, watched) = (span.day(row.hour), row.seconds / 3600.0);
            if row.hour >= span.start() {
                hours[i] += watched;
            }
            if let Some(cell) = usize::try_from(day - first).ok().and_then(|d| trend[i].get_mut(d)) {
                *cell += watched;
            }
            if day == span.today() - 1 && row.hour < now - DAY {
                yesterday[i] += watched;
            }
        }
    }
    let finished = ctx.history.finished(span.start(), span.end())?;
    let mut screens = ctx.accounts.screens(now)?;
    Ok(users
        .iter()
        .enumerate()
        .map(|(i, user)| Person {
            name: user.name.clone(),
            hours: hours[i],
            finished: finished.get(&user.id).copied().unwrap_or(0),
            days: std::mem::take(&mut trend[i]),
            yesterday_so_far: yesterday[i],
            screens: screens.remove(&user.id).unwrap_or_default().into_iter().collect(),
            last: last.get(&user.id).copied().unwrap_or(user.added_at),
        })
        .collect())
}

/// The film or episode `did` played, if it played one.
fn watched(did: &Did) -> Option<VideoRef> {
    match did {
        Did::Watched { video, .. } => video.parse().ok(),
        _ => None,
    }
}

/// `done` as Last activity shows it, its video named from `names`, unless its person is gone.
fn row(done: Done, whose: &HashMap<&UserId, &str>, names: &HashMap<VideoRef, String>) -> Option<Row> {
    let name = (*whose.get(&done.user)?).to_string();
    let (mut place, mut ip) = (None, None);
    let (kind, what) = match &done.did {
        Did::Watched { video, position, duration } => {
            let named = watched(&done.did).and_then(|video| names.get(&video)).unwrap_or(video);
            let what = match duration {
                _ if finished(*position, *duration) => format!("Finished {named}"),
                Some(duration) if *duration > 0.0 => {
                    format!("Stopped {named} at {}%", (position * 100.0 / duration).floor() as i64)
                }
                _ => format!("Stopped {named}"),
            };
            (Kind::Play, what)
        }
        Did::Started { name, error: None } => (Kind::Download, format!("Started {name}")),
        Did::Started { name, error: Some(error) } => (Kind::Download, format!("{name} failed: {error}")),
        Did::Saved { name } => (Kind::Library, format!("Saved {name}")),
        Did::SignedIn { agent, ip: from } => {
            (place, ip) = (agent.as_deref().and_then(screen), from.clone());
            (Kind::SignIn, "Signed in".to_string())
        }
        Did::Added { signed_in: true } => (Kind::Account, "Added".to_string()),
        Did::Added { signed_in: false } => (Kind::Account, "Added, never signed in".to_string()),
    };
    Some(Row { at: done.at, name, kind, what, place, ip })
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};

    use super::*;
    use crate::daemon::history::History;

    const NOW: i64 = 1_765_000_000;

    /// The engine's database, written through the connection and read through the history.
    fn db() -> (Connection, History, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        (db.open().unwrap(), History::open(&db).unwrap(), dir)
    }

    fn add(conn: &Connection, id: &str, at: i64, seen: Option<i64>) {
        let sql = "INSERT INTO users (id, name, password, role, added_at, password_at, seen_at) \
                   VALUES (?1, ?1, '', 'viewer', ?2, ?2, ?3)";
        conn.execute(sql, params![id, at, seen]).unwrap();
    }

    fn play(conn: &Connection, user: &str, video: &str, position: f64, at: i64) {
        let sql = "INSERT INTO watched (user, video, title, position, duration, updated_at) \
                   VALUES (?1, ?2, substr(?2, 1, 9), ?3, 1000, ?4)";
        conn.execute(sql, params![user, video, position, at]).unwrap();
    }

    fn shown(done: Vec<Done>) -> Vec<Row> {
        let (ada, bea) = (UserId::from("ada"), UserId::from("bea"));
        let whose = HashMap::from([(&ada, "Ada"), (&bea, "Bea")]);
        let names = HashMap::from([("tt0903747:1:2".parse().unwrap(), "Breaking Bad S01E02".to_string())]);
        done.into_iter().filter_map(|done| row(done, &whose, &names)).collect()
    }

    /// The times of a page of Ada's rows, and whether more follow.
    fn times(history: &History, before: i64, limit: usize) -> (Vec<i64>, bool) {
        let (done, more) = history.page(&UserId::from("ada"), 0, before, limit).unwrap();
        (done.iter().map(|done| done.at).collect(), more)
    }

    #[test]
    fn one_persons_rows_merge_every_source_newest_first() {
        let (conn, history, _dir) = db();
        add(&conn, "ada", NOW - 500, Some(NOW));
        conn.execute("INSERT INTO jobs (id, info_hash, name, dir, selection, max_size, intent, error, added_at) VALUES ('a1', 'a1', 'Night.1080p', x'', 'all', 0, 'failed', 'the plays folder is full', 0)", []).unwrap();
        conn.execute("INSERT INTO job_users VALUES ('a1', 'ada', 1, ?1)", [NOW - 300]).unwrap();
        conn.execute(
            "INSERT INTO library (user, title, kind, name, saved_at) VALUES ('ada', 'tt0063350', 'film', 'Night', ?1)",
            [NOW - 200],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, user, token_hash, remember, agent, added_at, seen_at, seen_from) VALUES \
             ('s', 'ada', zeroblob(32), 1, 'mozilla/5.0 (windows nt 10.0) gecko/20100101 firefox/133.0', ?1, ?1, '192.168.1.5')",
            [NOW - 400],
        )
        .unwrap();
        play(&conn, "ada", "tt0063350", 990.0, NOW - 100);
        play(&conn, "ada", "tt0903747:1:2", 840.0, NOW - 50);
        let (done, more) = history.page(&UserId::from("ada"), 0, i64::MAX, 50).unwrap();
        let rows = shown(done);
        let what: Vec<(Kind, &str)> = rows.iter().map(|row| (row.kind, row.what.as_str())).collect();
        assert_eq!(
            what,
            [
                (Kind::Play, "Stopped Breaking Bad S01E02 at 84%"),
                (Kind::Play, "Finished tt0063350"),
                (Kind::Library, "Saved Night"),
                (Kind::Download, "Night.1080p failed: the plays folder is full"),
                (Kind::SignIn, "Signed in"),
                (Kind::Account, "Added"),
            ]
        );
        assert_eq!(
            (rows[4].place.as_deref(), rows[4].ip.as_deref()),
            (Some("Firefox on Windows"), Some("192.168.1.5"))
        );
        assert!(!more);
    }

    #[test]
    fn everyone_gives_each_persons_newest_row() {
        let (conn, history, _dir) = db();
        add(&conn, "ada", NOW - 900, Some(NOW));
        add(&conn, "bea", NOW - 800, None);
        play(&conn, "ada", "tt0063350", 10.0, NOW - 700);
        play(&conn, "ada", "tt0903747", 20.0, NOW - 600);
        let rows: Vec<(i64, String, String)> =
            shown(history.newest().unwrap()).into_iter().map(|row| (row.at, row.name, row.what)).collect();
        assert_eq!(
            rows,
            [
                (NOW - 600, "Ada".into(), "Stopped tt0903747 at 2%".into()),
                (NOW - 800, "Bea".into(), "Added, never signed in".into())
            ]
        );
    }

    #[test]
    fn a_page_ends_after_the_last_rows_second_and_the_next_starts_before_it() {
        let (conn, history, _dir) = db();
        add(&conn, "ada", NOW - 900, Some(NOW));
        for (video, at) in [("tt0000001", 100), ("tt0000002", 90), ("tt0000003", 90), ("tt0000004", 80)] {
            play(&conn, "ada", video, 0.0, NOW - at);
        }
        assert_eq!(times(&history, i64::MAX, 2), (vec![NOW - 80, NOW - 90, NOW - 90], true));
        assert_eq!(times(&history, NOW - 90, 2), (vec![NOW - 100, NOW - 900], false));
    }

    #[test]
    fn finished_counts_each_persons_videos_left_in_their_credits() {
        let (conn, history, _dir) = db();
        add(&conn, "ada", NOW - 900, Some(NOW));
        add(&conn, "bea", NOW - 900, Some(NOW));
        play(&conn, "ada", "tt0063350", 990.0, NOW - 100);
        play(&conn, "ada", "tt0903747:1:1", 975.0, NOW - 100);
        play(&conn, "ada", "tt0903747:1:2", 960.0, NOW - 100);
        play(&conn, "bea", "tt0063350", 999.0, NOW - 2000);
        assert_eq!(history.finished(NOW - 1000, NOW).unwrap(), HashMap::from([(UserId::from("ada"), 2)]));
    }
}
