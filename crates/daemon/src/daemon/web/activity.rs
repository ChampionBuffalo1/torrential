//! `GET /api/admin/activity?person=&range=7d|30d|90d|year&offset=<minutes>&before=&limit=`: each
//! person's figures for the admin page's People table, and its Last activity. Days are the
//! browser's, `offset` minutes east of UTC.

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use torrential_core::title::title_name;
use torrential_core::{Error, ErrorCode, TitleCard, TitleId, VideoRef};

use super::super::accounts::{Role, User, UserId};
use super::super::ctx::Ctx;
use super::super::http::Request;
use super::{number, value};

const DAY: i64 = 86_400;
/// Days of watch time each person's trend reads, today last.
const TREND_DAYS: i64 = 14;
const LIMIT: usize = 50;
const MOST: usize = 200;
/// A video last left this far into it counts as finished, as on the Watching cards.
const FINISHED: f64 = 0.95;
/// A session still open, as `Accounts` counts them.
const OPEN: &str = "CASE remember WHEN 1 THEN added_at + 400 * 86400 ELSE seen_at + 12 * 3600 END > ?1";
/// Everything Last activity lists, one row each: when, whose, which kind (the order same-second
/// rows show in), and what the kind needs.
const DONE: &str = "WITH done (at, user, kind, a, b, position, duration) AS ( \
    SELECT updated_at, user, 0, video, NULL, position, duration FROM watched \
    UNION ALL SELECT job_users.added_at, job_users.user, 1, coalesce(jobs.name, jobs.id), jobs.error, NULL, NULL \
        FROM job_users JOIN jobs ON jobs.id = job_users.job WHERE job_users.first = 1 AND jobs.incognito IS NULL \
    UNION ALL SELECT saved_at, user, 2, name, NULL, NULL, NULL FROM library \
    UNION ALL SELECT added_at, user, 3, agent, seen_from, NULL, NULL FROM sessions \
    UNION ALL SELECT added_at, id, 4, NULL, iif(seen_at IS NULL, NULL, ''), NULL, NULL FROM users)";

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

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityPerson"))]
pub(super) struct Person {
    name: String,
    role: Role,
    /// Hours watched in the range.
    hours: f64,
    /// Films and episodes last left within 5% of their end in the range.
    finished: u32,
    /// Hours watched each of the last 14 days, oldest first, today last.
    days: Vec<f64>,
    /// Hours watched yesterday up to this time of day.
    yesterday_so_far: f64,
    /// The browser and system of each open session, each once.
    screens: Vec<String>,
    /// The addresses their open sessions were last seen from, each counted once.
    ips: u32,
    /// Unix seconds of their newest row.
    last: i64,
    signed_in: bool,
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
    /// The browser and system, where the row records one.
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

/// One row of `DONE`.
struct Done {
    at: i64,
    user: UserId,
    did: Did,
}

enum Did {
    Watched { video: String, position: f64, duration: Option<f64> },
    Started { name: String, error: Option<String> },
    Saved { name: String },
    SignedIn { agent: Option<String>, ip: Option<String> },
    Added { signed_in: bool },
}

/// The range as local days, and where the browser's days start.
#[derive(Clone, Copy)]
struct Days {
    now: i64,
    /// Seconds east of UTC.
    shift: i64,
    today: i64,
    /// The range's first day.
    first: i64,
}

impl Days {
    /// Unix seconds at the start of local `day`.
    fn utc(self, day: i64) -> i64 {
        day * DAY - self.shift
    }
}

pub(super) async fn activity(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let offset = number::<i64>(request, "offset")?.unwrap_or(0);
    if offset.abs() > 18 * 60 {
        return Err(Error::new(ErrorCode::Usage, format!("offset={offset} is not minutes from UTC")));
    }
    let span = match request.param("range").as_deref() {
        Some("7d") => 7,
        None | Some("30d") => 30,
        Some("90d") => 90,
        Some("year") => 365,
        Some(other) => return Err(Error::new(ErrorCode::Usage, format!("range={other} is not 7d, 30d, 90d or year"))),
    };
    let (now, shift) = (torrential_core::time::now(), offset * 60);
    let today = (now + shift).div_euclid(DAY);
    let days = Days { now, shift, today, first: today - span + 1 };
    let users: Vec<User> = ctx.accounts.users(now)?.into_iter().map(|(user, _)| user).collect();
    let picked = match request.param("person") {
        None => None,
        Some(name) => Some(users.iter().find(|user| user.name.eq_ignore_ascii_case(&name)).ok_or_else(|| {
            Error::new(ErrorCode::NotFound, format!("no one is named {name}"))
                .with_hint("the admin page lists everyone with an account")
        })?),
    };
    let before = number::<i64>(request, "before")?.unwrap_or(i64::MAX);
    let limit = number::<usize>(request, "limit")?.unwrap_or(LIMIT).clamp(1, MOST);
    let watching = ctx.titles.watch_time.on();
    if watching {
        ctx.titles.watch_time.flush()?;
    }
    let db = &ctx.db;
    let conn = db.open()?;
    let latest = newest(&conn).map_err(|e| db.fail(e))?;
    let people = people(&conn, &users, &latest, days, watching).map_err(|e| db.fail(e))?;
    let (done, more) = match picked {
        None => (latest, false),
        Some(user) => page(&conn, &user.id, days.utc(days.first), before, limit).map_err(|e| db.fail(e))?,
    };
    let titles = titles(ctx, &done).await;
    let names: HashMap<&UserId, &str> = users.iter().map(|user| (&user.id, user.name.as_str())).collect();
    let rows = done.into_iter().filter_map(|done| row(done, &names, &titles)).collect();
    value(Activity { watch_time: watching, people, rows, more })
}

fn done(r: &rusqlite::Row) -> rusqlite::Result<Done> {
    let did = match r.get::<_, i64>(2)? {
        0 => Did::Watched { video: r.get(3)?, position: r.get(5)?, duration: r.get(6)? },
        1 => Did::Started { name: r.get(3)?, error: r.get(4)? },
        2 => Did::Saved { name: r.get(3)? },
        3 => Did::SignedIn { agent: r.get(3)?, ip: r.get(4)? },
        _ => Did::Added { signed_in: r.get::<_, Option<String>>(4)?.is_some() },
    };
    Ok(Done { at: r.get(0)?, user: r.get(1)?, did })
}

/// Each person's newest row, newest first.
fn newest(conn: &Connection) -> rusqlite::Result<Vec<Done>> {
    let sql = format!(
        "{DONE} SELECT at, user, kind, a, b, position, duration FROM \
         (SELECT *, row_number() OVER (PARTITION BY user ORDER BY at DESC, kind) AS place FROM done) \
         WHERE place = 1 ORDER BY at DESC, kind"
    );
    let mut stmt = conn.prepare(&sql)?;
    stmt.query_map([], done)?.collect()
}

/// `user`'s rows from `from` to before `before`, newest first: `limit` of them, and any more in
/// the last one's second, so the next page can start before it. Then whether there are more.
fn page(conn: &Connection, user: &UserId, from: i64, before: i64, limit: usize) -> rusqlite::Result<(Vec<Done>, bool)> {
    let sql = format!(
        "{DONE} SELECT at, user, kind, a, b, position, duration FROM done \
         WHERE user = ?1 AND at >= ?2 AND at < ?3 ORDER BY at DESC, kind"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut page = Vec::new();
    for row in stmt.query_map(params![user, from, before], done)? {
        let row = row?;
        if page.len() >= limit && page.last().is_some_and(|last: &Done| last.at != row.at) {
            return Ok((page, true));
        }
        page.push(row);
    }
    Ok((page, false))
}

/// Everyone's figures, in the order of `users`.
fn people(
    conn: &Connection,
    users: &[User],
    latest: &[Done],
    days: Days,
    watching: bool,
) -> rusqlite::Result<Vec<Person>> {
    let place: HashMap<&UserId, usize> = users.iter().enumerate().map(|(i, user)| (&user.id, i)).collect();
    let mut hours = vec![0.0; users.len()];
    let mut trend = vec![vec![0.0; TREND_DAYS as usize]; users.len()];
    let mut yesterday = vec![0.0; users.len()];
    if watching {
        let from = days.utc(days.first.min(days.today - TREND_DAYS + 1));
        let mut stmt =
            conn.prepare("SELECT user, hour, sum(seconds) FROM watch_time WHERE hour >= ?1 GROUP BY user, hour")?;
        for row in stmt.query_map([from], |r| Ok((r.get::<_, UserId>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?)))? {
            let (user, hour, seconds) = row?;
            let Some(&i) = place.get(&user) else { continue };
            let (day, watched) = ((hour + days.shift).div_euclid(DAY), seconds / 3600.0);
            if day >= days.first {
                hours[i] += watched;
            }
            if let Some(cell) =
                usize::try_from(day - (days.today - TREND_DAYS + 1)).ok().and_then(|d| trend[i].get_mut(d))
            {
                *cell += watched;
            }
            if day == days.today - 1 && hour < days.now - DAY {
                yesterday[i] += watched;
            }
        }
    }
    let mut finished = vec![0; users.len()];
    let mut stmt = conn.prepare(
        "SELECT user, count(*) FROM watched WHERE updated_at >= ?1 AND position >= ?2 * duration GROUP BY user",
    )?;
    for row in stmt.query_map(params![days.utc(days.first), FINISHED], |r| Ok((r.get::<_, UserId>(0)?, r.get(1)?)))? {
        let (user, count) = row?;
        if let Some(&i) = place.get(&user) {
            finished[i] = count;
        }
    }
    let mut screens = vec![BTreeSet::new(); users.len()];
    let mut ips = vec![BTreeSet::new(); users.len()];
    let mut stmt = conn.prepare(&format!("SELECT user, agent, seen_from FROM sessions WHERE {OPEN}"))?;
    let open = stmt.query_map([days.now], |r| {
        Ok((r.get::<_, UserId>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
    })?;
    for row in open {
        let (user, agent, ip) = row?;
        let Some(&i) = place.get(&user) else { continue };
        screens[i].extend(agent.as_deref().and_then(screen));
        ips[i].extend(ip);
    }
    let last: HashMap<&UserId, i64> = latest.iter().map(|done| (&done.user, done.at)).collect();
    Ok(users
        .iter()
        .enumerate()
        .map(|(i, user)| Person {
            name: user.name.clone(),
            role: user.role,
            hours: hours[i],
            finished: finished[i],
            days: trend[i].clone(),
            yesterday_so_far: yesterday[i],
            screens: std::mem::take(&mut screens[i]).into_iter().collect(),
            ips: ips[i].len() as u32,
            last: last.get(&user.id).copied().unwrap_or(user.added_at),
            signed_in: user.seen_at.is_some(),
        })
        .collect())
}

/// The catalog's card of each title `done` played, from its cache past the deadline Home uses.
/// A title it cannot name is left out.
async fn titles(ctx: &Ctx, done: &[Done]) -> HashMap<TitleId, TitleCard> {
    let ids: BTreeSet<TitleId> = done
        .iter()
        .filter_map(|done| match &done.did {
            Did::Watched { video, .. } => video.parse::<VideoRef>().ok().map(|video| video.title),
            _ => None,
        })
        .collect();
    let catalog = &ctx.titles.catalog;
    let deadline = tokio::time::Instant::now() + ctx.titles.timing.home;
    let mut cards = HashMap::new();
    for id in ids {
        let details = match tokio::time::timeout_at(deadline, catalog.title(&id)).await {
            Ok(Ok(details)) => Some(details),
            _ => catalog.kept(&id).await,
        };
        if let Some(details) = details {
            cards.insert(id, details.card);
        }
    }
    cards
}

/// `done` as Last activity shows it, unless its person is gone.
fn row(done: Done, names: &HashMap<&UserId, &str>, titles: &HashMap<TitleId, TitleCard>) -> Option<Row> {
    let name = (*names.get(&done.user)?).to_string();
    let (mut place, mut ip) = (None, None);
    let (kind, what) = match done.did {
        Did::Watched { video, position, duration } => {
            let named = match video.parse::<VideoRef>() {
                Ok(parsed) => match (titles.get(&parsed.title), parsed.episode) {
                    (Some(card), episode) => title_name(card, episode),
                    (None, Some(episode)) => format!("{} {episode}", parsed.title),
                    (None, None) => parsed.title.to_string(),
                },
                Err(_) => video,
            };
            let what = match duration {
                Some(duration) if position >= FINISHED * duration => format!("Finished {named}"),
                Some(duration) => format!("Stopped {named} at {}%", (position * 100.0 / duration).floor() as i64),
                None => format!("Stopped {named}"),
            };
            (Kind::Play, what)
        }
        Did::Started { name, error: None } => (Kind::Download, format!("Started {name}")),
        Did::Started { name, error: Some(error) } => (Kind::Download, format!("{name} failed: {error}")),
        Did::Saved { name } => (Kind::Library, format!("Saved {name}")),
        Did::SignedIn { agent, ip: from } => {
            (place, ip) = (agent.as_deref().and_then(screen), from);
            (Kind::SignIn, "Signed in".to_string())
        }
        Did::Added { signed_in: true } => (Kind::Account, "Added".to_string()),
        Did::Added { signed_in: false } => (Kind::Account, "Added, never signed in".to_string()),
    };
    Some(Row { at: done.at, name, kind, what, place, ip })
}

/// A browser's user agent as its browser and system, as `Firefox on Windows`, or what of that it
/// names.
fn screen(agent: &str) -> Option<String> {
    const BROWSERS: [(&str, &str); 9] = [
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("SamsungBrowser", "Samsung Internet"),
        ("Firefox/", "Firefox"),
        ("FxiOS", "Firefox"),
        ("CriOS", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
        ("torrential/", "torrential"),
    ];
    const SYSTEMS: [(&str, &str); 10] = [
        ("Web0S", "webOS"),
        ("Tizen", "Tizen"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("CrOS", "ChromeOS"),
        ("Windows", "Windows"),
        ("Mac OS X", "macOS"),
        ("Macintosh", "macOS"),
        ("Linux", "Linux"),
    ];
    let find =
        |names: &[(&str, &'static str)]| names.iter().find(|(mark, _)| agent.contains(mark)).map(|(_, name)| *name);
    match (find(&BROWSERS), find(&SYSTEMS)) {
        (Some(browser), Some(system)) => Some(format!("{browser} on {system}")),
        (one, other) => one.or(other).map(str::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_765_000_000;

    fn db() -> (Connection, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap().open().unwrap();
        (conn, dir)
    }

    fn add(conn: &Connection, id: &str, at: i64, seen: Option<i64>) {
        let sql = "INSERT INTO users (id, name, password, role, added_at, password_at, seen_at) \
                   VALUES (?1, ?1, '', 'viewer', ?2, ?2, ?3)";
        conn.execute(sql, params![id, at, seen]).unwrap();
    }

    fn watched(conn: &Connection, user: &str, video: &str, position: f64, at: i64) {
        let sql = "INSERT INTO watched (user, video, title, position, duration, updated_at) \
                   VALUES (?1, ?2, substr(?2, 1, 9), ?3, 1000, ?4)";
        conn.execute(sql, params![user, video, position, at]).unwrap();
    }

    fn shown(done: Vec<Done>) -> Vec<Row> {
        let (ada, bea) = (UserId::from("ada"), UserId::from("bea"));
        let names = HashMap::from([(&ada, "Ada"), (&bea, "Bea")]);
        done.into_iter().filter_map(|done| row(done, &names, &HashMap::new())).collect()
    }

    /// The times of a page of Ada's rows, and whether more follow.
    fn times(conn: &Connection, before: i64, limit: usize) -> (Vec<i64>, bool) {
        let (done, more) = page(conn, &UserId::from("ada"), 0, before, limit).unwrap();
        (done.iter().map(|done| done.at).collect(), more)
    }

    #[test]
    fn one_persons_rows_merge_every_source_newest_first() {
        let (conn, _dir) = db();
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
             ('s', 'ada', zeroblob(32), 1, 'Mozilla/5.0 (Windows NT 10.0) Gecko/20100101 Firefox/133.0', ?1, ?1, '192.168.1.5')",
            [NOW - 400],
        )
        .unwrap();
        watched(&conn, "ada", "tt0063350", 990.0, NOW - 100);
        watched(&conn, "ada", "tt0903747:1:2", 840.0, NOW - 50);
        let (done, more) = page(&conn, &UserId::from("ada"), 0, i64::MAX, 50).unwrap();
        let rows = shown(done);
        let what: Vec<(Kind, &str)> = rows.iter().map(|row| (row.kind, row.what.as_str())).collect();
        assert_eq!(
            what,
            [
                (Kind::Play, "Stopped tt0903747 S01E02 at 84%"),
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
        let (conn, _dir) = db();
        add(&conn, "ada", NOW - 900, Some(NOW));
        add(&conn, "bea", NOW - 800, None);
        watched(&conn, "ada", "tt0063350", 10.0, NOW - 700);
        watched(&conn, "ada", "tt0903747", 20.0, NOW - 600);
        let rows: Vec<(i64, String, String)> =
            shown(newest(&conn).unwrap()).into_iter().map(|row| (row.at, row.name, row.what)).collect();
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
        let (conn, _dir) = db();
        add(&conn, "ada", NOW - 900, Some(NOW));
        for (video, at) in [("tt0000001", 100), ("tt0000002", 90), ("tt0000003", 90), ("tt0000004", 80)] {
            watched(&conn, "ada", video, 0.0, NOW - at);
        }
        assert_eq!(times(&conn, i64::MAX, 2), (vec![NOW - 80, NOW - 90, NOW - 90], true));
        assert_eq!(times(&conn, NOW - 90, 2), (vec![NOW - 100, NOW - 900], false));
    }

    #[test]
    fn a_user_agent_reads_as_browser_and_system() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Version/17.0 Mobile/15E148 Safari/604.1";
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0 Safari/537.36 Edg/131.0";
        assert_eq!(screen(iphone).as_deref(), Some("Safari on iPhone"));
        assert_eq!(screen(edge).as_deref(), Some("Edge on Windows"));
        assert_eq!(screen("curl/8.5.0"), None);
    }
}
