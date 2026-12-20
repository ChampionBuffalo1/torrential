//! Prowlarr's sync. Prowlarr sends its trackers only to apps it knows, so torrential answers it as
//! two: a Radarr app at `/prowlarr/radarr` for films and a Sonarr app at `/prowlarr/sonarr` for
//! shows, both with the key held by the environment variable `prowlarr.api_key_env` names. It
//! keeps each entry an app is sent as Prowlarr sent it, and searches each Prowlarr indexer once, at
//! the Torznab URL Prowlarr gave for it.

mod routes;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use torrential_core::Error;
use torrential_core::indexer::ApiKey;
use torrential_core::metrics::{self, IndexerOperation, IndexerOutcome};
use torrential_search::{Privacy, SearchConfig, TorznabConfig};
use url::Url;

pub use routes::answer;

use super::ctx::Ctx;
use super::db::Db;
use crate::log::log;

pub const PREFIX: &str = "/prowlarr/";
/// What Radarr and Sonarr write in place of a key they hold.
const HIDDEN: &str = "********";

/// The app Prowlarr takes torrential for at each path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum App {
    Radarr,
    Sonarr,
}

impl App {
    fn as_str(self) -> &'static str {
        match self {
            Self::Radarr => "radarr",
            Self::Sonarr => "sonarr",
        }
    }

    /// The app a path under `PREFIX` names, and the rest of the path.
    fn of(path: &str) -> Option<(Self, &str)> {
        let (app, rest) = path.strip_prefix(PREFIX)?.split_once('/')?;
        let app = [Self::Radarr, Self::Sonarr].into_iter().find(|known| known.as_str() == app)?;
        Some((app, rest))
    }
}

/// How an entry's tracker is searched. Prowlarr sends Usenet indexers too, which torrential keeps
/// so Prowlarr's bookkeeping stays straight, and never searches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Protocol {
    Torrent,
    Usenet,
}

impl Protocol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Torrent => "torrent",
            Self::Usenet => "usenet",
        }
    }
}

#[derive(Debug)]
struct Entry {
    /// Prowlarr's id for the indexer, the last part of `base_url`.
    prowlarr_id: i64,
    /// Without Prowlarr's " (Prowlarr)".
    name: String,
    base_url: String,
    api_path: String,
    api_key: Option<String>,
    protocol: Protocol,
}

impl Entry {
    /// The entry `sent` holds, or why torrential does not keep it. Prowlarr's own `Test (Prowlarr)`
    /// entry names indexer 0, which is no tracker.
    fn read(sent: &Value) -> Result<Entry, String> {
        let protocol = match sent["implementation"].as_str() {
            Some("Torznab") => Protocol::Torrent,
            Some("Newznab") => Protocol::Usenet,
            _ => return Err("the indexer is neither Torznab nor Newznab".into()),
        };
        let text = |name: &str| {
            let field = sent["fields"].as_array()?.iter().find(|field| field["name"] == name)?;
            field["value"].as_str().filter(|text| !text.is_empty())
        };
        let base_url = text("baseUrl").ok_or("the indexer has no baseUrl")?;
        let prowlarr_id = Url::parse(base_url)
            .ok()
            .and_then(|url| url.path_segments()?.rfind(|part| !part.is_empty())?.parse::<i64>().ok())
            .filter(|id| *id > 0)
            .ok_or("the indexer's baseUrl names no Prowlarr indexer")?;
        let name = sent["name"].as_str().unwrap_or_default();
        Ok(Entry {
            prowlarr_id,
            name: name.strip_suffix(" (Prowlarr)").unwrap_or(name).to_string(),
            base_url: base_url.to_string(),
            api_path: text("apiPath").unwrap_or("/api").to_string(),
            api_key: text("apiKey").map(str::to_string),
            protocol,
        })
    }
}

/// `sent` as the app answers with it: under `id`, with Prowlarr's key hidden as Radarr and Sonarr
/// hide it. Prowlarr compares the rest field by field, so a Full Sync finds nothing to change.
fn answered(mut sent: Value, id: i64) -> Value {
    sent["id"] = id.into();
    if let Some(fields) = sent["fields"].as_array_mut() {
        for field in fields.iter_mut().filter(|field| field["name"] == "apiKey" && field["value"].is_string()) {
            field["value"] = HIDDEN.into();
        }
    }
    sent
}

/// A Prowlarr torrent indexer, as both apps hold it together.
struct Tracker {
    prowlarr_id: i64,
    source: String,
    name: String,
    /// Prowlarr's Torznab URL for it, from the entry Prowlarr sent last.
    url: Option<String>,
    api_key: Option<String>,
    privacy: Option<String>,
}

/// The trackers both apps hold, and the key for Prowlarr.
pub struct Prowlarr {
    db: Db,
    /// A hash of the key, or `None` while config.yaml names no variable for it, which keeps every route shut.
    key: Option<[u8; 32]>,
    /// Wakes the lookup of unresolved trackers' privacy.
    notify: tokio::sync::Notify,
    /// Failed privacy lookups per Prowlarr indexer, to stop trying one that never answers.
    failures: Mutex<HashMap<i64, u32>>,
}

impl Prowlarr {
    pub fn new(db: Db, key: Option<&ApiKey>) -> Self {
        Self {
            db,
            key: key.map(|key| Sha256::digest(key.expose().as_bytes()).into()),
            notify: Default::default(),
            failures: Default::default(),
        }
    }

    /// Whether config.yaml turns the sync on.
    pub fn on(&self) -> bool {
        self.key.is_some()
    }

    /// Wakes the lookup of unresolved trackers' privacy.
    pub(super) fn wake(&self) {
        self.notify.notify_one();
    }

    /// Whether `key` is Prowlarr's. It compares hashes, so the time it takes says
    /// nothing about the key.
    pub fn admits(&self, key: &str) -> bool {
        let given: [u8; 32] = Sha256::digest(key.trim().as_bytes()).into();
        self.key.is_some_and(|held| held == given)
    }

    /// Each entry `app` holds, as it answers with them.
    fn listed(&self, app: App) -> Result<Vec<Value>, Error> {
        let conn = self.db.open()?;
        let mut select = conn
            .prepare("SELECT id, sent FROM prowlarr_indexers WHERE app = ?1 ORDER BY id")
            .map_err(|e| self.db.fail(e))?;
        let rows = select
            .query_map([app.as_str()], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(|e| self.db.fail(e))?;
        Ok(rows.into_iter().filter_map(|(id, sent)| Some(answered(serde_json::from_str(&sent).ok()?, id))).collect())
    }

    /// The entry `id` of `app`, as it answers with it.
    fn shown(&self, app: App, id: i64) -> Result<Option<Value>, Error> {
        let sql = "SELECT sent FROM prowlarr_indexers WHERE app = ?1 AND id = ?2";
        let sent: Option<String> = self
            .db
            .open()?
            .query_row(sql, params![app.as_str(), id], |row| row.get(0))
            .optional()
            .map_err(|e| self.db.fail(e))?;
        Ok(sent.and_then(|sent| serde_json::from_str(&sent).ok()).map(|sent| answered(sent, id)))
    }

    /// Saves `sent` for `app`: as entry `id` when Prowlarr names one, else as the entry `app` holds
    /// for the same Prowlarr indexer, else as a new one. A new indexer's search source takes its
    /// name, or the first like it that `taken` and the other indexers leave free. `None` when `app`
    /// holds no entry `id`; else the entry's id and its source.
    fn put(
        &self,
        app: App,
        id: Option<i64>,
        sent: &Value,
        entry: &Entry,
        taken: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(i64, String)>, Error> {
        let fail = |e| self.db.fail(e);
        let mut conn = self.db.open()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(fail)?;
        let held: Option<i64> = match id {
            Some(id) => {
                let sql = "SELECT id FROM prowlarr_indexers WHERE app = ?1 AND id = ?2";
                let found = tx.query_row(sql, params![app.as_str(), id], |row| row.get(0)).optional().map_err(fail)?;
                if found.is_none() {
                    return Ok(None);
                }
                found
            }
            None => {
                let sql = "SELECT id FROM prowlarr_indexers WHERE app = ?1 AND prowlarr_id = ?2";
                tx.query_row(sql, params![app.as_str(), entry.prowlarr_id], |row| row.get(0))
                    .optional()
                    .map_err(fail)?
            }
        };
        // This entry's own source, else that of the other app's entry for the indexer.
        let sql = "SELECT source FROM prowlarr_indexers WHERE id = ?1 OR prowlarr_id = ?2 \
                   ORDER BY id = ?1 DESC LIMIT 1";
        let shared: Option<String> =
            tx.query_row(sql, params![held, entry.prowlarr_id], |row| row.get(0)).optional().map_err(fail)?;
        let source = match shared {
            Some(source) => source,
            None => {
                let mut select = tx.prepare("SELECT DISTINCT source FROM prowlarr_indexers").map_err(fail)?;
                let others: BTreeSet<String> =
                    select.query_map([], |row| row.get(0)).and_then(Iterator::collect::<Result<_, _>>).map_err(fail)?;
                let name = super::indexers::slug(&entry.name);
                let mut free = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")));
                free.find(|name| !taken(name) && !others.contains(name)).expect("names never run out")
            }
        };
        let now = torrential_core::time::now();
        let values = params![
            app.as_str(),
            entry.prowlarr_id,
            source,
            entry.name,
            entry.base_url,
            entry.api_path,
            entry.api_key,
            entry.protocol.as_str(),
            sent.to_string(),
            now,
        ];
        let id = match held {
            Some(id) => {
                tx.execute(
                    "UPDATE prowlarr_indexers SET app = ?1, prowlarr_id = ?2, source = ?3, name = ?4, base_url = ?5, \
                     api_path = ?6, api_key = ?7, protocol = ?8, sent = ?9, updated_at = ?10 WHERE id = ?11",
                    rusqlite::params_from_iter(values.iter().copied().chain([&id as &dyn rusqlite::ToSql])),
                )
                .map_err(fail)?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO prowlarr_indexers (app, prowlarr_id, source, name, base_url, api_path, api_key, \
                     protocol, sent, added_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                    values,
                )
                .map_err(fail)?;
                tx.last_insert_rowid()
            }
        };
        tx.commit().map_err(fail)?;
        self.failures.lock().unwrap_or_else(PoisonError::into_inner).remove(&entry.prowlarr_id);
        Ok(Some((id, source)))
    }

    /// Taking out one it does not hold changes nothing.
    fn delete(&self, app: App, id: i64) -> Result<(), Error> {
        let sql = "DELETE FROM prowlarr_indexers WHERE app = ?1 AND id = ?2";
        self.db.open()?.execute(sql, params![app.as_str(), id]).map(drop).map_err(|e| self.db.fail(e))
    }

    /// The torrent trackers either app holds, each once, by Prowlarr's id.
    fn trackers(&self) -> Result<Vec<Tracker>, Error> {
        let conn = self.db.open()?;
        let mut select = conn
            .prepare(
                "SELECT prowlarr_id, source, name, base_url, api_path, api_key, privacy FROM prowlarr_indexers \
                 WHERE protocol = 'torrent' ORDER BY prowlarr_id, updated_at DESC, id DESC",
            )
            .map_err(|e| self.db.fail(e))?;
        let rows = select
            .query_map([], |row| {
                let (base, path): (String, String) = (row.get(3)?, row.get(4)?);
                Ok(Tracker {
                    prowlarr_id: row.get(0)?,
                    source: row.get(1)?,
                    name: row.get(2)?,
                    url: torznab_url(&base, &path),
                    api_key: row.get(5)?,
                    privacy: row.get(6)?,
                })
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(|e| self.db.fail(e))?;
        let mut trackers: Vec<Tracker> = Vec::new();
        for tracker in rows {
            if trackers.last().is_none_or(|last| last.prowlarr_id != tracker.prowlarr_id) {
                trackers.push(tracker);
            }
        }
        Ok(trackers)
    }

    /// `search` with each tracker after its feeds, at Prowlarr's Torznab URL with Prowlarr's key.
    /// `sources.disabled` turns one off by its source name. One named like a built-in source, such as
    /// Knaben, takes that source's name and place. One whose source a feed took goes by
    /// `prowlarr-<id>`.
    pub fn searched(&self, search: &SearchConfig) -> Result<SearchConfig, Error> {
        let mut search = search.clone();
        for tracker in self.trackers()? {
            let Some(url) = tracker.url else { continue };
            let taken = taken(&search);
            let named = super::indexers::slug(&tracker.name);
            let builtin = torrential_search::builtin(&named).then_some(named);
            let mut names = builtin.into_iter().chain([tracker.source, format!("prowlarr-{}", tracker.prowlarr_id)]);
            let Some(name) = names.find(|name| !taken(name)) else {
                log(&format!("leaving out the Prowlarr tracker {}, whose name another source uses", tracker.name));
                continue;
            };
            let privacy = tracker.privacy.as_deref().and_then(privacy_of).unwrap_or(Privacy::Unknown);
            search.torznab.push(TorznabConfig { name, url, api_key: tracker.api_key, privacy });
        }
        Ok(search)
    }

    /// Resolves unresolved torrent indexers' privacy, returning whether any changed.
    async fn resolve_pending(&self, http: &reqwest::Client) -> Result<bool, Error> {
        let rows = {
            let conn = self.db.open()?;
            let mut select = conn
                .prepare(
                    "SELECT prowlarr_id, base_url, api_key FROM prowlarr_indexers \
                     WHERE protocol = 'torrent' AND privacy IS NULL ORDER BY prowlarr_id, updated_at DESC, id DESC",
                )
                .map_err(|e| self.db.fail(e))?;
            select
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?))
                })
                .and_then(Iterator::collect::<Result<Vec<(i64, String, Option<String>)>, _>>)
                .map_err(|e| self.db.fail(e))?
        };
        let mut pending: Vec<(i64, String, Option<String>)> = Vec::new();
        for row in rows {
            if pending.last().is_none_or(|last| last.0 != row.0) {
                pending.push(row);
            }
        }
        let ids: BTreeSet<i64> = pending.iter().map(|(id, ..)| *id).collect();
        let tired: BTreeSet<i64> = {
            let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
            failures.retain(|id, _| ids.contains(id));
            failures.iter().filter(|(_, count)| **count >= MAX_LOOKUP_FAILURES).map(|(id, _)| *id).collect()
        };
        let mut changed = false;
        for (id, base_url, api_key) in pending {
            if tired.contains(&id) {
                continue;
            }
            match lookup_privacy(http, &base_url, api_key.as_deref(), id).await {
                Some(privacy) => {
                    let conn = self.db.open()?;
                    let changed_rows = conn
                        .execute(
                            "UPDATE prowlarr_indexers SET privacy = ?1 WHERE prowlarr_id = ?2",
                            params![privacy.as_str(), id],
                        )
                        .map_err(|e| self.db.fail(e))?;
                    changed |= changed_rows > 0;
                    self.failures.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                }
                None => {
                    let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
                    let count = failures.entry(id).or_default();
                    *count += 1;
                    if *count == 1 {
                        log(&format!("cannot read the privacy of Prowlarr indexer {id}"));
                    } else if *count == MAX_LOOKUP_FAILURES {
                        log(&format!("giving up on the privacy of Prowlarr indexer {id} until the next sync"));
                    }
                }
            }
        }
        Ok(changed)
    }
}

/// Reads Prowlarr's `privacy` value; `semiPrivate` is a private tracker too.
fn privacy_of(raw: &str) -> Option<Privacy> {
    match raw.to_ascii_lowercase().as_str() {
        "public" => Some(Privacy::Public),
        "private" | "semiprivate" => Some(Privacy::Private),
        _ => None,
    }
}

/// Prowlarr's server root from an indexer's `baseUrl`, which ends in its indexer id.
fn prowlarr_root(base_url: &str) -> Option<Url> {
    let mut url = Url::parse(base_url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let parent = url.path().trim_end_matches('/').rsplit_once('/').map_or("", |(parent, _)| parent);
    let parent = format!("{parent}/");
    url.set_path(&parent);
    url.set_query(None);
    url.set_fragment(None);
    Some(url)
}

async fn lookup_privacy(http: &reqwest::Client, base_url: &str, api_key: Option<&str>, id: i64) -> Option<Privacy> {
    let record = |outcome| metrics::indexer_probe(IndexerOperation::PrivacyLookup, outcome);
    let Some(root) = prowlarr_root(base_url) else {
        record(IndexerOutcome::Error);
        return None;
    };
    let url = format!("{}/api/v1/indexer/{id}", root.as_str().trim_end_matches('/'));
    let mut request = http.get(url).timeout(LOOKUP_WITHIN);
    if let Some(key) = api_key.filter(|key| !key.is_empty()) {
        request = request.header("X-Api-Key", key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            record(if error.is_timeout() { IndexerOutcome::Timeout } else { IndexerOutcome::Error });
            return None;
        }
    };
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        record(IndexerOutcome::Refused);
        return None;
    }
    if !status.is_success() {
        record(IndexerOutcome::Error);
        return None;
    }
    let body = match response.bytes().await {
        Ok(body) => body,
        Err(error) => {
            record(if error.is_timeout() { IndexerOutcome::Timeout } else { IndexerOutcome::Error });
            return None;
        }
    };
    let privacy = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| value.get("privacy").and_then(Value::as_str).and_then(privacy_of));
    match privacy {
        Some(privacy) => {
            record(IndexerOutcome::Ok);
            Some(privacy)
        }
        None => {
            record(IndexerOutcome::Fails);
            None
        }
    }
}

const LOOKUP_WITHIN: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(60);
const MAX_LOOKUP_FAILURES: u32 = 5;

/// Resolves Prowlarr trackers' privacy outside the resync lock, retrying each indexer a few times.
pub(super) async fn resolve_privacy(ctx: Arc<Ctx>) {
    let Ok(http) = reqwest::Client::builder().build() else {
        log("cannot build the HTTP client for Prowlarr's indexer privacy");
        return;
    };
    loop {
        match ctx.prowlarr.resolve_pending(&http).await {
            Ok(true) => {
                let _writing = ctx.indexers.writing.lock().await;
                if let Err(e) = resync(ctx.as_ref()) {
                    log(&format!("cannot use Prowlarr's indexer privacy: {}", e.message));
                }
            }
            Ok(false) => {}
            Err(e) => log(&format!("cannot store Prowlarr's indexer privacy: {}", e.message)),
        }
        tokio::select! {
            () = ctx.prowlarr.notify.notified() => {}
            () = tokio::time::sleep(RETRY) => {}
        }
    }
}

/// The names `search` gives its Torznab sources. A built-in source's name is free, since the
/// tracker replaces it.
fn taken(search: &SearchConfig) -> impl Fn(&str) -> bool + use<> {
    let feeds: BTreeSet<String> = search.torznab.iter().map(|feed| feed.name.clone()).collect();
    move |name: &str| feeds.contains(name)
}

/// `base`, which Prowlarr ends with its indexer's id, joined to `path`, when that makes an http or
/// https URL.
fn torznab_url(base: &str, path: &str) -> Option<String> {
    let url = format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'));
    Url::parse(&url).ok().filter(|url| matches!(url.scheme(), "http" | "https")).map(|_| url)
}

/// Puts the trackers to work in search after a change, on top of the sources config.yaml lists
/// now. The caller holds `Indexers::writing`, so a change to config.yaml cannot cross it.
fn resync(ctx: &Ctx) -> Result<(), Error> {
    let base = ctx.indexers.search()?;
    ctx.search.reconfigure(&ctx.prowlarr.searched(&base)?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sent(name: &str, implementation: &str, base_url: &str) -> Value {
        json!({
            "id": 0,
            "name": name,
            "implementation": implementation,
            "fields": [
                {"name": "baseUrl", "value": base_url},
                {"name": "apiPath", "value": "/api"},
                {"name": "apiKey", "value": "PROWLARR_KEY"},
                {"name": "categories", "value": [5000, 5040]},
            ],
        })
    }

    #[test]
    fn an_entry_is_read_by_the_prowlarr_indexer_its_base_url_names() {
        let entry = Entry::read(&sent("Fake Tracker (Prowlarr)", "Torznab", "http://prowlarr:9696/12/")).unwrap();
        assert_eq!(
            (entry.prowlarr_id, entry.name.as_str(), entry.protocol, entry.api_key.as_deref()),
            (12, "Fake Tracker", Protocol::Torrent, Some("PROWLARR_KEY"))
        );
        let usenet = Entry::read(&sent("NZBgeek (Prowlarr)", "Newznab", "http://nas/prowlarr/3/")).unwrap();
        assert_eq!((usenet.prowlarr_id, usenet.protocol), (3, Protocol::Usenet));
    }

    #[test]
    fn prowlarrs_own_test_entry_and_entries_of_no_indexer_are_not_kept() {
        let refused = [
            sent("Test (Prowlarr)", "Newznab", "http://prowlarr:9696/0/"),
            sent("Nowhere", "Torznab", "http://prowlarr:9696/"),
            sent("Rss", "TorrentRssIndexer", "http://prowlarr:9696/4/"),
            json!({"name": "Bare", "implementation": "Torznab"}),
        ];
        for sent in refused {
            assert!(Entry::read(&sent).is_err(), "{sent}");
        }
    }

    #[test]
    fn an_entry_answers_as_prowlarr_sent_it_with_its_key_hidden() {
        let sent = sent("Fake Tracker (Prowlarr)", "Torznab", "http://prowlarr:9696/1/");
        let shown = answered(sent.clone(), 7);
        assert_eq!(shown["id"], 7);
        assert_eq!(shown["fields"][2], json!({"name": "apiKey", "value": HIDDEN}));
        assert_eq!(answered(shown.clone(), 0)["fields"], answered(sent, 0)["fields"]);
    }

    #[test]
    fn search_asks_prowlarrs_torznab_url_for_each_tracker() {
        assert_eq!(torznab_url("http://prowlarr:9696/1/", "/api").as_deref(), Some("http://prowlarr:9696/1/api"));
        assert_eq!(torznab_url("http://nas/prowlarr/1", "api").as_deref(), Some("http://nas/prowlarr/1/api"));
        assert_eq!(torznab_url("ftp://nas/1/", "/api"), None);
        assert_eq!(prowlarr_root("http://nas/prowlarr/3/").unwrap().as_str(), "http://nas/prowlarr/");
        assert_eq!(prowlarr_root("http://prowlarr:9696/1/").unwrap().as_str(), "http://prowlarr:9696/");
    }

    #[tokio::test]
    async fn privacy_lookup_retries_after_a_failure_and_maps_semi_private() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for attempt in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut buf).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    head.extend_from_slice(&buf[..n]);
                }
                requests.push(String::from_utf8_lossy(&head).into_owned());
                let (status, body) = if attempt == 0 {
                    ("500 Internal Server Error", "")
                } else {
                    ("200 OK", r#"{"privacy":"semiPrivate"}"#)
                };
                let response =
                    format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            requests
        });
        let dir = tempfile::tempdir().unwrap();
        let db = super::super::db::connect(&dir.path().join("state.db")).unwrap();
        db.open()
            .unwrap()
            .execute(
                "INSERT INTO prowlarr_indexers (app, prowlarr_id, source, name, base_url, api_path, api_key, protocol, sent, \
                 added_at, updated_at) VALUES ('radarr', 1, 'fake-tracker', 'Fake Tracker', ?1, '/api', 'PROWLARR_KEY', \
                 'torrent', '{}', 1, 1)",
                [format!("http://{addr}/1/")],
            )
            .unwrap();
        let prowlarr = Prowlarr::new(db, None);
        let http = reqwest::Client::builder().build().unwrap();

        assert!(!prowlarr.resolve_pending(&http).await.unwrap(), "a failed lookup stays unknown");
        assert_eq!(prowlarr.searched(&SearchConfig::default()).unwrap().torznab[0].privacy, Privacy::Unknown);
        assert!(prowlarr.resolve_pending(&http).await.unwrap(), "the retry resolves it and maps semiPrivate");
        assert_eq!(prowlarr.searched(&SearchConfig::default()).unwrap().torznab[0].privacy, Privacy::Private);

        let requests = server.await.unwrap();
        for request in &requests {
            assert!(request.starts_with("GET /api/v1/indexer/1 "), "{request}");
            assert!(request.to_ascii_lowercase().contains("x-api-key: prowlarr_key"), "{request}");
        }
        assert_eq!(privacy_of("public"), Some(Privacy::Public));
        assert_eq!(privacy_of("semiPrivate"), Some(Privacy::Private));
        assert_eq!(privacy_of("other"), None);
    }

    #[test]
    fn only_the_key_config_yaml_sets_opens_the_routes() {
        let dir = tempfile::tempdir().unwrap();
        let db = super::super::db::connect(&dir.path().join("state.db")).unwrap();
        let key = ApiKey::new("0123456789abcdef").unwrap();
        let on = Prowlarr::new(db.clone(), Some(&key));
        let off = Prowlarr::new(db, None);
        assert!(on.admits("0123456789abcdef"));
        assert!(!on.admits("0123456789abcdeF") && !on.admits(""));
        assert!(!off.admits("0123456789abcdef") && !off.admits(""));
    }
}
