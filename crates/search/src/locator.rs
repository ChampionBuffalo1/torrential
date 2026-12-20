use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use sha1::{Digest, Sha1};
use tokio::sync::{Semaphore, watch};
use tokio::time::Instant;
use torrential_core::metrics::{self, LocatorCacheEvent};
use torrential_core::{Error, ErrorCode, InfoHash, LocatorId, TorrentId};
use url::Url;

use crate::flight::{FlightFuture, SingleFlight};
use crate::http::FetchError;
use crate::observation::hex;

/// How long a successful locator resolution is reused.
const KEPT_FOR: Duration = Duration::from_secs(30 * 60);
/// How long a failed locator fetch is remembered before trying again.
const FAILED_FOR: Duration = Duration::from_secs(60);
/// How long a queued fetch waits for its host's slot.
const PERMIT_FOR: Duration = Duration::from_secs(8);
const MAX_ENTRIES: usize = 512;
/// Total `.torrent` bytes kept across cached entries.
const MAX_BYTES: usize = 64 << 20;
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

type Resolution = Result<Arc<ResolvedLocator>, Error>;
type ResolutionFuture = FlightFuture<Resolution>;
type Fetcher = Arc<dyn Fn(String) -> BoxFuture<'static, Result<ResolvedLocator, Error>> + Send + Sync>;

struct Entry {
    at: Instant,
    result: Resolution,
}

struct State {
    entries: HashMap<LocatorKey, Entry>,
    flights: SingleFlight<LocatorKey, Resolution>,
    by_locator: HashMap<LocatorId, LocatorKey>,
    by_torrent: HashMap<TorrentId, LocatorKey>,
    changed: watch::Sender<u64>,
    bytes: usize,
    fetch: Option<Fetcher>,
}

impl State {
    fn new() -> State {
        State {
            entries: HashMap::new(),
            flights: SingleFlight::default(),
            by_locator: HashMap::new(),
            by_torrent: HashMap::new(),
            changed: watch::channel(0u64).0,
            bytes: 0,
            fetch: None,
        }
    }

    fn store(&mut self, key: LocatorKey, result: Resolution, now: Instant) {
        let existed = self.forget(&key);
        if !existed && self.entries.len() >= MAX_ENTRIES {
            let expired: Vec<LocatorKey> =
                self.entries.iter().filter(|(_, entry)| !fresh(entry, now)).map(|(key, _)| key.clone()).collect();
            for key in expired {
                self.forget(&key);
                metrics::locator_cache_event(LocatorCacheEvent::Expired);
            }
        }
        while !existed && self.entries.len() >= MAX_ENTRIES && self.evict_oldest() {}
        let bytes = entry_bytes(&result);
        while self.bytes.saturating_add(bytes) > MAX_BYTES && self.evict_oldest() {}
        let torrent = result.as_ref().ok().map(|found| found.hash.id());
        self.bytes += bytes;
        self.entries.insert(key.clone(), Entry { at: now, result });
        self.by_locator.insert(key.id, key.clone());
        if let Some(id) = torrent {
            self.by_torrent.insert(id, key);
        }
        self.changed.send_modify(|seen| *seen = seen.wrapping_add(1));
    }

    fn forget(&mut self, key: &LocatorKey) -> bool {
        let Some(entry) = self.entries.remove(key) else { return false };
        self.bytes = self.bytes.saturating_sub(entry_bytes(&entry.result));
        if self.by_locator.get(&key.id).is_some_and(|stored| stored == key) {
            self.by_locator.remove(&key.id);
        }
        if let Ok(found) = &entry.result
            && self.by_torrent.get(&found.hash.id()).is_some_and(|stored| stored == key)
        {
            self.by_torrent.remove(&found.hash.id());
        }
        true
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(oldest) = self.entries.iter().min_by_key(|(_, entry)| entry.at).map(|(key, _)| key.clone()) else {
            return false;
        };
        self.forget(&oldest);
        metrics::locator_cache_event(LocatorCacheEvent::Evicted);
        true
    }

    fn peek(&self, key: &LocatorKey, now: Instant) -> Option<Resolution> {
        self.entries.get(key).filter(|entry| fresh(entry, now)).map(|entry| entry.result.clone())
    }

    fn peek_locator(&self, id: &LocatorId, now: Instant) -> Option<Resolution> {
        let key = self.by_locator.get(id)?;
        self.peek(key, now)
    }
}

fn entry_bytes(result: &Resolution) -> usize {
    result.as_ref().ok().and_then(|found| found.bytes.as_ref()).map_or(0, |bytes| bytes.len())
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

    pub(crate) fn in_flight_for(&self, keys: &HashSet<LocatorKey>) -> bool {
        let state = self.lock();
        keys.iter().any(|key| state.flights.join(key).is_some())
    }

    pub(crate) fn peek(&self, key: &LocatorKey) -> Option<Resolution> {
        self.lock().peek(key, Instant::now())
    }

    pub(crate) fn resolved(&self, key: &LocatorKey) -> Option<Arc<ResolvedLocator>> {
        self.peek(key).and_then(Result::ok)
    }

    pub fn cached_by_locator(&self, id: &LocatorId) -> Option<Arc<ResolvedLocator>> {
        self.lock().peek_locator(id, Instant::now()).and_then(Result::ok)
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
                metrics::locator_cache_event(LocatorCacheEvent::Hit);
                return Ok(found);
            }
            state.flights.join(&key)
        };
        if let Some(shared) = joined {
            metrics::locator_cache_event(LocatorCacheEvent::SingleFlightJoin);
            return shared.await;
        }
        match self.start(key.clone(), url, true) {
            Some(shared) => shared.await,
            None => {
                let state = self.lock();
                if let Some(entry) = state.entries.get(&key).filter(|entry| fresh(entry, Instant::now())) {
                    if entry.result.is_err() {
                        metrics::locator_cache_event(LocatorCacheEvent::FailureHit);
                    }
                    entry.result.clone()
                } else {
                    Err(Error::internal("locator resolution is not available"))
                }
            }
        }
    }

    /// Starts fetching `key` unless an answer is kept. A kept failure holds back only a speculative
    /// fetch: one asked for by a person or a trial (`retry_failed`) tries again.
    fn start(&self, key: LocatorKey, url: String, retry_failed: bool) -> Option<ResolutionFuture> {
        let host = Url::parse(&url).ok().and_then(|url| url.host_str().map(str::to_ascii_lowercase));
        let gate = host.map(|host| self.host_gate(&host));
        let now = Instant::now();
        let mut state = self.lock();
        if let Some(kept) = state.peek(&key, now)
            && (kept.is_ok() || !retry_failed)
        {
            metrics::locator_cache_event(if kept.is_ok() {
                LocatorCacheEvent::Hit
            } else {
                LocatorCacheEvent::FailureHit
            });
            return None;
        }
        if let Some(shared) = state.flights.join(&key) {
            metrics::locator_cache_event(LocatorCacheEvent::SingleFlightJoin);
            return Some(shared);
        }
        let fetch = state.fetch.clone()?;
        metrics::locator_cache_event(LocatorCacheEvent::Miss);
        let future = (fetch)(url);
        let run = async move {
            let _permit = match gate {
                Some(gate) => match tokio::time::timeout(PERMIT_FOR, gate.acquire_owned()).await {
                    Ok(Ok(permit)) => Some(permit),
                    Ok(Err(_)) => None,
                    Err(_) => {
                        metrics::locator_cache_event(LocatorCacheEvent::PermitTimeout);
                        return Err(Error::new(
                            ErrorCode::FetchFailed,
                            format!(
                                "could not fetch the .torrent file: {}",
                                crate::fetch_reason(FetchError::Timeout(PERMIT_FOR))
                            ),
                        ));
                    }
                },
                None => None,
            };
            future.await
        };
        let weak = Arc::downgrade(&self.state);
        let store_key = key.clone();
        let shared = state.flights.start(key, MAX_FLIGHTS, |id| -> BoxFuture<'static, Resolution> {
            async move {
                let result = run.await.map(Arc::new);
                let stored = result.clone();
                if let Some(state_arc) = weak.upgrade() {
                    let mut state = state_arc.lock().unwrap_or_else(|e| e.into_inner());
                    if state.flights.finish(&store_key, id) {
                        state.store(store_key.clone(), stored, Instant::now());
                    }
                }
                result
            }
            .boxed()
        });
        Some(shared)
    }

    fn host_gate(&self, host: &str) -> Arc<Semaphore> {
        let mut hosts = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if hosts.len() >= MAX_HOSTS && !hosts.contains_key(host) {
            hosts.retain(|_, gate| Arc::strong_count(gate) > 1 || gate.available_permits() < HOST_LIMIT);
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
