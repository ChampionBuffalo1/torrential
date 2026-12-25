//! Where each person stopped each film and episode, the titles they saved, and the downloads they
//! played.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use torrential_core::catalog::Episode;
use torrential_core::{Error, ErrorCode, Kind, ReleaseId, TitleCard, TitleId, TorrentId, VideoRef, Watched};

use super::accounts::UserId;
use super::db::{Db, sql_error};
use super::titles::choice::{Season, Source};
use super::titles::health::Failure;

const WATCHED: &str = "SELECT video, position, duration, release, updated_at FROM watched";

/// Someone who watched nothing of a title for this long has given it up.
const STILL_WATCHING_S: i64 = 30 * 24 * 60 * 60;

/// A source a season plays from, whether someone picked it, and [`Season::converts_for`].
type SeasonRow = (Source, bool, Option<UserId>);

/// Watch positions and the library, on a connection of its own to the engine's database. The
/// owner saves and unsaves titles through it, so a save is ordered with what the owner does to
/// their plays.
pub struct Shelf {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Shelf {
    pub fn open(db: &Db) -> Result<Shelf, Error> {
        Ok(Shelf { conn: Mutex::new(db.open()?), path: db.path().to_path_buf() })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, e: rusqlite::Error) -> Error {
        sql_error(&self.path, e)
    }

    /// Saves where a film or episode stopped. Saving the same video again replaces its row with
    /// one after every other, and a save that names no release keeps the one saved before.
    pub fn watch(&self, user: &UserId, watched: &Watched) -> Result<(), Error> {
        let Watched { video, position, duration, release, at } = watched;
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO watched (user, video, title, position, duration, release, updated_at) \
                 VALUES (?7, ?1, ?2, ?3, ?4, \
                 coalesce(?5, (SELECT release FROM watched WHERE user = ?7 AND video = ?1)), ?6)",
                params![
                    video.to_string(),
                    video.title.as_str(),
                    position,
                    duration,
                    release.as_ref().map(ReleaseId::to_ref),
                    at,
                    user
                ],
            )
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    /// Forgets where `video` stopped, so it plays from the beginning and leaves the lists of
    /// what was watched. With `series`, every episode of its series goes with it.
    pub fn forget(&self, user: &UserId, video: &VideoRef, series: bool) -> Result<(), Error> {
        let conn = self.conn();
        let done = if series {
            conn.execute("DELETE FROM watched WHERE user = ?1 AND title = ?2", params![user, video.title.as_str()])
        } else {
            conn.execute("DELETE FROM watched WHERE user = ?1 AND video = ?2", params![user, video.to_string()])
        };
        done.map(drop).map_err(|e| self.fail(e))
    }

    /// The episodes of `title` that everyone who started them finished or gave the title up since,
    /// each with when someone last finished it. One that someone who watched the title lately has yet to come to is not among
    /// them.
    pub fn finished(&self, title: &TitleId, now: i64) -> Result<BTreeMap<Episode, i64>, Error> {
        let mut episodes = BTreeMap::<Episode, Option<i64>>::new();
        let mut watching = Vec::new();
        for user in self.watchers(title)? {
            let watched = self.watched(&user, title)?;
            let still = watched.last().is_some_and(|latest| now - latest.at < STILL_WATCHING_S);
            for one in &watched {
                let Some(episode) = one.video.episode.filter(|_| one.finished() || still) else { continue };
                let last = episodes.entry(episode).or_insert(Some(one.at));
                *last = last.filter(|_| one.finished()).map(|last| last.max(one.at));
            }
            if still {
                watching.push(watched);
            }
        }
        for watched in watching {
            let latest = watched.last().and_then(|latest| latest.video.episode);
            let seen: BTreeSet<Episode> = watched.iter().filter_map(|watched| watched.video.episode).collect();
            episodes.retain(|episode, _| latest >= Some(*episode) || seen.contains(episode));
        }
        Ok(episodes.into_iter().filter_map(|(episode, at)| Some((episode, at?))).collect())
    }

    fn watchers(&self, title: &TitleId) -> Result<Vec<UserId>, Error> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT DISTINCT user FROM watched WHERE title = ?1").map_err(|e| self.fail(e))?;
        let rows = stmt.query_map([title.as_str()], |row| row.get(0)).map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))).collect()
    }

    /// Every film or episode of `title` with a position, the most recently watched last. Of two
    /// saved in the same second, the one saved last counts as the latest.
    pub fn watched(&self, user: &UserId, title: &TitleId) -> Result<Vec<Watched>, Error> {
        let sql = format!("{WATCHED} WHERE user = ?1 AND title = ?2 ORDER BY updated_at, rowid");
        self.read(&sql, params![user, title.as_str()])
    }

    /// How many films and episodes `user` has a place in.
    pub fn in_history(&self, user: &UserId) -> Result<u32, Error> {
        self.conn()
            .query_row("SELECT count(*) FROM watched WHERE user = ?1", [user], |r| r.get(0))
            .map_err(|e| self.fail(e))
    }

    /// The most recently watched film or episode of each title, the most recent first.
    pub fn recent(&self, user: &UserId, most: usize) -> Result<Vec<Watched>, Error> {
        let sql = "SELECT video, position, duration, release, updated_at FROM (\
                   SELECT *, row_number() OVER (PARTITION BY title ORDER BY updated_at DESC, rowid DESC) AS n, \
                   rowid AS r FROM watched WHERE user = ?1) \
                   WHERE n = 1 ORDER BY updated_at DESC, r DESC LIMIT ?2";
        self.read(sql, params![user, most as i64])
    }

    fn read(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Watched>, Error> {
        let conn = self.conn();
        let mut stmt = conn.prepare(sql).map_err(|e| self.fail(e))?;
        let rows = stmt.query_map(params, watched).map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))?.map_err(|text| self.unreadable(&text))).collect()
    }

    fn unreadable(&self, what: &str) -> Error {
        Error::new(ErrorCode::StateCorrupt, format!("{} has an unreadable {what}", self.path.display()))
    }

    pub fn is_saved(&self, user: &UserId, title: &TitleId) -> Result<bool, Error> {
        self.conn()
            .query_row(
                "SELECT 1 FROM library WHERE user = ?1 AND title = ?2",
                params![user, title.as_str()],
                |_| Ok(()),
            )
            .optional()
            .map(|found| found.is_some())
            .map_err(|e| self.fail(e))
    }

    /// The saved titles, the most recently saved first.
    pub fn saved(&self, user: &UserId) -> Result<Vec<TitleCard>, Error> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT title, kind, name, year, rating FROM library WHERE user = ?1 ORDER BY saved_at DESC, rowid DESC",
            )
            .map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map([user], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<u16>>(3)?,
                    r.get::<_, Option<f32>>(4)?,
                ))
            })
            .map_err(|e| self.fail(e))?;
        let mut cards = Vec::new();
        for row in rows {
            let (id, kind, name, year, rating) = row.map_err(|e| self.fail(e))?;
            let kind = match kind.as_str() {
                "film" => Kind::Film,
                "series" => Kind::Series,
                _ => return Err(self.unreadable(&format!("kind {kind}"))),
            };
            let id = id.parse().map_err(|_| self.unreadable("saved title"))?;
            cards.push(TitleCard { id, kind, name, year, rating });
        }
        Ok(cards)
    }

    /// Saves `card` in the library, keeping when it was first saved, so the library lists the
    /// title even when the catalog cannot be reached.
    pub fn save_title(&self, user: &UserId, card: &TitleCard, now: i64) -> Result<(), Error> {
        let kind = match card.kind {
            Kind::Film => "film",
            Kind::Series => "series",
        };
        self.conn()
            .execute(
                "INSERT INTO library (user, title, kind, name, year, rating, saved_at) \
                 VALUES (?7, ?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT (user, title) DO UPDATE SET kind = excluded.kind, name = excluded.name, \
                 year = excluded.year, rating = excluded.rating",
                params![card.id.as_str(), kind, card.name, card.year, card.rating, now, user],
            )
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    pub fn unsave_title(&self, user: &UserId, title: &TitleId) -> Result<(), Error> {
        self.conn()
            .execute("DELETE FROM library WHERE user = ?1 AND title = ?2", params![user, title.as_str()])
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    /// What `season` of `title` should play from and last did. Someone's pick leads, of this season
    /// or else the latest of another. With none, what this season or another started from does.
    /// Specials take a source from the other seasons and give them none.
    pub fn season(&self, title: &TitleId, season: u32) -> Result<Season, Error> {
        let chosen = self.season_row(
            "SELECT release, job, name, picked, converts_for FROM season_sources \
             WHERE title = ?1 AND role = 'chosen' AND (season = ?2 OR season > 0) \
             ORDER BY season = ?2 AND picked DESC, picked DESC, season = ?2 DESC, at DESC, rowid DESC LIMIT 1",
            title,
            season,
        )?;
        let last = self.season_row(
            "SELECT release, job, name, picked, converts_for FROM season_sources \
             WHERE title = ?1 AND role = 'last' AND season = ?2",
            title,
            season,
        )?;
        let (chosen, picked, converts_for) = match chosen {
            Some((source, picked, converts_for)) => (Some(source), picked, converts_for),
            None => (None, false, None),
        };
        Ok(Season { chosen, picked, converts_for, last: last.map(|(source, ..)| source) })
    }

    fn season_row(&self, sql: &str, title: &TitleId, season: u32) -> Result<Option<SeasonRow>, Error> {
        let row: Option<(String, String, String, bool, Option<UserId>)> = self
            .conn()
            .query_row(sql, params![title.as_str(), season], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .optional()
            .map_err(|e| self.fail(e))?;
        let Some((release, job, name, picked, converts_for)) = row else { return Ok(None) };
        let release = release_of(release).ok_or_else(|| self.unreadable("season source"))?;
        let job = job.parse().map_err(|_| self.unreadable("season source"))?;
        Ok(Some((Source { release, job, name }, picked, converts_for)))
    }

    /// An episode of `season` of `title` played from `source`, which someone may have `picked`. The
    /// first to play is what the season should play from until someone picks. `converts_for` is as
    /// [`Season::converts_for`].
    pub fn season_played(
        &self,
        title: &TitleId,
        season: u32,
        source: &Source,
        picked: bool,
        converts_for: Option<&UserId>,
        now: i64,
    ) -> Result<(), Error> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        let write = |verb: &str, role: &str| {
            tx.execute(
                &format!(
                    "INSERT OR {verb} INTO season_sources \
                     (title, season, role, release, job, name, picked, converts_for, at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
                ),
                params![
                    title.as_str(),
                    season,
                    role,
                    source.release.to_ref(),
                    source.job.to_hex(),
                    source.name,
                    picked,
                    converts_for,
                    now
                ],
            )
        };
        write(if picked { "REPLACE" } else { "IGNORE" }, "chosen").map_err(|e| self.fail(e))?;
        write("REPLACE", "last").map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))
    }

    /// The source failures noted since `after`. The older ones are forgotten.
    pub fn failures(&self, after: i64) -> Result<Vec<((ReleaseId, VideoRef), Failure)>, Error> {
        let conn = self.conn();
        conn.execute("DELETE FROM source_failures WHERE at <= ?1", [after]).map_err(|e| self.fail(e))?;
        let mut stmt =
            conn.prepare("SELECT release, video, why, counts, at FROM source_failures").map_err(|e| self.fail(e))?;
        let rows = stmt
            .query_map([], |r| {
                let (release, video, why): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
                Ok((release, video, why, r.get(3)?, r.get(4)?))
            })
            .map_err(|e| self.fail(e))?;
        rows.map(|row| {
            let (release, video, why, counts, at) = row.map_err(|e| self.fail(e))?;
            let read = || Some(((release_of(release)?, video.parse().ok()?), serde_json::from_str(&why).ok()?));
            let (key, why) = read().ok_or_else(|| self.unreadable("source failure"))?;
            Ok((key, Failure { why, counts, at }))
        })
        .collect()
    }

    pub fn set_failure(&self, release: ReleaseId, video: &VideoRef, failure: &Failure) -> Result<(), Error> {
        let why = serde_json::to_string(&failure.why).expect("a reason serializes");
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO source_failures (release, video, why, counts, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![release.to_ref(), video.to_string(), why, failure.counts, failure.at],
            )
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    pub fn forget_failure(&self, release: ReleaseId, video: &VideoRef) -> Result<(), Error> {
        self.conn()
            .execute(
                "DELETE FROM source_failures WHERE release = ?1 AND video = ?2",
                params![release.to_ref(), video.to_string()],
            )
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    /// The titles anyone saved.
    pub fn titles_saved(&self) -> Result<BTreeSet<TitleId>, Error> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT DISTINCT title FROM library").map_err(|e| self.fail(e))?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))?.parse().map_err(|_| self.unreadable("saved title"))).collect()
    }

    /// `user` plays download `job`, which counts as theirs when no one played it before. A
    /// download removed meanwhile is left alone.
    pub fn join(&self, user: &UserId, job: TorrentId, now: i64) -> Result<(), Error> {
        self.conn()
            .execute(
                "INSERT INTO job_users (job, user, first, added_at) \
                 SELECT ?1, ?2, NOT EXISTS (SELECT 1 FROM job_users WHERE job = ?1), ?3 \
                 WHERE EXISTS (SELECT 1 FROM jobs WHERE id = ?1) ON CONFLICT DO NOTHING",
                params![job.to_hex(), user, now],
            )
            .map(drop)
            .map_err(|e| self.fail(e))
    }

    /// The downloads `user` played, and with `everyone` every download no one plays in incognito.
    pub fn jobs(&self, user: &UserId, everyone: bool) -> Result<BTreeSet<TorrentId>, Error> {
        let conn = self.conn();
        let sql = "SELECT job FROM job_users WHERE user = ?1 UNION SELECT id FROM jobs WHERE ?2 AND incognito IS NULL";
        let mut stmt = conn.prepare(sql).map_err(|e| self.fail(e))?;
        let rows = stmt.query_map(params![user, everyone], |r| r.get::<_, String>(0)).map_err(|e| self.fail(e))?;
        rows.map(|row| row.map_err(|e| self.fail(e))?.parse().map_err(|_| self.unreadable("download"))).collect()
    }

    /// Who played each download no one plays in incognito, the one who started it first.
    pub fn players(&self) -> Result<BTreeMap<TorrentId, Vec<UserId>>, Error> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT job, user FROM job_users JOIN jobs ON jobs.id = job_users.job \
                 WHERE jobs.incognito IS NULL ORDER BY first DESC, job_users.added_at",
            )
            .map_err(|e| self.fail(e))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?))).map_err(|e| self.fail(e))?;
        let mut players = BTreeMap::<TorrentId, Vec<UserId>>::new();
        for row in rows {
            let (job, user) = row.map_err(|e| self.fail(e))?;
            players.entry(job.parse().map_err(|_| self.unreadable("download"))?).or_default().push(user);
        }
        Ok(players)
    }

    /// Forgets everything `user` watched and every download they only joined. The downloads they
    /// started stay theirs, and the library stays.
    pub fn clear(&self, user: &UserId) -> Result<(), Error> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| self.fail(e))?;
        tx.execute("DELETE FROM watched WHERE user = ?1", [user]).map_err(|e| self.fail(e))?;
        tx.execute("DELETE FROM job_users WHERE user = ?1 AND first = 0", [user]).map_err(|e| self.fail(e))?;
        tx.commit().map_err(|e| self.fail(e))
    }
}

fn release_of(text: String) -> Option<ReleaseId> {
    serde_json::from_value(serde_json::Value::String(text)).ok()
}

/// One row of `watched`, or what of it does not read.
fn watched(r: &Row) -> rusqlite::Result<Result<Watched, String>> {
    let video: String = r.get(0)?;
    let release: Option<String> = r.get(3)?;
    let Ok(video) = video.parse::<VideoRef>() else { return Ok(Err(format!("video {video}"))) };
    let release = match release {
        None => None,
        Some(text) => match serde_json::from_value(serde_json::Value::String(text.clone())) {
            Ok(id) => Some(id),
            Err(_) => return Ok(Err(format!("release {text}"))),
        },
    };
    Ok(Ok(Watched { video, position: r.get(1)?, duration: r.get(2)?, release, at: r.get(4)? }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::db;

    /// A shelf with two people, ada and bo, and one download.
    fn shelf(dir: &tempfile::TempDir) -> Shelf {
        let shelf = Shelf::open(&db::connect(&dir.path().join("state.db")).unwrap()).unwrap();
        shelf
            .conn()
            .execute_batch(&format!(
                "INSERT OR IGNORE INTO users (id, name, password, role, added_at, password_at) \
                 VALUES ('ada', 'ada', '', 'admin', 1, 1), ('bo', 'bo', '', 'viewer', 2, 2); \
                 INSERT OR IGNORE INTO jobs (id, info_hash, dir, selection, max_size, intent, added_at) \
                 VALUES ('{}', 'h', x'', '[]', 0, 'running', 1);",
                job().to_hex()
            ))
            .unwrap();
        shelf
    }

    fn ada() -> UserId {
        UserId::from("ada")
    }

    fn bo() -> UserId {
        UserId::from("bo")
    }

    fn job() -> TorrentId {
        "9b521219bc48550140a666f74a29048ed78e933b".parse().unwrap()
    }

    fn at(video: &str, position: f64, duration: Option<f64>, at: i64) -> Watched {
        Watched { video: video.parse().unwrap(), position, duration, release: None, at }
    }

    fn rows(watched: Vec<Watched>) -> Vec<(String, f64, i64)> {
        watched.into_iter().map(|w| (w.video.to_string(), w.position, w.at)).collect()
    }

    #[test]
    fn a_video_saved_again_keeps_one_row_with_the_newest_position_and_its_release() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let release: ReleaseId = serde_json::from_str("\"9b521219bc48550140a666f74a29048ed78e933b\"").unwrap();
        shelf.watch(&ada(), &Watched { release: Some(release), ..at("tt9999901:1:1", 60.0, None, 10) }).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:1", 120.5, Some(2640.0), 20)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 30.0, Some(2640.0), 30)).unwrap();
        shelf.watch(&ada(), &at("tt0063350", 5.0, None, 40)).unwrap();

        let series = shelf.watched(&ada(), &"tt9999901".parse().unwrap()).unwrap();
        assert_eq!(rows(series.clone()), [("tt9999901:1:1".into(), 120.5, 20), ("tt9999901:1:2".into(), 30.0, 30)]);
        assert_eq!((series[0].duration, series[0].release.as_ref()), (Some(2640.0), Some(&release)));
        assert_eq!(rows(shelf.watched(&ada(), &"tt0100258".parse().unwrap()).unwrap()), []);
    }

    #[test]
    fn an_episode_is_finished_once_everyone_who_started_it_finished_it() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let whole = Some(2640.0);
        shelf.watch(&ada(), &at("tt9999901:1:1", 2640.0, whole, 10)).unwrap();
        shelf.watch(&bo(), &at("tt9999901:1:1", 2630.0, whole, 20)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 2640.0, whole, 40)).unwrap();
        shelf.watch(&bo(), &at("tt9999901:1:2", 60.0, whole, 30)).unwrap();
        let finished = |now: i64| -> Vec<(u32, i64)> {
            let finished = shelf.finished(&"tt9999901".parse().unwrap(), now).unwrap();
            finished.into_iter().map(|(episode, at)| (episode.episode, at)).collect()
        };
        assert_eq!(finished(50), [(1, 20)]);
        assert_eq!(finished(30 + STILL_WATCHING_S), [(1, 20), (2, 40)], "bo gave it up");
    }

    #[test]
    fn an_episode_someone_has_yet_to_come_to_is_not_finished_until_they_give_the_title_up() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let whole = Some(2640.0);
        for (video, day) in [("tt9999901:1:1", 1), ("tt9999901:1:2", 2)] {
            shelf.watch(&ada(), &at(video, 2640.0, whole, day)).unwrap();
        }
        shelf.watch(&bo(), &at("tt9999901:1:1", 2640.0, whole, 3)).unwrap();
        let finished = |now| -> Vec<u32> {
            let finished = shelf.finished(&"tt9999901".parse().unwrap(), now).unwrap();
            finished.into_keys().map(|episode| episode.episode).collect()
        };
        assert_eq!(finished(10), [1], "bo has yet to come to the second");
        assert_eq!(finished(10 + STILL_WATCHING_S), [1, 2]);
        shelf.watch(&bo(), &at("tt9999901:1:2", 2640.0, whole, 11)).unwrap();
        shelf.watch(&bo(), &at("tt9999901:1:1", 60.0, whole, 12)).unwrap();
        assert_eq!(finished(13), [2], "bo watches the first again, and has seen the second");
    }

    #[test]
    fn a_pick_holds_for_other_seasons_until_another_and_a_fallback_or_a_special_never_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let title = "tt9999901".parse().unwrap();
        let source = |name: &str| Source { release: ReleaseId::Torrent(job()), job: job(), name: name.into() };
        let played = |season: u32, name: &str, picked: bool, at: i64| {
            shelf.season_played(&title, season, &source(name), picked, None, at).unwrap();
        };
        let read = |season: u32| {
            let Season { chosen, picked, last, .. } = shelf.season(&title, season).unwrap();
            (chosen.map(|source| source.name), picked, last.map(|source| source.name))
        };
        let says = |chosen: &str, picked: bool, last: Option<&str>| (Some(chosen.into()), picked, last.map(Into::into));
        assert_eq!(read(1), (None, false, None));
        played(1, "started", false, 1);
        played(1, "fallback", false, 2);
        assert_eq!(read(1), says("started", false, Some("fallback")));
        assert_eq!(read(2), says("started", false, None), "no one picked, so it goes on as the other did");
        played(1, "picked", true, 3);
        played(1, "fallback", false, 4);
        assert_eq!(read(1), says("picked", true, Some("fallback")));
        played(2, "second", false, 5);
        assert_eq!(read(2), says("picked", true, Some("second")), "its first episode does not end the pick");
        played(0, "special", true, 6);
        assert_eq!((read(0), read(3)), (says("special", true, Some("special")), says("picked", true, None)));
        played(2, "again", true, 7);
        assert_eq!((read(1).0, read(3).0), (Some("picked".into()), Some("again".into())), "each season keeps its own");
    }

    #[test]
    fn of_two_videos_saved_in_the_same_second_the_one_saved_last_is_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        shelf.watch(&ada(), &at("tt9999901:1:1", 60.0, None, 10)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 30.0, None, 10)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 90.0, None, 20)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:1", 75.0, None, 20)).unwrap();
        assert_eq!(
            rows(shelf.watched(&ada(), &"tt9999901".parse().unwrap()).unwrap()),
            [("tt9999901:1:2".into(), 90.0, 20), ("tt9999901:1:1".into(), 75.0, 20)]
        );
        assert_eq!(rows(shelf.recent(&ada(), 1).unwrap()), [("tt9999901:1:1".into(), 75.0, 20)]);
    }

    #[test]
    fn recent_lists_the_newest_video_of_each_title_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        shelf.watch(&ada(), &at("tt9999901:1:1", 60.0, None, 10)).unwrap();
        shelf.watch(&ada(), &at("tt0063350", 5.0, None, 20)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 30.0, None, 30)).unwrap();
        shelf.watch(&ada(), &at("tt0100258", 1.0, None, 5)).unwrap();
        assert_eq!(
            rows(shelf.recent(&ada(), 10).unwrap()),
            [("tt9999901:1:2".into(), 30.0, 30), ("tt0063350".into(), 5.0, 20), ("tt0100258".into(), 1.0, 5)]
        );
        assert_eq!(rows(shelf.recent(&ada(), 1).unwrap()), [("tt9999901:1:2".into(), 30.0, 30)]);
    }

    #[test]
    fn a_forgotten_video_leaves_its_title_and_the_recent_list() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        shelf.watch(&ada(), &at("tt9999901:1:1", 60.0, None, 10)).unwrap();
        shelf.watch(&ada(), &at("tt9999901:1:2", 30.0, None, 20)).unwrap();
        shelf.forget(&ada(), &"tt9999901:1:2".parse().unwrap(), false).unwrap();
        shelf.forget(&ada(), &"tt0063350".parse().unwrap(), false).unwrap();
        assert_eq!(
            rows(shelf.watched(&ada(), &"tt9999901".parse().unwrap()).unwrap()),
            [("tt9999901:1:1".into(), 60.0, 10)]
        );
        assert_eq!(rows(shelf.recent(&ada(), 10).unwrap()), [("tt9999901:1:1".into(), 60.0, 10)]);
    }

    #[test]
    fn forgetting_a_series_leaves_other_titles_and_people() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        for (video, when) in [("tt9999901:1:1", 10), ("tt9999901:1:3", 20), ("tt9999901:2:1", 30), ("tt0063350", 40)] {
            shelf.watch(&ada(), &at(video, 30.0, None, when)).unwrap();
        }
        shelf.watch(&bo(), &at("tt9999901:2:1", 30.0, None, 50)).unwrap();
        shelf.forget(&ada(), &"tt9999901:1:3".parse().unwrap(), true).unwrap();
        assert_eq!(rows(shelf.watched(&ada(), &"tt9999901".parse().unwrap()).unwrap()), []);
        assert_eq!(rows(shelf.recent(&ada(), 10).unwrap()), [("tt0063350".into(), 30.0, 40)]);
        assert_eq!(
            rows(shelf.watched(&bo(), &"tt9999901".parse().unwrap()).unwrap()),
            [("tt9999901:2:1".into(), 30.0, 50)]
        );
    }

    #[test]
    fn each_person_keeps_their_own_places_and_library() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let night: TitleId = "tt0063350".parse().unwrap();
        shelf.watch(&ada(), &at("tt0063350", 600.0, None, 10)).unwrap();
        shelf.watch(&bo(), &at("tt0063350", 30.0, None, 20)).unwrap();
        shelf
            .save_title(
                &bo(),
                &TitleCard { id: night.clone(), kind: Kind::Film, name: "Night".into(), year: None, rating: None },
                20,
            )
            .unwrap();
        assert_eq!(rows(shelf.watched(&ada(), &night).unwrap()), [("tt0063350".into(), 600.0, 10)]);
        assert_eq!(rows(shelf.recent(&bo(), 10).unwrap()), [("tt0063350".into(), 30.0, 20)]);
        assert_eq!((shelf.is_saved(&ada(), &night), shelf.is_saved(&bo(), &night)), (Ok(false), Ok(true)));
        assert_eq!(shelf.titles_saved().unwrap(), BTreeSet::from([night.clone()]));
        shelf.forget(&ada(), &"tt0063350".parse().unwrap(), false).unwrap();
        assert_eq!(rows(shelf.watched(&bo(), &night).unwrap()), [("tt0063350".into(), 30.0, 20)]);
    }

    #[test]
    fn the_first_to_play_a_download_started_it_and_clearing_history_keeps_that() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let gone: TorrentId = "4c1e9a5d3b8e2f1c4a5d3b8e2f1c4a5d3b8e2f1c".parse().unwrap();
        shelf.join(&ada(), job(), 10).unwrap();
        shelf.join(&bo(), job(), 20).unwrap();
        shelf.join(&bo(), job(), 30).unwrap();
        shelf.join(&bo(), gone, 30).unwrap();
        shelf.watch(&bo(), &at("tt0063350", 600.0, None, 10)).unwrap();
        let first = |user: &str| -> Option<bool> {
            shelf
                .conn()
                .query_row("SELECT first FROM job_users WHERE user = ?1", [user], |r| r.get(0))
                .optional()
                .unwrap()
        };
        assert_eq!((first("ada"), first("bo")), (Some(true), Some(false)));
        assert_eq!(shelf.jobs(&bo(), false), Ok(BTreeSet::from([job()])), "a download that is gone is not joined");

        shelf.clear(&bo()).unwrap();
        shelf.clear(&ada()).unwrap();
        assert_eq!(
            (shelf.jobs(&ada(), false), shelf.jobs(&bo(), false)),
            (Ok(BTreeSet::from([job()])), Ok(BTreeSet::new()))
        );
        assert_eq!(rows(shelf.recent(&bo(), 10).unwrap()), []);
    }

    #[test]
    fn the_library_keeps_each_saved_title_card_until_it_is_unsaved() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf(&dir);
        let card = |id: &str, kind, name: &str, year, rating| TitleCard {
            id: id.parse().unwrap(),
            kind,
            name: name.into(),
            year,
            rating,
        };
        let night = card("tt0063350", Kind::Film, "Night of the Living Dead", Some(1968), Some(7.8));
        let harbor = card("tt9999901", Kind::Series, "Harbor Lights", Some(2019), None);
        shelf.save_title(&ada(), &night, 10).unwrap();
        shelf.save_title(&ada(), &harbor, 20).unwrap();
        shelf.save_title(&ada(), &night, 30).unwrap();
        assert_eq!(shelf.saved(&ada()).unwrap(), [harbor.clone(), night.clone()]);
        assert_eq!(shelf.is_saved(&ada(), &night.id), Ok(true));
        shelf.unsave_title(&ada(), &night.id).unwrap();
        shelf.unsave_title(&ada(), &night.id).unwrap();
        assert_eq!((shelf.saved(&ada()).unwrap(), shelf.is_saved(&ada(), &night.id)), (vec![harbor], Ok(false)));

        drop(shelf);
        let reopened = self::shelf(&dir);
        assert_eq!(reopened.saved(&ada()).unwrap().len(), 1, "the library outlives the engine");

        reopened
            .conn()
            .execute_batch("PRAGMA ignore_check_constraints = ON; UPDATE library SET kind = 'opera'")
            .unwrap();
        assert_eq!(
            reopened.saved(&ada()).unwrap_err().code,
            ErrorCode::StateCorrupt,
            "an unknown kind is not a series"
        );
    }
}
