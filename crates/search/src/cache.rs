use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use torrential_core::metrics::{self, CacheEvent, SearchCached, SearchOutcome};
use torrential_core::{HexPrefix, Release, ReleaseId};

use crate::assemble::Answer;
use crate::observation::Observation;
use crate::sources::{Failure, SavedLink};

/// Knaben's CDN caches searches for the same five minutes.
const TTL: Duration = Duration::from_secs(5 * 60);
/// How long a title's source answer is served without asking the source again.
const TITLE_TTL: Duration = Duration::from_secs(15 * 60);
/// How long a title's source answer is served stale while one refresh runs.
const TITLE_STALE: Duration = Duration::from_secs(2 * 60 * 60);
/// How long a failed source answer is remembered.
const FAILURE_TTL: Duration = Duration::from_secs(3 * 60);
const MAX_ANSWERS: usize = 512;
const MAX_FLIGHTS: usize = 512;
const MAX_RECENT: usize = 2048;

/// Each source's answer to a query, and every release a search returned, so a
/// short ID from a search resolves later.
///
/// Answers are kept per source and before filtering: a later search with the same
/// words reuses every source that answered, applies its own filters, sort, and
/// limit. A failed source is asked again once its failure is a few minutes old.
/// Clones share one cache, so it can outlive a `Search` rebuilt from new config.
///
/// Answers stay in memory only, and live counts reset with the process.
#[derive(Clone, Default)]
pub struct ResultCache {
    state: Arc<Mutex<State>>,
    locators: crate::locator::LocatorCache,
}

type FlightFuture = Shared<BoxFuture<'static, FetchedAnswer>>;

#[derive(Default)]
struct State {
    answers: HashMap<AnswerKey, Entry>,
    flights: HashMap<AnswerKey, Flight>,
    tasks: HashMap<u64, AbortHandle>,
    recent: HashMap<ReleaseId, Recent>,
    seq: u64,
    next_flight: u64,
    next_task: u64,
}

struct Entry {
    at: Instant,
    stored: Stored,
}

enum Stored {
    Rows(Arc<Vec<Observation>>),
    Failed(Failure),
}

struct Flight {
    id: u64,
    shared: FlightFuture,
    task: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct FetchedAnswer {
    pub answer: Answer,
    pub complete: bool,
}

impl Drop for State {
    fn drop(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
    }
}

struct Recent {
    seq: u64,
    release: Release,
    saved: Option<SavedLink>,
}

enum Cached {
    Hit(Arc<Vec<Observation>>),
    Stale(Arc<Vec<Observation>>),
    Failed(Failure),
    Expired,
    Missing,
}

impl State {
    fn trim(&mut self) {
        if self.recent.len() > MAX_RECENT {
            let mut seqs: Vec<u64> = self.recent.values().map(|r| r.seq).collect();
            seqs.sort_unstable();
            let cutoff = seqs[seqs.len() - MAX_RECENT];
            self.recent.retain(|_, r| r.seq >= cutoff);
        }
    }

    fn insert(&mut self, release: Release, saved: Option<SavedLink>) {
        self.seq += 1;
        self.recent.insert(release.id, Recent { seq: self.seq, release, saved });
    }

    fn put_answer(&mut self, key: AnswerKey, entry: Entry, now: Instant) {
        if !self.answers.contains_key(&key) && self.answers.len() >= MAX_ANSWERS {
            self.answers.retain(|key, entry| !expired(key, entry, now));
        }
        while !self.answers.contains_key(&key) && self.answers.len() >= MAX_ANSWERS {
            let Some(oldest) = self.answers.iter().min_by_key(|(_, entry)| entry.at).map(|(key, _)| key.clone()) else {
                break;
            };
            self.answers.remove(&oldest);
        }
        self.answers.insert(key, entry);
    }

    fn store_fetched(&mut self, key: &AnswerKey, fetched: FetchedAnswer, now: Instant) {
        let FetchedAnswer { answer, complete } = fetched;
        if !complete {
            return;
        }
        match answer {
            Answer::Fresh(rows) | Answer::Cached(rows) => {
                self.put_answer(key.clone(), Entry { at: now, stored: Stored::Rows(rows) }, now);
            }
            Answer::Failed(failure) => {
                let good = self.answers.get(key).is_some_and(|entry| matches!(&entry.stored, Stored::Rows(_)));
                if !good {
                    self.put_answer(key.clone(), Entry { at: now, stored: Stored::Failed(failure) }, now);
                }
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct AnswerKey {
    pub source: String,
    pub scope: String,
    pub text: String,
    pub adult: bool,
    /// A title's search, whose answers also list the items' files.
    pub title: bool,
}

fn fresh_for(key: &AnswerKey) -> Duration {
    if key.title { TITLE_TTL } else { TTL }
}

fn expired(key: &AnswerKey, entry: &Entry, now: Instant) -> bool {
    let age = now.saturating_duration_since(entry.at);
    match &entry.stored {
        Stored::Rows(_) => {
            if key.title {
                age >= TITLE_STALE
            } else {
                age >= TTL
            }
        }
        Stored::Failed(_) => age >= FAILURE_TTL,
    }
}

fn record_search_finished(source: &str, answer: &Answer, cached: bool, elapsed: Duration) {
    let outcome = match answer {
        Answer::Fresh(_) | Answer::Cached(_) => SearchOutcome::Ok,
        Answer::Failed(failure) => SearchOutcome::of(&failure.outcome()),
    };
    if cached {
        metrics::search_finished(source, outcome, SearchCached::Cached, 0.0);
    } else {
        metrics::search_finished(source, outcome, SearchCached::Fresh, elapsed.as_secs_f64());
    }
}

impl ResultCache {
    pub fn new() -> ResultCache {
        ResultCache::default()
    }

    /// The locator resolution cache sharing this cache's lifetime.
    pub fn locators(&self) -> crate::locator::LocatorCache {
        self.locators.clone()
    }

    /// Releases from recent searches whose ID starts with `prefix`, newest first.
    /// More than one match means the prefix is ambiguous.
    ///
    /// Unlike a `SearchResult`, these keep links from private sources, which can
    /// carry a Torznab API key or a tracker passkey: they are for downloading,
    /// not for printing.
    pub fn find(&self, prefix: &HexPrefix) -> Vec<Release> {
        let state = self.lock();
        let mut found: Vec<&Recent> = state.recent.values().filter(|r| prefix.matches(&r.release.id)).collect();
        found.sort_by_key(|r| std::cmp::Reverse(r.seq));
        found.into_iter().map(|r| r.release.clone()).collect()
    }

    /// The private `.torrent` link of a recent release, without its API key, for an engine to
    /// save. `None` when its link is public, or it has none.
    pub fn saved_link(&self, id: &ReleaseId) -> Option<SavedLink> {
        self.lock().recent.get(id)?.saved.clone()
    }

    /// One source's answer, from the cache when usable or from `fetch`, with one
    /// fetch at a time per answer. A stale title answer is served while one
    /// refresh runs in the background.
    pub(crate) async fn lookup(
        &self,
        key: AnswerKey,
        fresh: bool,
        fetch: BoxFuture<'static, FetchedAnswer>,
    ) -> (Answer, bool) {
        let now = Instant::now();
        let mut fetch = Some(fetch);
        let plan = {
            let mut state = self.lock();
            if !fresh {
                let cached = match state.answers.get(&key) {
                    Some(entry) => {
                        let age = now.saturating_duration_since(entry.at);
                        match &entry.stored {
                            Stored::Rows(rows) if age < fresh_for(&key) => Cached::Hit(rows.clone()),
                            Stored::Rows(rows) if key.title && age < TITLE_STALE => Cached::Stale(rows.clone()),
                            Stored::Rows(_) => Cached::Expired,
                            Stored::Failed(failure) if age < FAILURE_TTL => Cached::Failed(failure.clone()),
                            Stored::Failed(_) => Cached::Expired,
                        }
                    }
                    None => Cached::Missing,
                };
                match cached {
                    Cached::Hit(rows) => {
                        metrics::title_cache_event(CacheEvent::Hit);
                        record_search_finished(&key.source, &Answer::Cached(rows.clone()), true, Duration::ZERO);
                        return (Answer::Cached(rows), true);
                    }
                    Cached::Stale(rows) => {
                        metrics::title_cache_event(CacheEvent::StaleServe);
                        if !state.flights.contains_key(&key) {
                            let fetch = fetch.take().expect("a fetch for a background refresh");
                            metrics::title_cache_event(CacheEvent::RefreshStart);
                            let _ = self.start_flight(&mut state, &key, fetch, true);
                        }
                        record_search_finished(&key.source, &Answer::Cached(rows.clone()), true, Duration::ZERO);
                        return (Answer::Cached(rows), true);
                    }
                    Cached::Failed(failure) => {
                        metrics::title_cache_event(CacheEvent::Hit);
                        let answer = Answer::Failed(failure);
                        record_search_finished(&key.source, &answer, true, Duration::ZERO);
                        return (answer, true);
                    }
                    Cached::Expired => {
                        state.answers.remove(&key);
                        metrics::title_cache_event(CacheEvent::Invalidation);
                    }
                    Cached::Missing => {}
                }
            } else if state.answers.contains_key(&key) {
                metrics::title_cache_event(CacheEvent::Invalidation);
            }
            let joined = state.flights.get(&key).map(|flight| flight.shared.clone());
            let (shared, leader) = if let Some(shared) = joined {
                metrics::title_cache_event(CacheEvent::SingleFlightJoin);
                (shared, false)
            } else {
                if !fresh {
                    metrics::title_cache_event(CacheEvent::Miss);
                }
                let fetch = fetch.take().expect("a fetch for a new lookup");
                (self.start_flight(&mut state, &key, fetch, false), true)
            };
            (shared, leader)
        };
        let (shared, leader) = plan;
        let fetched = shared.await;
        if leader {
            (fetched.answer, false)
        } else {
            let answer = match fetched.answer {
                Answer::Fresh(rows) => Answer::Cached(rows),
                Answer::Failed(failure) => Answer::Failed(failure),
                Answer::Cached(rows) => Answer::Cached(rows),
            };
            record_search_finished(&key.source, &answer, true, Duration::ZERO);
            (answer, true)
        }
    }

    #[cfg(test)]
    pub(crate) fn store(&self, key: AnswerKey, rows: Arc<Vec<Observation>>, now: Instant) {
        let mut state = self.lock();
        state.put_answer(key, Entry { at: now, stored: Stored::Rows(rows) }, now);
    }

    /// Remembers what an earlier engine process saved, newest first, so their IDs
    /// still resolve. Call it before the first search: it never replaces a release
    /// this cache already holds. Shown releases carry no private links, and saved
    /// links carry no key.
    pub fn restore(&self, saved: Vec<(Release, Option<SavedLink>)>) {
        let mut state = self.lock();
        for (release, link) in saved.into_iter().rev() {
            if !state.recent.contains_key(&release.id) {
                state.insert(release, link);
            }
        }
        state.trim();
    }

    pub(crate) fn remember(&self, releases: Vec<(Release, Option<SavedLink>)>) {
        let mut state = self.lock();
        for (release, saved) in releases {
            state.insert(release, saved);
        }
        state.trim();
    }

    fn start_flight(
        &self,
        state: &mut State,
        key: &AnswerKey,
        fetch: BoxFuture<'static, FetchedAnswer>,
        background: bool,
    ) -> FlightFuture {
        state.next_flight += 1;
        let id = state.next_flight;
        let weak = Arc::downgrade(&self.state);
        let store_key = key.clone();
        let source = key.source.clone();
        let wrapped = async move {
            let began = Instant::now();
            let fetched = fetch.await;
            let elapsed = began.elapsed();
            record_search_finished(&source, &fetched.answer, false, elapsed);
            if background {
                metrics::title_cache_event(CacheEvent::RefreshDone);
                metrics::title_cache_refresh_duration(elapsed.as_secs_f64());
            }
            if let Some(state_arc) = weak.upgrade() {
                let mut state = state_arc.lock().unwrap_or_else(|e| e.into_inner());
                let superseded = state.flights.get(&store_key).is_some_and(|flight| flight.id != id);
                if !superseded {
                    state.store_fetched(&store_key, fetched.clone(), Instant::now());
                }
                if state.flights.get(&store_key).is_some_and(|flight| flight.id == id) {
                    state.flights.remove(&store_key);
                }
            }
            fetched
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
        if !state.flights.contains_key(key) && state.flights.len() >= MAX_FLIGHTS {
            if let Some(oldest) = state.flights.iter().min_by_key(|(_, flight)| flight.id).map(|(key, _)| key.clone())
                && let Some(old) = state.flights.remove(&oldest)
                && let Some(task) = old.task
                && let Some(abort) = state.tasks.remove(&task)
            {
                abort.abort();
            }
        }
        state.flights.insert(key.clone(), Flight { id, shared: wrapped.clone(), task: Some(task_id) });
        wrapped
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::sync::Notify;

    use super::*;
    use crate::observation::Identity;

    fn rows(name: &str) -> Arc<Vec<Observation>> {
        let hash = crate::observation::infohash(&"ab".repeat(20)).unwrap();
        Arc::new(vec![Observation::new(Identity::Hash { hash, torrent_url: None }, name).unwrap()])
    }

    fn key(title: bool) -> AnswerKey {
        AnswerKey {
            source: "knaben".into(),
            scope: "https://api.knaben.org/".into(),
            text: "ubuntu".into(),
            adult: false,
            title,
        }
    }

    fn fetched(name: &str) -> FetchedAnswer {
        FetchedAnswer { answer: Answer::Fresh(rows(name)), complete: true }
    }

    fn ready(name: &str) -> BoxFuture<'static, FetchedAnswer> {
        futures_util::future::ready(fetched(name)).boxed()
    }

    fn counted(calls: &Arc<AtomicUsize>, name: &str) -> BoxFuture<'static, FetchedAnswer> {
        let calls = calls.clone();
        let name = name.to_string();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            FetchedAnswer { answer: Answer::Fresh(rows(&name)), complete: true }
        }
        .boxed()
    }

    fn gated(calls: &Arc<AtomicUsize>, gate: &Arc<Notify>, name: &str) -> BoxFuture<'static, FetchedAnswer> {
        let calls = calls.clone();
        let gate = gate.clone();
        let name = name.to_string();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            gate.notified().await;
            FetchedAnswer { answer: Answer::Fresh(rows(&name)), complete: true }
        }
        .boxed()
    }

    fn row_name(answer: &Answer) -> &str {
        match answer {
            Answer::Fresh(rows) | Answer::Cached(rows) => rows[0].name(),
            Answer::Failed(_) => panic!("a failed answer"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn generic_answers_expire_after_five_minutes() {
        let cache = ResultCache::new();
        let key = key(false);
        cache.store(key.clone(), rows("old"), Instant::now());
        let (answer, cached) = cache.lookup(key.clone(), false, ready("ignored")).await;
        assert!(cached);
        assert!(matches!(answer, Answer::Cached(rows) if rows[0].name() == "old"));
        tokio::time::advance(Duration::from_secs(301)).await;
        let (answer, cached) = cache.lookup(key, false, ready("new")).await;
        assert!(!cached);
        assert!(matches!(answer, Answer::Fresh(rows) if rows[0].name() == "new"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_title_answer_is_fresh_for_fifteen_minutes() {
        let cache = ResultCache::new();
        let key = key(true);
        let (_, cached) = cache.lookup(key.clone(), false, ready("first")).await;
        assert!(!cached);
        tokio::time::advance(Duration::from_secs(14 * 60)).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let (answer, cached) = cache.lookup(key, false, counted(&calls, "second")).await;
        assert!(cached);
        assert_eq!(row_name(&answer), "first");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "a fresh title answer does not ask the source");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stale_title_answer_is_served_while_one_refresh_runs() {
        let cache = ResultCache::new();
        let key = key(true);
        cache.store(key.clone(), rows("old"), Instant::now());
        tokio::time::advance(Duration::from_secs(16 * 60)).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        for _ in 0..2 {
            let (answer, cached) = cache
                .lookup(key.clone(), false, gated(&calls, &gate, "new"))
                .now_or_never()
                .expect("stale served at once");
            assert!(cached);
            assert_eq!(row_name(&answer), "old");
        }
        for _ in 0..10 {
            if calls.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one background refresh for stale lookups");
        let (answer, cached) =
            cache.lookup(key.clone(), false, gated(&calls, &gate, "new")).now_or_never().expect("stale served at once");
        assert!(cached);
        assert_eq!(row_name(&answer), "old");
        tokio::task::yield_now().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no second refresh while one runs");
        gate.notify_one();
        let mut refreshed = false;
        for _ in 0..100 {
            tokio::task::yield_now().await;
            if let Some((answer, true)) = cache.lookup(key.clone(), false, gated(&calls, &gate, "new")).now_or_never()
                && row_name(&answer) == "new"
            {
                refreshed = true;
                break;
            }
        }
        assert!(refreshed, "the background refresh replaced the stale answer");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_background_refresh_keeps_the_stale_answer() {
        let cache = ResultCache::new();
        let key = key(true);
        cache.store(key.clone(), rows("old"), Instant::now());
        tokio::time::advance(Duration::from_secs(16 * 60)).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let fail = {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                FetchedAnswer { answer: Answer::Failed(Failure::Timeout), complete: true }
            }
            .boxed()
        };
        let (answer, cached) = cache.lookup(key.clone(), false, fail).await;
        assert!(cached);
        assert_eq!(row_name(&answer), "old");
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let (answer, cached) = cache.lookup(key, false, ready("unused")).await;
        assert!(cached);
        assert!(matches!(answer, Answer::Cached(rows) if rows[0].name() == "old"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_answer_is_remembered_until_fresh_or_expiry() {
        let cache = ResultCache::new();
        let key = key(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let fail = {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                FetchedAnswer { answer: Answer::Failed(Failure::Timeout), complete: true }
            }
            .boxed()
        };
        let (answer, cached) = cache.lookup(key.clone(), false, fail).await;
        assert!(!cached);
        assert!(matches!(answer, Answer::Failed(Failure::Timeout)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let (answer, cached) = cache.lookup(key.clone(), false, counted(&calls, "unused")).await;
        assert!(cached);
        assert!(matches!(answer, Answer::Failed(Failure::Timeout)));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "a remembered failure does not wait on the source");
        let (answer, cached) = cache.lookup(key.clone(), true, counted(&calls, "fresh")).await;
        assert!(!cached);
        assert_eq!(row_name(&answer), "fresh");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let expired = AnswerKey { text: "debian".into(), ..key };
        let fail = {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                FetchedAnswer { answer: Answer::Failed(Failure::Http(503)), complete: true }
            }
            .boxed()
        };
        let (answer, _) = cache.lookup(expired.clone(), false, fail).await;
        assert!(matches!(answer, Answer::Failed(Failure::Http(503))));
        tokio::time::advance(Duration::from_secs(3 * 60)).await;
        let (answer, cached) = cache.lookup(expired, false, counted(&calls, "retried")).await;
        assert!(!cached);
        assert_eq!(row_name(&answer), "retried");
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_identical_lookups_ask_the_source_once() {
        let cache = ResultCache::new();
        let key = key(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let first = {
            let cache = cache.clone();
            let key = key.clone();
            let fetch = gated(&calls, &gate, "shared");
            tokio::spawn(async move { cache.lookup(key, false, fetch).await })
        };
        let second = {
            let cache = cache.clone();
            let key = key.clone();
            let fetch = gated(&calls, &gate, "shared");
            tokio::spawn(async move { cache.lookup(key, false, fetch).await })
        };
        for _ in 0..10 {
            tokio::task::yield_now().await;
            if calls.load(Ordering::SeqCst) == 1 {
                break;
            }
        }
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one source query for identical waiters");
        gate.notify_one();
        let (first, second) = tokio::join!(first, second);
        let first = first.unwrap();
        let second = second.unwrap();
        assert!(first.1 ^ second.1, "one waiter ran the fetch and the other joined it");
        assert_eq!(row_name(&first.0), "shared");
        assert_eq!(row_name(&second.0), "shared");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
