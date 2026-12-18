use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use sha1::{Digest, Sha1};
use tokio::sync::{Semaphore, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use torrential_core::{Error, ErrorCode, InfoHash, LocatorId, TorrentId};
use url::Url;

use crate::observation::hex;

/// How long a successful locator resolution is reused.
const KEPT_FOR: Duration = Duration::from_secs(30 * 60);
/// How long a failed locator fetch is remembered before trying again.
const FAILED_FOR: Duration = Duration::from_secs(60);
/// How long a queued fetch waits for its host's slot.
const PERMIT_FOR: Duration = Duration::from_secs(8);
const MAX_ENTRIES: usize = 512;
const MAX_FLIGHTS: usize = 256;
const HOST_LIMIT: usize = 2;
const MAX_HOSTS: usize = 256;

/// What resolving a locator found: the torrent's hash and trackers, its `.torrent` bytes when it
/// was one, or the magnet link a redirect led to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ResolvedLocator {
    pub hash: InfoHash,
    pub trackers: Vec<String>,
    pub bytes: Option<Arc<Vec<u8>>>,
    pub magnet: Option<String>,
}

/// The stable cache key for one source's locator row. Own-page links use their page; others use
/// their key-stripped saved link. A row whose key could not be stripped gets a hashed key and is
/// never persisted.
#[derive(Clone, Debug)]
pub(crate) struct LocatorKey {
    pub source: String,
    pub canonical: String,
    pub id: LocatorId,
}

impl PartialEq for LocatorKey {
    fn eq(&self, other: &LocatorKey) -> bool {
        self.source == other.source && self.canonical == other.canonical
    }
}

impl Eq for LocatorKey {}

impl Hash for LocatorKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.source.hash(state);
        self.canonical.hash(state);
    }
}

impl LocatorKey {
    pub(crate) fn canonical(source: &str, target: &str) -> LocatorKey {
        let digest: [u8; 20] = Sha1::digest(target.as_bytes()).into();
        LocatorKey { source: source.to_string(), canonical: target.to_string(), id: LocatorId::from_bytes(digest) }
    }

    pub(crate) fn opaque(source: &str, url: &str) -> LocatorKey {
        let id: [u8; 20] = Sha1::digest(url.as_bytes()).into();
        let key: [u8; 20] = Sha1::digest(format!("{source}\0{url}").as_bytes()).into();
        LocatorKey {
            source: source.to_string(),
            canonical: format!("opaque:{}", hex(&key)),
            id: LocatorId::from_bytes(id),
        }
    }
}

type FlightFuture = Shared<BoxFuture<'static, Result<Arc<ResolvedLocator>, Error>>>;
type Fetcher = Arc<dyn Fn(String) -> BoxFuture<'static, Result<ResolvedLocator, Error>> + Send + Sync>;

struct Entry {
    at: Instant,
    result: Result<Arc<ResolvedLocator>, Error>,
}

struct Flight {
    id: u64,
    shared: FlightFuture,
    task: Option<u64>,
}

struct State {
    entries: HashMap<LocatorKey, Entry>,
    flights: HashMap<LocatorKey, Flight>,
    tasks: HashMap<u64, AbortHandle>,
    by_locator: HashMap<LocatorId, LocatorKey>,
    by_torrent: HashMap<TorrentId, LocatorKey>,
    changed: watch::Sender<u64>,
    next_flight: u64,
    next_task: u64,
    fetch: Option<Fetcher>,
}

impl Drop for State {
    fn drop(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
    }
}

impl State {
    fn new() -> State {
        State {
            entries: HashMap::new(),
            flights: HashMap::new(),
            tasks: HashMap::new(),
            by_locator: HashMap::new(),
            by_torrent: HashMap::new(),
            changed: watch::channel(0u64).0,
            next_flight: 0,
            next_task: 0,
            fetch: None,
        }
    }

    fn store(&mut self, key: LocatorKey, result: Result<Arc<ResolvedLocator>, Error>, now: Instant) {
        self.by_locator.insert(key.id, key.clone());
        if let Ok(found) = &result {
            self.by_torrent.insert(found.hash.id(), key.clone());
        }
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, entry| fresh(entry, now));
        }
        while !self.entries.contains_key(&key) && self.entries.len() >= MAX_ENTRIES {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, entry)| entry.at).map(|(key, _)| key.clone()) else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.entries.insert(key, Entry { at: now, result });
        let entries = &self.entries;
        self.by_locator.retain(|_, key| entries.contains_key(key));
        self.by_torrent.retain(|_, key| entries.contains_key(key));
        self.changed.send_modify(|seen| *seen = seen.wrapping_add(1));
    }

    fn peek(&self, key: &LocatorKey, now: Instant) -> Option<Result<Arc<ResolvedLocator>, Error>> {
        self.entries.get(key).filter(|entry| fresh(entry, now)).map(|entry| entry.result.clone())
    }

    fn peek_locator(&self, id: &LocatorId, now: Instant) -> Option<Result<Arc<ResolvedLocator>, Error>> {
        let key = self.by_locator.get(id)?;
        self.peek(key, now)
    }
}

fn fresh(entry: &Entry, now: Instant) -> bool {
    let age = now.saturating_duration_since(entry.at);
    if entry.result.is_ok() { age < KEPT_FOR } else { age < FAILED_FOR }
}

/// The shared locator resolution cache: one fetch per stable key at a time, results kept for a
/// while, failures kept briefly, and a per-host concurrency limit.
#[derive(Clone)]
pub struct LocatorCache {
    state: Arc<Mutex<State>>,
    hosts: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
}

impl Default for LocatorCache {
    fn default() -> LocatorCache {
        LocatorCache { state: Arc::new(Mutex::new(State::new())), hosts: Arc::default() }
    }
}

impl LocatorCache {
    pub fn new<F>(fetch: F) -> LocatorCache
    where
        F: Fn(String) -> BoxFuture<'static, Result<ResolvedLocator, Error>> + Send + Sync + 'static,
    {
        let cache = LocatorCache::default();
        cache.set_fetch(fetch);
        cache
    }

    pub(crate) fn set_fetch<F>(&self, fetch: F)
    where
        F: Fn(String) -> BoxFuture<'static, Result<ResolvedLocator, Error>> + Send + Sync + 'static,
    {
        self.lock().fetch = Some(Arc::new(fetch));
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.lock().changed.subscribe()
    }

    pub(crate) fn version(&self) -> u64 {
        *self.lock().changed.borrow()
    }

    pub(crate) fn in_flight(&self) -> bool {
        !self.lock().flights.is_empty()
    }

    pub(crate) fn peek(&self, key: &LocatorKey) -> Option<Result<Arc<ResolvedLocator>, Error>> {
        self.lock().peek(key, Instant::now())
    }

    pub(crate) fn resolved(&self, key: &LocatorKey) -> Option<Arc<ResolvedLocator>> {
        self.peek(key).and_then(Result::ok)
    }

    pub(crate) fn peek_by_locator(&self, id: &LocatorId) -> Option<Result<Arc<ResolvedLocator>, Error>> {
        self.lock().peek_locator(id, Instant::now())
    }

    pub fn cached_by_locator(&self, id: &LocatorId) -> Option<Arc<ResolvedLocator>> {
        self.peek_by_locator(id).and_then(Result::ok)
    }

    pub fn cached_by_torrent(&self, id: &TorrentId) -> Option<Arc<ResolvedLocator>> {
        let now = Instant::now();
        let state = self.lock();
        let key = state.by_torrent.get(id)?;
        state.peek(key, now).and_then(Result::ok)
    }

    /// Resolves the locator at `url` under a key from its source and optional own-page link.
    pub fn resolve_url(
        &self,
        source: &str,
        own_page: Option<&str>,
        url: String,
    ) -> BoxFuture<'static, Result<Arc<ResolvedLocator>, Error>> {
        let cache = self.clone();
        let key = match own_page {
            Some(page) => LocatorKey::canonical(source, page),
            None => LocatorKey::canonical(source, &url),
        };
        async move { cache.resolve(key, url).await }.boxed()
    }

    pub(crate) fn want(&self, key: LocatorKey, url: String) {
        let _ = self.start(key, url, false);
    }

    #[cfg(test)]
    pub(crate) fn store(&self, key: LocatorKey, result: Result<Arc<ResolvedLocator>, Error>) {
        self.lock().store(key, result, Instant::now());
    }

    pub(crate) async fn resolve(&self, key: LocatorKey, url: String) -> Result<Arc<ResolvedLocator>, Error> {
        let now = Instant::now();
        let joined = {
            let state = self.lock();
            if let Some(Ok(found)) = state.peek(&key, now) {
                return Ok(found);
            }
            state.flights.get(&key).map(|flight| flight.shared.clone())
        };
        if let Some(shared) = joined {
            return shared.await;
        }
        match self.start(key.clone(), url, true) {
            Some(shared) => shared.await,
            None => {
                let state = self.lock();
                if let Some(entry) = state.entries.get(&key).filter(|entry| fresh(entry, Instant::now())) {
                    entry.result.clone()
                } else {
                    Err(Error::internal("locator resolution is not available"))
                }
            }
        }
    }

    /// Starts fetching `key` unless an answer is kept. A kept failure holds back only a speculative
    /// fetch: one asked for by a person or a trial (`retry_failed`) tries again.
    fn start(&self, key: LocatorKey, url: String, retry_failed: bool) -> Option<FlightFuture> {
        let host = Url::parse(&url).ok().and_then(|url| url.host_str().map(str::to_ascii_lowercase));
        let gate = host.map(|host| self.host_gate(&host));
        let now = Instant::now();
        let mut state = self.lock();
        if state.peek(&key, now).is_some_and(|kept| kept.is_ok() || !retry_failed) {
            return None;
        }
        if let Some(flight) = state.flights.get(&key) {
            return Some(flight.shared.clone());
        }
        let fetch = state.fetch.clone()?;
        let future = (fetch)(url);
        let run = async move {
            let _permit = match gate {
                Some(gate) => match tokio::time::timeout(PERMIT_FOR, gate.acquire_owned()).await {
                    Ok(Ok(permit)) => Some(permit),
                    Ok(Err(_)) => None,
                    Err(_) => {
                        return Err(Error::new(
                            ErrorCode::FetchFailed,
                            "could not fetch the .torrent file: no response in 8 seconds",
                        ));
                    }
                },
                None => None,
            };
            future.await
        };
        state.next_flight += 1;
        let id = state.next_flight;
        let weak = Arc::downgrade(&self.state);
        let store_key = key.clone();
        let wrapped = async move {
            let result = match run.await {
                Ok(found) => Ok(Arc::new(found)),
                Err(error) => Err(error),
            };
            let stored = result.clone();
            if let Some(state_arc) = weak.upgrade() {
                let mut state = state_arc.lock().unwrap_or_else(|e| e.into_inner());
                if state.flights.get(&store_key).is_some_and(|flight| flight.id == id) {
                    state.store(store_key.clone(), stored, Instant::now());
                    state.flights.remove(&store_key);
                }
            }
            result
        }
        .boxed()
        .shared();
        state.next_task += 1;
        let task_id = state.next_task;
        let task_weak = Arc::downgrade(&self.state);
        let task_shared = wrapped.clone();
        let task = tokio::spawn(async move {
            let _ = task_shared.await;
            if let Some(state_arc) = task_weak.upgrade() {
                let mut state = state_arc.lock().unwrap_or_else(|e| e.into_inner());
                state.tasks.remove(&task_id);
            }
        });
        state.tasks.insert(task_id, task.abort_handle());
        if !state.flights.contains_key(&key) && state.flights.len() >= MAX_FLIGHTS {
            if let Some(oldest) = state.flights.iter().min_by_key(|(_, flight)| flight.id).map(|(key, _)| key.clone())
                && let Some(old) = state.flights.remove(&oldest)
                && let Some(task) = old.task
                && let Some(abort) = state.tasks.remove(&task)
            {
                abort.abort();
            }
        }
        state.flights.insert(key, Flight { id, shared: wrapped.clone(), task: Some(task_id) });
        Some(wrapped)
    }

    fn host_gate(&self, host: &str) -> Arc<Semaphore> {
        let mut hosts = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if hosts.len() >= MAX_HOSTS && !hosts.contains_key(host) {
            hosts.clear();
        }
        hosts.entry(host.to_string()).or_insert_with(|| Arc::new(Semaphore::new(HOST_LIMIT))).clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn concurrent_lookups_share_one_fetch_and_a_failure_holds_back_only_speculative_fetches() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let cache = LocatorCache::new(move |url: String| {
            let calls = counted.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                if url.ends_with("bad") {
                    return Err(Error::new(ErrorCode::FetchFailed, "nope"));
                }
                Ok(ResolvedLocator {
                    hash: InfoHash::V1([1; 20]),
                    trackers: vec!["udp://tracker.example:80/announce".into()],
                    bytes: None,
                    magnet: Some("magnet:?xt=urn:btih:01".into()),
                })
            }
            .boxed()
        });
        let key = LocatorKey::canonical("knaben", "https://example.org/page");
        let (first, second) = tokio::join!(
            cache.resolve(key.clone(), "https://example.org/a".into()),
            cache.resolve(key.clone(), "https://example.org/a".into())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first.unwrap().hash, second.unwrap().hash);
        let bad = LocatorKey::canonical("knaben", "https://example.org/bad");
        assert!(cache.resolve(bad.clone(), "https://example.org/bad".into()).await.is_err());
        cache.want(bad.clone(), "https://example.org/bad".into());
        tokio::task::yield_now().await;
        assert_eq!(calls.load(Ordering::SeqCst), 2, "a search does not fetch a failure again soon");
        assert!(cache.resolve(bad, "https://example.org/bad".into()).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 3, "a fetch asked for on demand tries again");
    }

    #[test]
    fn a_page_key_keeps_its_link_and_an_opaque_key_does_not_keep_a_secret() {
        let page = LocatorKey::canonical("prowlarr", "https://example.org/t/1");
        assert_eq!(page.canonical, "https://example.org/t/1");
        let opaque = LocatorKey::opaque("prowlarr", "https://example.org/dl?apikey=secret");
        assert_ne!(opaque.canonical, page.canonical);
        assert!(!opaque.canonical.contains("secret"));
    }
}
