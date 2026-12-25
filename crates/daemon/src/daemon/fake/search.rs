use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::mpsc;
use torrential_core::metrics::{self, FetchKind, FetchOutcome};
use torrential_core::{
    Error, ErrorCode, HexPrefix, Profile, Release, ReleaseId, SearchQuery, SearchResult, SourceOutcome, SourceReport,
};
use torrential_search::{
    CheckInfo, CheckPriority, CheckState, CheckStates, LocatorCache, ResolvedLocator, SearchConfig, Snapshot, rank,
};

use crate::daemon::BoxFuture;
use crate::daemon::search_port::{Fetched, Progress, RankFor, SavedLink, SearchPort};

/// A search that answers from a fixed catalog, each source after its own delay.
#[derive(Clone, Default)]
pub struct Search {
    state: Arc<Mutex<State>>,
    locators: LocatorCache,
}

#[derive(Default)]
struct State {
    catalog: Vec<Release>,
    torrents: BTreeMap<String, Vec<u8>>,
    magnets: BTreeMap<String, String>,
    delay: Duration,
    script: Vec<Source>,
    recent: Vec<Release>,
    searches: usize,
    /// The `.torrent` files fetched, by URL, in order.
    fetched: Vec<String>,
    /// The ones of `fetched` that could lead only to the public internet.
    public_fetched: Vec<String>,
    /// The profile the last answer was ranked for.
    ranked_for: Option<Profile>,
    reconfigured: Option<SearchConfig>,
    /// Check updates sent in the background after the sources answer.
    check_updates: Vec<(Duration, Release, CheckState)>,
    /// Releases whose first check state is still running and unverified.
    pending: Vec<ReleaseId>,
    /// Resolve locator catalog rows during a title search, as the real search does.
    resolve_locators: bool,
    /// Releases whose cached live count was dropped after a stall or failure.
    forgot: Vec<ReleaseId>,
}

struct Parts {
    catalog: Vec<Release>,
    script: Vec<Source>,
    delay: Duration,
    check_updates: Vec<(Duration, Release, CheckState)>,
    pending: Vec<ReleaseId>,
    resolve_locators: bool,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub after: Duration,
    pub failure: Option<SourceOutcome>,
}

impl Source {
    pub fn answers(name: &str, after_ms: u64) -> Self {
        Self { name: name.into(), after: Duration::from_millis(after_ms), failure: None }
    }

    pub fn fails(name: &str, after_ms: u64, failure: SourceOutcome) -> Self {
        Self { name: name.into(), after: Duration::from_millis(after_ms), failure: Some(failure) }
    }
}

impl Search {
    #[cfg(test)]
    pub fn new(catalog: Vec<Release>) -> Self {
        Self::scripted(catalog, vec![Source::answers("fake", 0)], BTreeMap::new())
    }

    pub fn scripted(catalog: Vec<Release>, mut script: Vec<Source>, torrents: BTreeMap<String, Vec<u8>>) -> Self {
        script.sort_by_key(|s| s.after);
        let state = Arc::new(Mutex::new(State {
            catalog,
            torrents,
            magnets: BTreeMap::new(),
            delay: Duration::ZERO,
            script,
            recent: Vec::new(),
            searches: 0,
            fetched: Vec::new(),
            public_fetched: Vec::new(),
            ranked_for: None,
            reconfigured: None,
            check_updates: Vec::new(),
            pending: Vec::new(),
            resolve_locators: false,
            forgot: Vec::new(),
        }));
        let weak = Arc::downgrade(&state);
        let fetch = move |url: String| -> BoxFuture<'static, Result<ResolvedLocator, Error>> {
            let weak = weak.clone();
            Box::pin(async move { fake_locator_fetch(weak, url).await })
        };
        let locators = LocatorCache::new(fetch);
        Search { state, locators }
    }

    #[cfg(test)]
    pub fn searches(&self) -> usize {
        self.state.lock().unwrap().searches
    }

    #[cfg(test)]
    pub fn fetched(&self) -> Vec<String> {
        self.state.lock().unwrap().fetched.clone()
    }

    #[cfg(test)]
    pub fn public_fetched(&self) -> Vec<String> {
        self.state.lock().unwrap().public_fetched.clone()
    }

    #[cfg(test)]
    pub fn ranked_for(&self) -> Option<Profile> {
        self.state.lock().unwrap().ranked_for.clone()
    }

    /// The sources the last change set, if any.
    #[cfg(test)]
    pub fn reconfigured(&self) -> Option<SearchConfig> {
        self.state.lock().unwrap().reconfigured.clone()
    }

    #[cfg(test)]
    pub fn serve_torrent(&self, url: &str, bytes: Vec<u8>) {
        self.state.lock().unwrap().torrents.insert(url.to_string(), bytes);
    }

    #[cfg(test)]
    pub fn serve_magnet(&self, url: &str, uri: &str) {
        self.state.lock().unwrap().magnets.insert(url.to_string(), uri.to_string());
    }

    #[cfg(test)]
    pub fn set_delay(&self, delay: Duration) {
        self.state.lock().unwrap().delay = delay;
    }

    #[cfg(test)]
    pub fn resolve_locators(&self) {
        self.state.lock().unwrap().resolve_locators = true;
    }

    #[cfg(test)]
    pub fn script_check(&self, after: Duration, release: Release, state: CheckState) {
        self.state.lock().unwrap().check_updates.push((after, release, state));
    }

    /// Keeps `release`'s check running and unverified when the sources answer.
    #[cfg(test)]
    pub fn hold_check(&self, release: &Release) {
        self.state.lock().unwrap().pending.push(release.id);
    }

    #[cfg(test)]
    pub fn forgotten(&self) -> Vec<ReleaseId> {
        self.state.lock().unwrap().forgot.clone()
    }

    fn parts(&self) -> Parts {
        let mut state = self.state.lock().unwrap();
        state.searches += 1;
        Parts {
            catalog: state.catalog.clone(),
            script: state.script.clone(),
            delay: state.delay,
            check_updates: state.check_updates.clone(),
            pending: state.pending.clone(),
            resolve_locators: state.resolve_locators,
        }
    }

    fn remember(&self, result: SearchResult) -> SearchResult {
        let mut state = self.state.lock().unwrap();
        state.recent.retain(|r| !result.releases.iter().any(|n| n.id == r.id));
        state.recent.splice(0..0, result.releases.iter().cloned());
        state.ranked_for = Some(result.query.profile.clone());
        result
    }
}

fn compose(
    catalog: &[Release],
    answered: &[Source],
    query: SearchQuery,
    profile: Profile,
    elapsed: Duration,
) -> SearchResult {
    let words: Vec<String> = query.text.split_whitespace().map(str::to_lowercase).collect();
    // A title's search keeps its releases in the catalog's order, each with what of it it holds
    // and how its swarm stands, and drops a dead swarm as the real search does.
    let found = |r: &Release| match &query.wanted {
        Some(wanted) => {
            let span = Some(wanted.fit(&r.name)?.span);
            let swarm = Some(rank::swarm(r.seeders, r.sources.iter().any(|s| torrential_search::lawful(s)))?);
            Some(Release { span, swarm, ..r.clone() })
        }
        None => words.iter().all(|w| r.name.to_lowercase().contains(w.as_str())).then(|| r.clone()),
    };
    let matches = |r: &Release| found(r).is_some();
    let listed_by = |r: &Release, source: &Source| r.sources.first() == Some(&source.name);
    let sources = answered
        .iter()
        .map(|source| {
            let outcome = source.failure.clone().unwrap_or_else(|| SourceOutcome::Ok {
                results: catalog.iter().filter(|r| listed_by(r, source) && matches(r)).count() as u32,
            });
            SourceReport { source: source.name.clone(), outcome, elapsed_ms: source.after.as_millis() as u32 }
        })
        .collect();
    let matching: Vec<Release> = catalog
        .iter()
        .filter(|r| answered.iter().any(|s| s.failure.is_none() && listed_by(r, s)))
        .filter_map(found)
        .collect();
    let total = matching.len() as u32;
    let releases = matching.into_iter().take(query.limit as usize).collect();
    let query = SearchQuery { profile, ..query };
    SearchResult { query, releases, total, hidden_adult: 0, sources, elapsed_ms: elapsed.as_millis() as u32 }
}

fn uncheckable_info(release: &Release) -> CheckInfo {
    CheckInfo::from_live(CheckState::Uncheckable, release.live, release.live.is_none(), false)
}

fn check_info(state: CheckState, release: &Release) -> CheckInfo {
    let trusted = state == CheckState::Positive || (state == CheckState::Uncheckable && release.live.is_none());
    CheckInfo::from_live(state, release.live, trusted, false)
}

fn base_checks(result: &SearchResult, pending: &[ReleaseId]) -> CheckStates {
    result
        .releases
        .iter()
        .map(|release| {
            let info = if pending.contains(&release.id) {
                CheckInfo { state: CheckState::Counting, verified: false, network_down: false }
            } else {
                uncheckable_info(release)
            };
            (release.id, info)
        })
        .collect()
}

impl SearchPort for Search {
    fn search_stream<'a>(
        &'a self,
        query: SearchQuery,
        rank_for: RankFor,
        progress: mpsc::UnboundedSender<Progress>,
        _priority: CheckPriority,
    ) -> BoxFuture<'a, Result<Snapshot, Error>> {
        Box::pin(async move {
            let Parts { catalog, script, delay, check_updates, pending, resolve_locators } = self.parts();
            let mut catalog = catalog;
            if resolve_locators && query.wanted.is_some() {
                for release in &mut catalog {
                    if matches!(release.id, ReleaseId::Locator(_))
                        && let Ok(Some(found)) = SearchPort::resolve_locator(self, release.clone()).await
                    {
                        release.id = ReleaseId::Torrent(found.hash.id());
                    }
                }
            }
            tokio::time::sleep(delay).await;
            let started = tokio::time::Instant::now();
            for answered in 1..script.len() {
                tokio::time::sleep_until(started + script[answered - 1].after).await;
                let partial = compose(
                    &catalog,
                    &script[..answered],
                    query.clone(),
                    rank_for.as_ref()(),
                    delay + started.elapsed(),
                );
                let result = self.remember(partial);
                let waiting = script[answered..].iter().map(|s| s.name.clone()).collect();
                let checks = base_checks(&result, &pending);
                let _ = progress.send(Progress { result, pending: waiting, checks, check_only: false });
            }
            if let Some(last) = script.last() {
                tokio::time::sleep_until(started + last.after).await;
            }
            let live = compose(&catalog, &script, query, rank_for.as_ref()(), delay + started.elapsed());
            let result = self.remember(live.clone());
            let checks = base_checks(&result, &pending);
            if !check_updates.is_empty() {
                let fake = self.clone();
                let mut live = live;
                let mut states = checks.clone();
                tokio::spawn(async move {
                    for (after, release, state) in check_updates {
                        tokio::time::sleep(after).await;
                        let id = release.id;
                        let info = check_info(state, &release);
                        if let Some(slot) = live.releases.iter_mut().find(|r| r.id == id) {
                            *slot = release;
                        } else {
                            live.releases.push(release);
                        }
                        states.insert(id, info);
                        let checks: CheckStates = live
                            .releases
                            .iter()
                            .map(|r| (r.id, states.get(&r.id).copied().unwrap_or_else(|| uncheckable_info(r))))
                            .collect();
                        let result = fake.remember(live.clone());
                        let _ = progress.send(Progress { result, pending: Vec::new(), checks, check_only: true });
                    }
                });
            }
            Ok(Snapshot { result, checks })
        })
    }

    fn fetch_torrent(&self, url: String) -> BoxFuture<'_, Result<Fetched, Error>> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.fetched.push(url.clone());
            if let Some(uri) = state.magnets.get(&url) {
                return Ok(Fetched::Magnet(uri.clone()));
            }
            state.torrents.get(&url).cloned().map(Fetched::Torrent).ok_or_else(|| {
                Error::new(ErrorCode::FetchFailed, "could not fetch the .torrent file: HTTP 404")
                    .with_hint("try the magnet link instead")
            })
        })
    }

    fn fetch_public_torrent(&self, url: String) -> BoxFuture<'_, Result<Fetched, Error>> {
        self.state.lock().unwrap().public_fetched.push(url.clone());
        self.fetch_torrent(url)
    }

    fn find(&self, prefix: &HexPrefix) -> Vec<Release> {
        self.state.lock().unwrap().recent.iter().filter(|r| prefix.matches(&r.id)).cloned().collect()
    }

    fn torrent_url(&self, release: &Release) -> Result<Option<String>, Error> {
        Ok(release.torrent_url.clone())
    }

    fn saved_link(&self, _: &ReleaseId) -> Option<SavedLink> {
        None
    }

    fn restore(&self, saved: Vec<(Release, Option<SavedLink>)>) {
        let mut state = self.state.lock().unwrap();
        for (release, _) in saved {
            if !state.recent.iter().any(|r| r.id == release.id) {
                state.recent.push(release);
            }
        }
    }

    fn locators(&self) -> LocatorCache {
        self.locators.clone()
    }

    fn resolve_locator(&self, release: Release) -> BoxFuture<'_, Result<Option<Arc<ResolvedLocator>>, Error>> {
        Box::pin(async move {
            let Some(url) = release.torrent_url.clone() else { return Ok(None) };
            let source = release.sources.first().cloned().unwrap_or_default();
            let own = release.info_url.as_deref();
            self.locators.resolve_url(&source, own, url).await.map(Some)
        })
    }

    fn reconfigure(&self, config: &SearchConfig) -> Result<(), Error> {
        self.state.lock().unwrap().reconfigured = Some(config.clone());
        Ok(())
    }

    fn forget_live(&self, id: ReleaseId) {
        self.state.lock().unwrap().forgot.push(id);
    }
}

async fn fake_locator_fetch(state: Weak<Mutex<State>>, url: String) -> Result<ResolvedLocator, Error> {
    let started = std::time::Instant::now();
    let result = fake_locator_load(state, url);
    let outcome = match &result {
        Ok(found) if found.magnet.is_some() => FetchOutcome::MagnetRedirect,
        Ok(_) => FetchOutcome::Ok,
        Err(error) if torrential_search::timed_out(error) => FetchOutcome::Timeout,
        Err(_) => FetchOutcome::Failed,
    };
    metrics::torrent_fetch(FetchKind::LocatorTorrent, outcome, started.elapsed().as_secs_f64());
    result
}

fn fake_locator_load(state: Weak<Mutex<State>>, url: String) -> Result<ResolvedLocator, Error> {
    let state = state.upgrade().ok_or_else(|| Error::internal("the fake search is gone"))?;
    let mut state = state.lock().unwrap();
    state.fetched.push(url.clone());
    if let Some(uri) = state.magnets.get(&url).cloned() {
        let magnet = crate::daemon::magnet::parse(&uri)?;
        return Ok(ResolvedLocator { hash: magnet.info_hash, trackers: Vec::new(), bytes: None, magnet: Some(uri) });
    }
    let Some(bytes) = state.torrents.get(&url).cloned() else {
        return Err(Error::new(ErrorCode::FetchFailed, "could not fetch the .torrent file: HTTP 404")
            .with_hint("try the magnet link instead"));
    };
    drop(state);
    let metainfo = super::parse(&bytes)?;
    Ok(ResolvedLocator { hash: metainfo.info_hash, trackers: Vec::new(), bytes: Some(Arc::new(bytes)), magnet: None })
}
