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
use super::super::titles::watch_time::Total;
use super::watch_time::{DAY, Span};
use super::{number, users, value};

/// Days of watch time each person's trend reads, today last.
const TREND_DAYS: i64 = 14;
/// One person's rows a page holds, unless `limit` says.
const PAGE_ROWS: usize = 50;
/// The most rows `limit` can ask for.
const MOST_PAGE_ROWS: usize = 200;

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
    /// None yet: no row records an address.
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
    let limit = number::<usize>(request, "limit")?.unwrap_or(PAGE_ROWS).clamp(1, MOST_PAGE_ROWS);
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
    let watch_time = &ctx.titles.watch_time;
    let totals = match watch_time.on() {
        true => watch_time.totals(span.start().min(span.utc(span.today() - TREND_DAYS + 1)), span.end())?,
        false => Vec::new(),
    };
    let mut times = times(span, &totals, now);
    let finished = ctx.history.finished(span.start(), span.end())?;
    let mut screens = ctx.accounts.screens(now)?;
    Ok(users
        .iter()
        .map(|user| {
            let time = times.remove(&user.id).unwrap_or_else(Time::none);
            Person {
                name: user.name.clone(),
                hours: time.hours,
                finished: finished.get(&user.id).copied().unwrap_or(0),
                days: time.days,
                yesterday_so_far: time.yesterday_so_far,
                screens: screens.remove(&user.id).unwrap_or_default().into_iter().collect(),
                last: last.get(&user.id).copied().unwrap_or(user.added_at),
            }
        })
        .collect())
}

/// One person's watch time, in hours.
#[derive(Debug, PartialEq)]
struct Time {
    /// In the range.
    hours: f64,
    /// Each of the trend's days, today last.
    days: Vec<f64>,
    /// Yesterday up to this time of day.
    yesterday_so_far: f64,
}

impl Time {
    fn none() -> Self {
        Time { hours: 0.0, days: vec![0.0; TREND_DAYS as usize], yesterday_so_far: 0.0 }
    }
}

/// Each person's [`Time`] from `totals`, their seconds by the hour, at `now`.
fn times<'a>(span: &Span, totals: &'a [Total], now: i64) -> HashMap<&'a UserId, Time> {
    let first = span.today() - TREND_DAYS + 1;
    let mut times: HashMap<&UserId, Time> = HashMap::new();
    for total in totals {
        let time = times.entry(&total.user).or_insert_with(Time::none);
        let (day, hours) = (span.day(total.hour), total.seconds / 3600.0);
        if total.hour >= span.start() {
            time.hours += hours;
        }
        if let Some(cell) = usize::try_from(day - first).ok().and_then(|d| time.days.get_mut(d)) {
            *cell += hours;
        }
        if day == span.today() - 1 && total.hour < now - DAY {
            time.yesterday_so_far += hours;
        }
    }
    times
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
    let mut place = None;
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
        Did::SignedIn { agent } => {
            place = agent.as_deref().and_then(screen);
            (Kind::SignIn, "Signed in".to_string())
        }
        Did::Added { signed_in: true } => (Kind::Account, "Added".to_string()),
        Did::Added { signed_in: false } => (Kind::Account, "Added, never signed in".to_string()),
    };
    Some(Row { at: done.at, name, kind, what, place, ip: None })
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};
    use torrential_core::ErrorCode;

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
    fn page_times(history: &History, before: i64, limit: usize) -> (Vec<i64>, bool) {
        let (done, more) = history.page(&UserId::from("ada"), 0, before, limit).unwrap();
        (done.iter().map(|done| done.at).collect(), more)
    }

    #[test]
    fn one_persons_rows_merge_every_source_newest_first() {
        let (conn, history, _dir) = db();
        add(&conn, "ada", NOW - 500, Some(NOW));
        let job = "INSERT INTO jobs (id, info_hash, name, dir, selection, max_size, intent, error, added_at) \
                   VALUES (?1, ?1, ?2, x'', 'all', 0, 'failed', ?3, ?4)";
        // As the store writes a failure: the whole error, as JSON.
        let full = serde_json::to_string(
            &Error::new(ErrorCode::DiskFull, "the plays folder is full").with_hint("free some space"),
        )
        .unwrap();
        conn.execute(job, params!["a1", "Night.1080p", full, NOW - 300]).unwrap();
        // Handed to Ada long after it was added, so not hers to have started.
        conn.execute(job, params!["a2", "Handed.Over", full, NOW - 9000]).unwrap();
        conn.execute("INSERT INTO job_users VALUES ('a1', 'ada', 1, ?1)", [NOW - 240]).unwrap();
        conn.execute("INSERT INTO job_users VALUES ('a2', 'ada', 1, ?1)", [NOW - 150]).unwrap();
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
        assert_eq!((rows[4].place.as_deref(), rows[4].ip.as_deref()), (Some("Firefox on Windows"), None));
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
        assert_eq!(page_times(&history, i64::MAX, 2), (vec![NOW - 80, NOW - 90, NOW - 90], true));
        assert_eq!(page_times(&history, NOW - 90, 2), (vec![NOW - 100, NOW - 900], false));
    }

    #[test]
    fn the_trend_reads_14_days_and_yesterday_up_to_this_time() {
        let span = Span::new(Some("7d"), 0, NOW).unwrap();
        let at = |days_ago: i64, hour: i64| Total {
            user: UserId::from("ada"),
            hour: span.utc(span.today() - days_ago) + hour * 3600,
            seconds: 1800.0,
        };
        // NOW is 5:46 am UTC, so yesterday so far ends at 5:46 am yesterday.
        let totals = [at(14, 23), at(13, 0), at(1, 1), at(1, 10), at(0, 0)];
        let mut days = vec![0.0; 14];
        days[0] = 0.5;
        days[12] = 1.0;
        days[13] = 0.5;
        assert_eq!(
            times(&span, &totals, NOW).remove(&UserId::from("ada")),
            Some(Time { hours: 1.5, days, yesterday_so_far: 0.5 })
        );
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
