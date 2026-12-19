//! Turns a [`SearchQuery`] into a [`SearchResult`]: every selected source runs at
//! once under the query's deadline, listings merge by torrent, and one ranking
//! orders them, so a human and an agent see the same list.
//!
//! The engine process owns one [`Search`] and one [`ResultCache`]. Search never
//! starts a download.

mod assemble;
mod cache;
pub mod catalog;
mod classify;
mod dates;
mod flight;
mod http;
mod imdb;
pub mod indexers;
mod live;
mod locator;
mod metainfo;
mod observation;
pub mod rank;
mod redirect;
pub mod segments;
mod sources;
mod store;
pub mod subtitles;
mod terms;
mod web_seeds;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use futures_util::future::{BoxFuture, Shared};
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};
use torrential_core::metrics::{self, FetchKind, FetchOutcome};
use torrential_core::{Error, ErrorCode, Profile, Release, ReleaseId, SearchQuery, SearchResult, text};
use url::Url;

use crate::assemble::{Answer, Linked, MergeContext, Merged, Run, vet};
pub use crate::cache::ResultCache;
use crate::cache::{AnswerKey, FetchedAnswer};
pub use crate::http::Fetched;
use crate::http::{FetchError, Http};
use crate::live::Checks;
pub use crate::live::{CheckInfo, CheckPriority, CheckState, Dht};
use crate::locator::LocatorKey;
pub use crate::locator::{LocatorCache, ResolvedLocator};
use crate::rank::SaturationBuckets;
use crate::sources::{Ctx, Failure, Source, Stores, archive_org};
pub use crate::sources::{SavedLink, builtin, lawful};
use crate::terms::Terms;
pub use crate::web_seeds::WebSeeds;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchConfig {
    /// Where archive.org's lists of its items' files are kept between processes. `None` writes
    /// nothing to disk.
    pub cache_dir: Option<PathBuf>,
    /// Searched after the built-in sources, in this order.
    pub torznab: Vec<TorznabConfig>,
    /// Replacement base URLs for built-in sources, by source name, such as a
    /// mirror. torrential never adds mirrors on its own.
    pub endpoints: BTreeMap<String, String>,
    /// Sources never searched, by name. A query that names one fails.
    pub disabled: Vec<String>,
    /// How many of the top results have their swarm counted by its trackers and the DHT before
    /// the final ranking. 0 ranks by the indexers' counts alone.
    pub live_checks: usize,
    /// Where archive.org's items of a title that is not in the public domain rank.
    pub archive_org: ArchiveOrg,
}

/// Where archive.org's items of a title rank, unless they are in the public domain, which always
/// rank by their own merits.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveOrg {
    /// With every other source.
    On,
    /// After every other source.
    #[default]
    Last,
    /// Not at all.
    Off,
}

/// What a source's trackers and indexer counts are worth. Only a public source's trackers may be
/// shown or scraped; a private source's counts can be trusted; an unknown source gets neither.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    Public,
    Private,
    #[default]
    Unknown,
}

impl Privacy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Unknown => "unknown",
        }
    }
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            cache_dir: None,
            torznab: Vec::new(),
            endpoints: BTreeMap::new(),
            disabled: Vec::new(),
            live_checks: SearchConfig::LIVE_CHECKS,
            archive_org: ArchiveOrg::default(),
        }
    }
}

impl SearchConfig {
    pub const LIVE_CHECKS: usize = 5;
}

/// A Jackett, Prowlarr, or bitmagnet Torznab endpoint, such as
/// `http://127.0.0.1:9117/api/v2.0/indexers/all/results/torznab/api`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TorznabConfig {
    /// The `--source` name: lowercase letters, digits, `-`, `_`, and `.`.
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    /// An explicit override; unresolved Prowlarr syncs stay unknown until their lookup succeeds.
    #[serde(default)]
    pub privacy: Privacy,
}

impl fmt::Debug for TorznabConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TorznabConfig")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("privacy", &self.privacy)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct SourceInfo {
    pub name: String,
    /// A catalog of content its publishers share, ranked ahead of general indexes.
    pub lawful: bool,
}

/// What is known of each shown release's live check, by release ID.
pub type CheckStates = HashMap<ReleaseId, CheckInfo>;

/// A search under way, with answers merged and ranked like the final result.
/// Pending sources follow the query's source order, or authority order when it
/// names none.
#[derive(Clone, PartialEq, Debug)]
pub struct Progress {
    pub result: SearchResult,
    pub pending: Vec<String>,
    /// The check state of each release in `result`.
    pub checks: CheckStates,
    /// True when only live checks changed since the last update.
    pub check_only: bool,
}

/// A finished search's results and check states.
#[derive(Clone, PartialEq, Debug)]
pub struct Snapshot {
    pub result: SearchResult,
    pub checks: CheckStates,
}

#[derive(Clone)]
pub struct Search {
    inner: Arc<Inner>,
}

struct Inner {
    http: Http,
    /// For the redirects of a torrent's web seeds, which must not lead inside.
    seeds: Http,
    links: Http,
    /// The sources a search may use, which [`Search::reconfigure`] replaces whole.
    registry: RwLock<Arc<Registry>>,
    stores: Stores,
    cache: ResultCache,
    /// archive.org's answers about an item's servers, asked for as its `.torrent` file was fetched,
    /// so a download of it starts from those servers.
    servers: Mutex<VecDeque<Servers>>,
    checks: Checks,
    locators: LocatorCache,
    buckets: SaturationBuckets,
    archive_org: ArchiveOrg,
}

struct Registry {
    enabled: Vec<Arc<Source>>,
    disabled: Vec<String>,
}

impl Registry {
    fn new(config: &SearchConfig) -> Result<Registry, Error> {
        Ok(Registry { enabled: sources::registry(config)?, disabled: config.disabled.clone() })
    }
}

type Lookup = Shared<BoxFuture<'static, Result<Vec<String>, Error>>>;

/// One item's lookup of its servers, begun at `asked`.
struct Servers {
    identifier: String,
    asked: Instant,
    lookup: Lookup,
}

/// How long live checks keep running for a search after its sources have answered.
const BACKGROUND_CHECKS_FOR: Duration = Duration::from_secs(60);
/// Lookups begun with a `.torrent` fetch whose download has not started yet.
const SERVERS_KEPT: usize = 8;
/// How long a lookup's answer is used for a download that starts after it.
const SERVERS_FOR: Duration = Duration::from_secs(60);

impl Search {
    /// Fails with `usage` when the config names an unknown source or a bad URL.
    pub fn new(config: &SearchConfig, cache: ResultCache) -> Result<Search, Error> {
        let http = Http::new().map_err(no_client)?;
        let inner = Arc::new(Inner::new(config, cache, http)?);
        inner.set_locator_fetch();
        Ok(Search { inner })
    }

    /// The results this search keeps for later lookups by ID.
    pub fn cache(&self) -> &ResultCache {
        &self.inner.cache
    }

    /// The locator resolution cache shared with the daemon's downloads.
    pub fn locators(&self) -> LocatorCache {
        self.inner.locators.clone()
    }

    /// Resolves a locator release to its hash and trackers, using the shared cache. `None` when
    /// the release has no locator link this search can resolve.
    pub async fn resolve_locator(&self, release: &Release) -> Result<Option<Arc<ResolvedLocator>>, Error> {
        match release.id {
            ReleaseId::Torrent(id) => return Ok(self.inner.locators.cached_by_torrent(&id)),
            ReleaseId::Locator(id) => {
                if let Some(found) = self.inner.locators.cached_by_locator(&id) {
                    return Ok(Some(found));
                }
            }
        }
        let Some((key, url)) = self.inner.locator_target(release)? else { return Ok(None) };
        self.inner.locators.resolve(key, url).await.map(Some)
    }

    /// The web-seed lookup for downloads. It shares this search's lookups, so the servers of an
    /// archive.org item asked for with its `.torrent` are not asked for again.
    pub fn web_seeds(&self) -> WebSeeds {
        WebSeeds(self.inner.clone())
    }

    /// Counts swarms on the DHT through `dht`, where their trackers do not answer.
    pub fn set_dht(&self, dht: Dht) {
        self.inner.checks.set_dht(dht);
    }

    /// Drops a release's cached live count and remembered swarm bucket after its torrent stalled
    /// or failed, so the next search checks it again.
    pub fn forget_live(&self, id: ReleaseId) {
        self.inner.checks.forget(id);
        self.inner.buckets.forget(id);
    }

    /// Whether every source that listed a release is a known private tracker.
    pub fn known_private(&self, sources: &[String]) -> bool {
        if sources.is_empty() {
            return false;
        }
        let registry = self.inner.registry();
        sources.iter().all(|name| {
            registry
                .enabled
                .iter()
                .find(|source| source.meta.name == *name)
                .is_some_and(|source| source.meta.tracker_privacy == Privacy::Private)
        })
    }

    /// Every enabled source, most authoritative first.
    pub fn sources(&self) -> Vec<SourceInfo> {
        let registry = self.inner.registry();
        registry.enabled.iter().map(|s| SourceInfo { name: s.meta.name.clone(), lawful: s.meta.lawful }).collect()
    }

    /// Searches the Torznab indexers and leaves out the sources `config` names from now on. Searches
    /// under way finish with the sources they started with. Fails with `usage`, and changes nothing,
    /// when the config names an unknown source or a bad URL.
    pub fn reconfigure(&self, config: &SearchConfig) -> Result<(), Error> {
        let registry = Arc::new(Registry::new(config)?);
        *self.inner.registry.write().unwrap_or_else(|e| e.into_inner()) = registry;
        Ok(())
    }

    /// Returns by the query's deadline, ranked for the query's profile. A source that has
    /// not answered by then is reported as `timeout`. Fails with `providers_unavailable`
    /// when no source answered, and with `usage` for a query without words or an unknown
    /// source.
    pub async fn search(&self, query: &SearchQuery) -> Result<SearchResult, Error> {
        let profile = query.profile.clone();
        self.search_with_checks(query, move || profile.clone(), |_| {}, CheckPriority::Background)
            .await
            .map(|snapshot| snapshot.result)
    }

    /// Searches the sources, also answering each shown release's check state. Checks start at
    /// `priority`, ranked for what `rank_for` returns each time results change, so a profile that
    /// becomes known during the search applies. Calls `progress` each time sources answer while
    /// others are still pending, when every source has answered, and when live checks land.
    /// Answers that arrive together make one call. A query with a wanted title searches each of
    /// the title's queries at every source, and a source is pending until all have answered.
    pub async fn search_with_checks(
        &self,
        query: &SearchQuery,
        rank_for: impl Fn() -> Profile + Send + Sync + 'static,
        progress: impl FnMut(Progress) + Send + 'static,
        priority: CheckPriority,
    ) -> Result<Snapshot, Error> {
        let started = Instant::now();
        let texts: Vec<Terms> = match &query.wanted {
            Some(wanted) => wanted.queries().iter().map(|text| Terms::parse(text)).collect(),
            None => vec![Terms::parse(&query.text)],
        };
        if texts.iter().any(Terms::is_empty) {
            return Err(
                Error::new(ErrorCode::Usage, "a search needs at least one word").with_hint("torrential search <words>")
            );
        }
        // The first query's words weigh relevance, since it names the title most fully.
        let terms = &texts[0];
        let cache = &self.inner.cache;
        let rank_for: Arc<dyn Fn() -> Profile + Send + Sync> = Arc::new(rank_for);
        let progress: Box<dyn FnMut(Progress) + Send> = Box::new(progress);
        let progress = Arc::new(Mutex::new(progress));
        let mut selected = self.select(&query.sources)?;
        if query.wanted.is_some() {
            selected.retain(|source| source.video);
        }
        let lookups = selected.iter().flat_map(|source| texts.iter().map(move |terms| (source, terms))).enumerate();
        let lookups = lookups.map(|(index, (source, terms))| {
            let key = AnswerKey {
                source: source.meta.name.clone(),
                scope: source.scope(),
                text: terms.text().to_string(),
                adult: query.adult,
                title: query.wanted.is_some(),
                timeout_ms: query.timeout_ms,
            };
            let fresh = query.fresh;
            let meta = source.meta.clone();
            let inner = &self.inner;
            let fetch = move || {
                let http = inner.http.detached();
                let stores = inner.stores.clone();
                let source = Arc::clone(source);
                let terms = (*terms).clone();
                let query = (*query).clone();
                let timeout = Duration::from_millis(query.timeout_ms.into());
                async move {
                    let run = async move {
                        let started = Instant::now();
                        let deadline = started + timeout;
                        let ctx = Ctx {
                            http: &http,
                            stores: &stores,
                            terms: &terms,
                            adult: query.adult,
                            wanted: query.wanted.as_ref(),
                            started,
                            deadline,
                            partial: AtomicBool::new(false),
                        };
                        let rows = timeout_at(deadline, source.search(&ctx)).await.unwrap_or(Err(Failure::Timeout));
                        let answer = match rows.and_then(|rows| vet(&terms, rows)) {
                            Ok(rows) => Answer::Fresh(Arc::new(rows)),
                            Err(failure) => Answer::Failed(failure),
                        };
                        FetchedAnswer { answer, complete: !ctx.partial.load(Ordering::Relaxed) }
                    };
                    AssertUnwindSafe(run).catch_unwind().await.unwrap_or_else(|_| FetchedAnswer {
                        answer: Answer::Failed(Failure::BadResponse("the source adapter crashed".into())),
                        complete: false,
                    })
                }
                .boxed()
            };
            async move {
                let (answer, cached) = cache.lookup(key, fresh, fetch).await;
                let elapsed = if cached { 0 } else { millis(started.elapsed()) };
                (index, Run { source: meta, answer, elapsed_ms: elapsed })
            }
        });
        // By source, then by text, so runs merge in the same order however they finish.
        let mut lookups: FuturesUnordered<_> = lookups.collect();
        let mut runs: Vec<Option<Run>> = vec![None; selected.len() * texts.len()];
        let checks = &self.inner.checks;
        let locators = &self.inner.locators;
        let archive_org = self.inner.archive_org;
        let mut landed = checks.subscribe();
        let mut locator_landed = locators.subscribe();
        let mut last_states: Option<CheckStates> = None;
        let mut last_result: Option<SearchResult> = None;
        while !lookups.is_empty() {
            let (mut answer, mut check_landing, mut locator_landing): (
                Option<Option<(usize, Run)>>,
                Option<bool>,
                bool,
            ) = (None, None, false);
            tokio::select! {
                biased;
                next = lookups.next() => answer = Some(next),
                changed = landed.changed(), if last_states.is_some() => check_landing = Some(changed.is_ok()),
                changed = locator_landed.changed(), if last_states.is_some() => {
                    if changed.is_err() {
                        break;
                    }
                    locator_landing = true;
                }
            }
            if check_landing.is_some() || locator_landing {
                if check_landing == Some(false) {
                    break;
                }
                let answered_runs: Vec<Run> = runs.iter().flatten().cloned().collect();
                let elapsed = millis(started.elapsed());
                let Merged { result, linked, states, .. } = MergeContext {
                    query,
                    terms,
                    runs: &answered_runs,
                    checks,
                    locators,
                    buckets: &self.inner.buckets,
                    archive_org,
                    priority,
                }
                .merge(rank_for(), elapsed);
                let changed = last_states.as_ref() != Some(&states)
                    || last_result.as_ref().is_none_or(|last| result_changed(last, &result));
                if last_states.is_some() && changed {
                    cache.remember(self.inner.saved_links(linked));
                    let pending: Vec<String> = selected
                        .iter()
                        .zip(runs.chunks(texts.len()))
                        .filter(|(_, runs)| runs.iter().any(Option::is_none))
                        .map(|(s, _)| s.meta.name.clone())
                        .collect();
                    last_states = Some(states.clone());
                    last_result = Some(result.clone());
                    emit(&progress, Progress { result, pending, checks: states, check_only: true });
                }
                continue;
            }
            let Some(answer) = answer else { break };
            if let Some((index, run)) = answer {
                runs[index] = Some(run);
            }
            // Coalesce answers that arrived together before ranking them.
            while let Some(Some((index, run))) = lookups.next().now_or_never() {
                runs[index] = Some(run);
            }
            if !lookups.is_empty() {
                let answered_runs: Vec<Run> = runs.iter().flatten().cloned().collect();
                let elapsed = millis(started.elapsed());
                let Merged { result, linked, states, .. } = MergeContext {
                    query,
                    terms,
                    runs: &answered_runs,
                    checks,
                    locators,
                    buckets: &self.inner.buckets,
                    archive_org,
                    priority,
                }
                .merge(rank_for(), elapsed);
                cache.remember(self.inner.saved_links(linked));
                let pending: Vec<String> = selected
                    .iter()
                    .zip(runs.chunks(texts.len()))
                    .filter(|(_, runs)| runs.iter().any(Option::is_none))
                    .map(|(s, _)| s.meta.name.clone())
                    .collect();
                last_states = Some(states.clone());
                last_result = Some(result.clone());
                emit(&progress, Progress { result, pending, checks: states, check_only: false });
            }
        }
        let runs: Vec<Run> = runs.into_iter().flatten().collect();
        if query.wanted.is_some() {
            let elapsed = millis(started.elapsed());
            let before_locator = locators.version();
            let Merged { result, linked, states, covered } = MergeContext {
                query,
                terms,
                runs: &runs,
                checks,
                locators,
                buckets: &self.inner.buckets,
                archive_org,
                priority,
            }
            .merge(rank_for(), elapsed)
            .checked()?;
            cache.remember(self.inner.saved_links(linked));
            let snapshot = Snapshot { result, checks: states };
            let locator_changed = locators.version() != before_locator;
            let keys = locator_keys(&runs);
            if !covered || locators.in_flight_for(&keys) || locator_changed {
                let inner = Arc::downgrade(&self.inner);
                let query = query.clone();
                let terms = terms.clone();
                let runs = runs.clone();
                let rank_for = rank_for.clone();
                let progress = progress.clone();
                tokio::spawn(background(
                    inner,
                    query,
                    rank_for,
                    terms,
                    runs,
                    started,
                    archive_org,
                    priority,
                    progress,
                    snapshot.clone(),
                    landed,
                    locators.subscribe(),
                ));
            }
            return Ok(snapshot);
        }
        let background_end = started + Duration::from_millis(query.timeout_ms.into()) + live::WITHIN;
        loop {
            let elapsed = millis(started.elapsed());
            let Merged { result, linked, states, covered } = MergeContext {
                query,
                terms,
                runs: &runs,
                checks,
                locators,
                buckets: &self.inner.buckets,
                archive_org,
                priority,
            }
            .merge(rank_for(), elapsed);
            let changed = last_states.as_ref() != Some(&states);
            let checking =
                !covered || last_states.as_ref().is_some_and(|last| last.values().any(|info| info.in_flight()));
            if changed && checking {
                cache.remember(self.inner.saved_links(linked));
                emit(
                    &progress,
                    Progress { result, pending: Vec::new(), checks: states.clone(), check_only: last_states.is_some() },
                );
                last_states = Some(states);
            }
            if covered || Instant::now() >= background_end {
                break;
            }
            tokio::select! {
                changed = landed.changed() => if changed.is_err() { break; },
                () = tokio::time::sleep_until(background_end) => break,
            }
        }
        let elapsed = millis(started.elapsed());
        let Merged { result, linked, states, .. } = MergeContext {
            query,
            terms,
            runs: &runs,
            checks,
            locators,
            buckets: &self.inner.buckets,
            archive_org,
            priority,
        }
        .merge(rank_for(), elapsed)
        .checked()?;
        cache.remember(self.inner.saved_links(linked));
        Ok(Snapshot { result, checks: states })
    }

    /// The `.torrent` link to download `release` from: its own, or the one an earlier engine
    /// process saved for it, with the current API key of the source that issued it. Fails with
    /// `usage` when that link needs a key and its source is gone or has none.
    pub fn torrent_url(&self, release: &Release) -> Result<Option<String>, Error> {
        if release.torrent_url.is_some() {
            return Ok(release.torrent_url.clone());
        }
        let Some(saved) = self.inner.cache.saved_link(&release.id) else { return Ok(None) };
        let name = &saved.source;
        let needs_key = |why: &str, hint: String| {
            Error::new(
                ErrorCode::Usage,
                format!("this result's .torrent link needs an API key for the {name} indexer, which {why}"),
            )
            .with_hint(format!("{hint}, or search again"))
        };
        let registry = self.inner.registry();
        let Some(source) = registry.enabled.iter().find(|s| s.meta.name == *name) else {
            return Err(if registry.disabled.contains(name) {
                let hint = format!(
                    "remove {name} from sources.disabled in the torrential config and run torrential engine stop"
                );
                needs_key("is disabled", hint)
            } else {
                needs_key("is not configured", format!("add {name} back with torrential indexers add"))
            });
        };
        let url = source.link(&saved).ok_or_else(|| {
            needs_key("has none", format!("give {name} its key with torrential indexers add <its address> --key <key>"))
        })?;
        Ok(Some(url))
    }

    /// The `.torrent` file at `url`, or the magnet link it leads to. `url` may be a private link
    /// from [`ResultCache::find`], so errors never quote it.
    pub async fn fetch_torrent(&self, url: &str) -> Result<Fetched, Error> {
        const WITHIN: Duration = Duration::from_secs(20);
        let url = torrent_url(url)?;
        if let Some(item) = self.inner.registry().enabled.iter().find_map(|s| s.archive_item_of_link(&url)) {
            self.inner.ask_servers(item);
        }
        fetch_torrent_bytes(&self.inner.links, &url, Instant::now() + WITHIN).await
    }

    fn select(&self, names: &[String]) -> Result<Vec<Arc<Source>>, Error> {
        let registry = self.inner.registry();
        let all = &registry.enabled;
        if names.is_empty() {
            return Ok(all.clone());
        }
        let mut chosen: Vec<Arc<Source>> = Vec::new();
        for name in names {
            let Some(source) = all.iter().find(|s| s.meta.name.eq_ignore_ascii_case(name.trim())) else {
                if let Some(off) = registry.disabled.iter().find(|d| d.eq_ignore_ascii_case(name.trim())) {
                    return Err(Error::new(ErrorCode::Usage, format!("source {off:?} is disabled"))
                        .with_hint("remove it from sources.disabled in the torrential config"));
                }
                let known: Vec<&str> = all.iter().map(|s| s.meta.name.as_str()).collect();
                return Err(Error::new(ErrorCode::Usage, format!("unknown source {name:?}"))
                    .with_hint(format!("available sources: {}", known.join(", "))));
            };
            if !chosen.iter().any(|c| Arc::ptr_eq(c, source)) {
                chosen.push(source.clone());
            }
        }
        Ok(chosen)
    }
}

impl Inner {
    fn new(config: &SearchConfig, cache: ResultCache, http: Http) -> Result<Inner, Error> {
        let seeds = Http::public(http::USER_AGENT, redirect::policy()).map_err(no_client)?;
        let links = Http::unfollowed(http::USER_AGENT).map_err(no_client)?;
        let registry = RwLock::new(Arc::new(Registry::new(config)?));
        let stores = Stores::new(config.cache_dir.clone());
        let checks = Checks::new(config.live_checks, seeds.detached());
        let locators = cache.locators();
        let archive_org = config.archive_org;
        Ok(Inner {
            http,
            seeds,
            links,
            registry,
            stores,
            cache,
            servers: Mutex::default(),
            checks,
            locators,
            buckets: SaturationBuckets::default(),
            archive_org,
        })
    }

    fn set_locator_fetch(self: &Arc<Self>) {
        let locator_http = self.links.detached();
        let weak = Arc::downgrade(self);
        self.locators.set_fetch(move |url: String| -> BoxFuture<'static, Result<ResolvedLocator, Error>> {
            let http = locator_http.detached();
            let weak = weak.clone();
            async move {
                let ask = move |url: &Url| {
                    if let Some(inner) = weak.upgrade() {
                        let registry = inner.registry();
                        if let Some(item) = registry.enabled.iter().find_map(|source| source.archive_item_of_link(url))
                        {
                            inner.ask_servers(item);
                        }
                    }
                };
                fetch_locator(http, url, ask).await
            }
            .boxed()
        });
    }

    fn registry(&self) -> Arc<Registry> {
        self.registry.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The canonical cache key and current fetch link of a locator release, using its saved link
    /// so a rotated API key is put back in.
    fn locator_target(&self, release: &Release) -> Result<Option<(LocatorKey, String)>, Error> {
        let ReleaseId::Locator(expected) = release.id else { return Ok(None) };
        let registry = self.registry();
        let saved = self.cache.saved_link(&release.id);
        let mut names = release.sources.clone();
        if let Some(saved) = &saved
            && !names.contains(&saved.source)
        {
            names.push(saved.source.clone());
        }
        for name in names {
            let Some(source) = registry.enabled.iter().find(|source| source.meta.name == name) else {
                continue;
            };
            let saved_here = saved.as_ref().filter(|saved| saved.source == name);
            // The link as the source gave it comes first, as `torrent_url` fetches it.
            let raw_url = match (&release.torrent_url, saved_here.and_then(|saved| source.link(saved))) {
                (Some(raw), _) => raw.clone(),
                (None, Some(url)) => url,
                (None, None) => continue,
            };
            let mut candidates = Vec::new();
            if let Some(page) = release.info_url.as_deref() {
                candidates.push(LocatorKey::canonical(&name, page));
            }
            match source.save_link(&raw_url) {
                Some(saved) => candidates.push(LocatorKey::canonical(&name, &saved.url)),
                None if source.meta.links_secret => candidates.push(LocatorKey::opaque(&name, &raw_url)),
                None => candidates.push(LocatorKey::canonical(&name, &raw_url)),
            }
            let key = candidates.iter().find(|key| key.id == expected).cloned().or_else(|| candidates.first().cloned());
            if let Some(key) = key {
                return Ok(Some((key, raw_url)));
            }
        }
        Ok(None)
    }

    /// Starts asking archive.org for `item`'s servers, for a download of it that may start soon.
    fn ask_servers(&self, item: archive_org::Item) {
        let identifier = item.identifier().to_string();
        let lookup = servers(&self.http, item);
        let mut kept = self.servers.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|s| s.identifier != identifier);
        if kept.len() == SERVERS_KEPT {
            kept.pop_front();
        }
        kept.push_back(Servers { identifier, asked: Instant::now(), lookup });
    }

    /// The lookup of `item`'s servers begun lately with its `.torrent` fetch, taken so a later
    /// download asks again.
    fn asked_servers(&self, item: &archive_org::Item) -> Option<Lookup> {
        let mut kept = self.servers.lock().unwrap_or_else(|e| e.into_inner());
        let at = kept.iter().position(|s| s.identifier == item.identifier())?;
        let taken = kept.remove(at)?;
        (taken.asked.elapsed() < SERVERS_FOR).then_some(taken.lookup)
    }

    fn saved_links(&self, linked: Vec<Linked>) -> Vec<(Release, Option<SavedLink>)> {
        let registry = self.registry();
        linked
            .into_iter()
            .map(|(release, private)| {
                let saved = private.and_then(|name| {
                    let source = registry.enabled.iter().find(|s| s.meta.name == name)?;
                    source.save_link(release.torrent_url.as_deref()?)
                });
                (release, saved)
            })
            .collect()
    }
}

const TORRENT_CAP: usize = 16 << 20;
const TORRENT_HINT: &str = "check the network connection, or download by magnet link";

fn torrent_url(url: &str) -> Result<Url, Error> {
    Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| Error::new(ErrorCode::InvalidRef, "a .torrent URL must start with http:// or https://"))
}

/// Fetches a `.torrent` file or the magnet link it redirects to. A private tracker may count each
/// request as a grab.
async fn fetch_torrent_bytes(http: &Http, url: &Url, deadline: Instant) -> Result<Fetched, Error> {
    let body = http.torrent(url, TORRENT_CAP, deadline).await;
    body.map_err(|e| {
        Error::new(ErrorCode::FetchFailed, format!("could not fetch the .torrent file: {}", fetch_reason(e)))
            .with_hint(TORRENT_HINT)
    })
}

/// Fetches and parses a locator's `.torrent` file with a shorter deadline than a download's own
/// fetch, or reads the magnet link it redirects to.
async fn fetch_locator(
    http: Http,
    url: String,
    on_archive: impl FnOnce(&Url) + Send,
) -> Result<ResolvedLocator, Error> {
    const WITHIN: Duration = Duration::from_secs(8);
    let started = Instant::now();
    let deadline = started + WITHIN;
    let outcome = async {
        let url = torrent_url(&url).map_err(|error| (error, FetchOutcome::Failed))?;
        on_archive(&url);
        let fetched = fetch_torrent_bytes(&http, &url, deadline).await.map_err(|error| {
            let outcome = if timed_out(&error) { FetchOutcome::Timeout } else { FetchOutcome::Failed };
            (error, outcome)
        })?;
        match fetched {
            Fetched::Torrent(bytes) => match crate::metainfo::torrent(&bytes) {
                Some(torrent) => Ok((
                    ResolvedLocator {
                        hash: torrent.hash,
                        trackers: torrent.trackers,
                        bytes: Some(Arc::new(bytes)),
                        magnet: None,
                    },
                    FetchOutcome::Ok,
                )),
                None => Err((
                    Error::new(ErrorCode::InvalidTorrent, "the .torrent response was not a valid torrent file")
                        .with_hint(TORRENT_HINT),
                    FetchOutcome::Failed,
                )),
            },
            Fetched::Magnet(uri) => match crate::observation::parse_magnet(&uri) {
                Some(magnet) => Ok((
                    ResolvedLocator { hash: magnet.hash, trackers: magnet.trackers, bytes: None, magnet: Some(uri) },
                    FetchOutcome::MagnetRedirect,
                )),
                None => Err((
                    Error::new(ErrorCode::InvalidTorrent, "the .torrent link led to an invalid magnet link")
                        .with_hint(TORRENT_HINT),
                    FetchOutcome::Failed,
                )),
            },
        }
    }
    .await;
    let (result, outcome) = match outcome {
        Ok((found, outcome)) => (Ok(found), outcome),
        Err((error, outcome)) => (Err(error), outcome),
    };
    metrics::torrent_fetch(FetchKind::LocatorTorrent, outcome, started.elapsed().as_secs_f64());
    result
}

/// How [`fetch_reason`] begins a timeout, so [`timed_out`] can tell one apart.
const NO_RESPONSE: &str = "no response in";

/// Whether `error` is a fetch that gave up waiting for an answer.
pub fn timed_out(error: &Error) -> bool {
    error.code == ErrorCode::FetchFailed && error.message.contains(NO_RESPONSE)
}

fn fetch_reason(e: FetchError) -> String {
    match e {
        FetchError::Timeout(waited) => match waited.as_secs_f64().round() as u64 {
            1 => format!("{NO_RESPONSE} 1 second"),
            seconds => format!("{NO_RESPONSE} {seconds} seconds"),
        },
        FetchError::Status(status) => format!("HTTP {status}"),
        FetchError::Connect(reason) | FetchError::Decode(reason) => text::truncate(&text::sanitize(&reason), 160),
        FetchError::TooLarge(cap) => format!("larger than {} MiB", cap >> 20),
    }
}

fn emit(progress: &Arc<Mutex<Box<dyn FnMut(Progress) + Send>>>, update: Progress) {
    let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
    (&mut **progress)(update);
}

/// Keeps ranking and caching a title's results as its background checks land, until its checked
/// candidates are covered or the background cap passes.
#[allow(clippy::too_many_arguments)]
async fn background(
    inner: Weak<Inner>,
    query: SearchQuery,
    rank_for: Arc<dyn Fn() -> Profile + Send + Sync>,
    terms: Terms,
    runs: Vec<Run>,
    started: Instant,
    archive_org: ArchiveOrg,
    priority: CheckPriority,
    progress: Arc<Mutex<Box<dyn FnMut(Progress) + Send>>>,
    mut last: Snapshot,
    mut landed: watch::Receiver<u64>,
    mut locator_landed: watch::Receiver<u64>,
) {
    let end = started + BACKGROUND_CHECKS_FOR;
    let keys = locator_keys(&runs);
    loop {
        let Some(inner) = inner.upgrade() else { break };
        let elapsed = millis(started.elapsed());
        let Merged { result, linked, states, covered } = MergeContext {
            query: &query,
            terms: &terms,
            runs: &runs,
            checks: &inner.checks,
            locators: &inner.locators,
            buckets: &inner.buckets,
            archive_org,
            priority,
        }
        .merge(rank_for(), elapsed);
        if last.checks != states || result_changed(&last.result, &result) {
            inner.cache.remember(inner.saved_links(linked));
            last = Snapshot { result: result.clone(), checks: states.clone() };
            emit(&progress, Progress { result, pending: Vec::new(), checks: states, check_only: true });
        }
        let finishing = covered && !inner.locators.in_flight_for(&keys);
        drop(inner);
        if finishing || Instant::now() >= end {
            break;
        }
        tokio::select! {
            changed = landed.changed() => if changed.is_err() { break; },
            changed = locator_landed.changed() => if changed.is_err() { break; },
            () = tokio::time::sleep_until(end) => break,
        }
    }
}

fn locator_keys(runs: &[Run]) -> HashSet<LocatorKey> {
    let mut keys = HashSet::new();
    for run in runs {
        match &run.answer {
            Answer::Fresh(rows) | Answer::Cached(rows) => {
                keys.extend(rows.iter().filter_map(|row| row.locator.clone()));
            }
            Answer::Failed(_) => {}
        }
    }
    keys
}

fn result_changed(last: &SearchResult, result: &SearchResult) -> bool {
    last.query != result.query
        || last.releases != result.releases
        || last.total != result.total
        || last.hidden_adult != result.hidden_adult
        || last.sources != result.sources
}

fn millis(d: Duration) -> u32 {
    u32::try_from(d.as_millis()).unwrap_or(u32::MAX)
}

/// Asks archive.org for `item`'s servers on a task of its own, so the answer comes however long the
/// caller takes to wait for it.
fn servers(http: &Http, item: archive_org::Item) -> Lookup {
    let http = http.detached();
    let task = tokio::spawn(async move { item.mirrors(&http).await });
    let joined = task.map(|joined| joined.unwrap_or_else(|e| Err(Error::internal(format!("the lookup stopped: {e}")))));
    joined.boxed().shared()
}

fn no_client(e: reqwest::Error) -> Error {
    Error::internal(format!("cannot build the HTTP client: {e}"))
}

/// Runs one source the way a search does, with a 60-second deadline, and returns
/// every response body it received by URL, plus how the source fared. The
/// `record` example writes these as test fixtures.
#[doc(hidden)]
pub async fn record(config: &SearchConfig, source: &str, query: &str) -> Result<(String, http::Recorded), Error> {
    let inner = Inner::new(config, ResultCache::new(), Http::recording().map_err(no_client)?)?;
    let registry = inner.registry();
    let source = registry
        .enabled
        .iter()
        .find(|s| s.meta.name == source)
        .ok_or_else(|| Error::new(ErrorCode::Usage, format!("unknown source {source:?}")))?;
    let terms = Terms::parse(query);
    let ctx = Ctx {
        http: &inner.http,
        stores: &inner.stores,
        terms: &terms,
        adult: false,
        wanted: None,
        started: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(60),
        partial: AtomicBool::new(false),
    };
    let outcome = match source.search(&ctx).await {
        Ok(rows) => format!("{} rows", rows.len()),
        Err(failure) => format!("{failure:?}"),
    };
    Ok((outcome, inner.http.take_recorded()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::AnswerKey;
    use crate::observation::{Identity, Observation, Peers, infohash};
    use torrential_core::{Live, TorrentId};

    #[tokio::test(start_paused = true)]
    async fn a_check_landing_wakes_a_search_after_its_sources_answered() {
        let cache = ResultCache::new();
        let config = SearchConfig { live_checks: 1, ..SearchConfig::default() };
        let search = Search::new(&config, cache.clone()).unwrap();
        let registry = search.inner.registry();
        let source = registry.enabled.iter().find(|s| s.meta.name == "apibay").unwrap();
        let hash = infohash(&"ab".repeat(20)).unwrap();
        let id = hash.id();
        let mut row = Observation::new(Identity::Hash { hash, torrent_url: None }, "Ubuntu 24.04 Desktop").unwrap();
        row.peers = Some(Peers { seeders: 20, leechers: None });
        let key = AnswerKey {
            source: "apibay".into(),
            scope: source.scope(),
            text: "ubuntu".into(),
            adult: false,
            title: false,
            timeout_ms: 6000,
        };
        cache.store(key, Arc::new(vec![row]), tokio::time::Instant::now());

        let called = Arc::new(tokio::sync::Notify::new());
        let (ready_tx, ready_rx) = tokio::sync::watch::channel(false);
        let dht: Dht = {
            let called = called.clone();
            let ready = ready_rx.clone();
            Arc::new(move |_: TorrentId| -> BoxFuture<'static, Option<u32>> {
                called.notify_one();
                let mut ready = ready.clone();
                Box::pin(async move {
                    let _ = ready.wait_for(|ready| *ready).await;
                    Some(7)
                })
            })
        };
        search.set_dht(dht);

        let query = SearchQuery { sources: vec!["apibay".into()], ..SearchQuery::new("ubuntu") };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let running = {
            let search = search.clone();
            let query = query.clone();
            tokio::spawn(async move {
                let profile = query.profile.clone();
                search
                    .search_with_checks(
                        &query,
                        move || profile.clone(),
                        move |update| {
                            let _ = tx.send(update);
                        },
                        CheckPriority::Background,
                    )
                    .await
            })
        };

        let answered = rx.recv().await.unwrap();
        assert!(answered.pending.is_empty());
        assert!(!answered.check_only);
        assert_eq!(answered.checks.get(&ReleaseId::Torrent(id)).map(|info| info.state), Some(CheckState::Counting));
        assert_eq!(answered.result.releases[0].live, None);

        called.notified().await;
        ready_tx.send(true).unwrap();
        let landed = rx.recv().await.unwrap();
        assert!(landed.check_only);
        assert_eq!(landed.checks.get(&ReleaseId::Torrent(id)).map(|info| info.state), Some(CheckState::Positive));
        assert_eq!(landed.result.releases[0].live, Some(Live::Dht { peers: 7 }));
        assert_eq!((landed.result.releases[0].seeders, landed.result.releases[0].leechers), (Some(7), None));

        let snapshot = running.await.unwrap().unwrap();
        assert_eq!(snapshot.checks.get(&ReleaseId::Torrent(id)).map(|info| info.state), Some(CheckState::Positive));
        assert_eq!(snapshot.result.releases[0].live, Some(Live::Dht { peers: 7 }));
    }

    #[tokio::test]
    async fn a_locator_redirect_to_a_magnet_yields_hash_and_trackers_without_metainfo() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let hash = "0123456789abcdef0123456789abcdef01234567";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let location = format!("magnet:?xt=urn:btih:{hash}&tr=udp%3A%2F%2Ftracker.example%3A1337%2Fannounce");
            let reply =
                format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            socket.write_all(reply.as_bytes()).await.unwrap();
            let _ = socket.shutdown().await;
        });
        let http = Http::unfollowed(crate::http::USER_AGENT).unwrap();
        let found =
            fetch_locator(http, format!("http://{address}/dl/night.torrent?apikey=secret"), |_| {}).await.unwrap();

        assert_eq!(found.hash, torrential_core::id::parse_full_infohash(hash).unwrap());
        assert_eq!(found.trackers, ["udp://tracker.example:1337/announce"]);
        assert!(found.bytes.is_none());
        assert!(found.magnet.is_some());
    }
}
