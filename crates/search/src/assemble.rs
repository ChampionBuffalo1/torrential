use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use sha1::{Digest, Sha1};
use torrential_core::error::Details;
use torrential_core::title::{Namesakes, Span, Wanted};
use torrential_core::{
    Arch, Demoted, Error, ErrorCode, Flag, InfoHash, Language, Live, LocatorId, Profile, Quality, Release, ReleaseId,
    Resolution, SearchQuery, SearchResult, SeedCount, SourceOutcome, SourceReport, Spoken, Swarm, TorrentId,
};

use crate::classify;
use crate::live::{CheckInfo, CheckPriority, CheckState, Checks, live_evidence, order_trackers};
use crate::locator::{LocatorCache, LocatorKey, ResolvedLocator};
use crate::observation::{Identity, Item, Observation, Peers, VideoFile, build_magnet};
use crate::rank::{self, FAKE_MBPS, Saturation, SaturationBuckets};
use crate::sources::{Failure, SourceMeta};
use crate::terms::{Relevance, Terms};
use crate::{ArchiveOrg, CheckStates, Privacy};

const MAX_TRACKERS: usize = 32;
/// A title's burst checks as many candidates as it can show, up to this bound.
const TITLE_CHECKS: usize = 10;

#[derive(Clone)]
pub(crate) struct Run {
    pub source: Arc<SourceMeta>,
    pub answer: Answer,
    pub elapsed_ms: u32,
}

#[derive(Clone)]
pub(crate) enum Answer {
    Fresh(Arc<Vec<Observation>>),
    Cached(Arc<Vec<Observation>>),
    Failed(Failure),
}

pub(crate) fn vet(terms: &Terms, rows: Vec<Observation>) -> Result<Vec<Observation>, Failure> {
    let total = rows.len();
    let kept: Vec<Observation> = rows.into_iter().filter(|o| terms.is_relevant(o.name())).collect();
    if (total - kept.len()) * 2 > total { Err(Failure::Irrelevant) } else { Ok(kept) }
}

pub(crate) type Linked = (Release, Option<String>);

/// The parts of a merge fixed for the whole search.
pub(crate) struct MergeContext<'a> {
    pub query: &'a SearchQuery,
    pub terms: &'a Terms,
    pub checks: &'a Checks,
    pub locators: &'a LocatorCache,
    pub buckets: &'a SaturationBuckets,
    pub archive_org: ArchiveOrg,
    pub priority: CheckPriority,
}

/// A merged search with what its results link to and what is known of their checks.
pub(crate) struct Merged {
    pub result: SearchResult,
    pub linked: Vec<Linked>,
    pub states: CheckStates,
    pub covered: bool,
}

impl Merged {
    /// The merged result, failing with `providers_unavailable` when no source answered.
    pub(crate) fn checked(self) -> Result<Self, Error> {
        if !self.result.sources.iter().any(|r| r.outcome.is_ok()) {
            return Err(all_failed(self.result.sources));
        }
        Ok(self)
    }
}

impl MergeContext<'_> {
    pub(crate) fn merge(&self, runs: &[Run], profile: Profile, elapsed_ms: u32) -> Merged {
        let &MergeContext { query, terms, checks, locators, buckets, archive_org, priority } = self;
        let mut runs: Vec<&Run> = runs.iter().collect();
        runs.sort_by(|a, b| (a.source.authority, &a.source.name).cmp(&(b.source.authority, &b.source.name)));
        let sources: Vec<SourceReport> = runs.chunk_by(|a, b| a.source.name == b.source.name).map(report).collect();
        let sightings = runs.iter().flat_map(|run| {
            let rows: &[Observation] = match &run.answer {
                Answer::Fresh(rows) | Answer::Cached(rows) => rows,
                Answer::Failed(_) => &[],
            };
            rows.iter().map(|row| (&*run.source, row))
        });
        let mut candidates = merge(sightings, terms, locators);
        let counted = live(&mut candidates, checks);
        for c in &mut candidates {
            c.check = check_state(c, checks);
            c.verified = verified(c, checks);
        }
        let (mut kept, hidden_adult) = filter(candidates, query, archive_org, counted);
        for c in &mut kept {
            set_saturation(c, buckets, false);
        }
        rank::rank(&mut kept, query.sort, &profile);
        let selected = select_checks(&kept, query, checks, &profile);
        if query.wanted.is_some() {
            let burst = usize::from(query.limit).min(TITLE_CHECKS);
            let mut wanted = selected.clone();
            for c in kept.iter().take(burst) {
                if !wanted.contains(&c.release.id) {
                    wanted.push(c.release.id);
                }
            }
            for id in wanted {
                let Some(c) = kept.iter().find(|c| c.release.id == id) else { continue };
                if !matches!(c.release.id, ReleaseId::Locator(_)) {
                    continue;
                }
                if let Some((key, url)) = &c.locator_target {
                    locators.want(key.clone(), url.clone());
                }
            }
        }
        for (rank, id) in selected.iter().enumerate() {
            let Some(c) = kept.iter().find(|c| c.release.id == *id) else { continue };
            let Some((torrent, trackers)) = check_target(c) else { continue };
            let rank = u16::try_from(rank).unwrap_or(u16::MAX);
            checks.start(torrent, trackers, priority, rank);
        }
        let down = network_down(&kept, counted, checks);
        for c in &mut kept {
            c.check = check_state(c, checks);
            c.network_down = down;
            c.verified = verified(c, checks);
            refresh_swarm(c, counted);
            set_saturation(c, buckets, true);
        }
        rank::rank(&mut kept, query.sort, &profile);
        let covered = !checks.enabled()
            || selected
                .iter()
                .all(|id| kept.iter().find(|c| c.release.id == *id).is_none_or(|c| check_state(c, checks).settled()));
        let total = u32::try_from(kept.len()).unwrap_or(u32::MAX);
        kept.truncate(query.limit.into());
        let states: CheckStates = kept
            .iter()
            .map(|c| (c.release.id, CheckInfo { state: c.check, verified: c.verified, network_down: c.network_down }))
            .collect();
        let releases = kept.iter().map(Candidate::shown).collect();
        let query = SearchQuery { profile, ..query.clone() };
        let result = SearchResult { query, releases, total, hidden_adult, sources, elapsed_ms };
        Merged { result, linked: kept.into_iter().map(|c| (c.release, c.private_url)).collect(), states, covered }
    }
}

/// What is known of a candidate's check: lawful, private-tracker, and unresolved locator rows are
/// not checked by design; the rest follow the shared checks.
fn check_state(c: &Candidate, checks: &Checks) -> CheckState {
    if c.lawful || c.privacy == Privacy::Private {
        return CheckState::Uncheckable;
    }
    match c.check_id() {
        Some(id) => checks.state(id),
        None => CheckState::Uncheckable,
    }
}

/// Whether the candidate's evidence is trusted for the early-start gate.
fn verified(c: &Candidate, checks: &Checks) -> bool {
    let trusted =
        c.lawful || c.release.flags.contains(&Flag::PublicDomain) || c.privacy == Privacy::Private || !checks.enabled();
    CheckInfo::from_live(c.check, c.release.live, trusted, c.network_down).verified
}

/// Whether no swarm answered at all while a check was attempted, so the network is likely down.
fn network_down(kept: &[Candidate], counted: bool, checks: &Checks) -> bool {
    if counted || !checks.enabled() {
        return false;
    }
    let mut in_flight = false;
    let mut unreachable = false;
    for c in kept.iter().filter(|c| checkable(c)) {
        match check_state(c, checks) {
            CheckState::Queued | CheckState::Counting => in_flight = true,
            CheckState::Unreachable => unreachable = true,
            _ => {}
        }
    }
    !in_flight && unreachable
}

fn checkable(c: &Candidate) -> bool {
    !c.lawful && c.privacy != Privacy::Private && c.check_id().is_some()
}

fn check_target(c: &Candidate) -> Option<(TorrentId, &[String])> {
    if !checkable(c) {
        return None;
    }
    let id = c.check_id()?;
    let trackers: &[String] = if c.privacy == Privacy::Public { &c.trackers } else { &[] };
    Some((id, trackers))
}

/// The candidates a search checks now, in priority order. A title bursts over the union of its
/// top results by current ranking and by ranking with the swarm key neutralized, up to its result
/// limit; a generic search checks its top `live_checks` candidates.
fn select_checks(kept: &[Candidate], query: &SearchQuery, checks: &Checks, profile: &Profile) -> Vec<ReleaseId> {
    if !checks.enabled() {
        return Vec::new();
    }
    if query.wanted.is_some() {
        let limit = usize::from(query.limit).min(TITLE_CHECKS);
        let neutral = rank::rank_neutral(kept, query.sort, profile);
        let mut ids = Vec::new();
        for c in kept.iter().take(limit).chain(neutral.iter().take(limit).map(|&index| &kept[index])) {
            if !ids.contains(&c.release.id) {
                ids.push(c.release.id);
            }
        }
        ids
    } else {
        kept.iter().filter(|c| checkable(c)).take(checks.top).map(|c| c.release.id).collect()
    }
}

/// One source's report over its runs, one for each of a title's queries.
fn report(runs: &[&Run]) -> SourceReport {
    let count = |rows: &Vec<Observation>| u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let outcome = |run: &Run| match &run.answer {
        Answer::Fresh(rows) => SourceOutcome::Ok { results: count(rows) },
        Answer::Cached(rows) => SourceOutcome::Cached { results: count(rows) },
        Answer::Failed(failure) => failure.outcome(),
    };
    let first = runs[0];
    let outcome = runs[1..].iter().fold(outcome(first), |sum, run| joined(sum, outcome(run)));
    let elapsed_ms = runs.iter().map(|r| r.elapsed_ms).max().unwrap_or(first.elapsed_ms);
    SourceReport { source: first.source.name.clone(), outcome, elapsed_ms }
}

/// Two runs of one source as one outcome. Their rows add up, fresh wins over cached, and an
/// answer wins over a failure. Of two failures, the first says why.
fn joined(first: SourceOutcome, then: SourceOutcome) -> SourceOutcome {
    match (first, then) {
        (SourceOutcome::Cached { results: a }, SourceOutcome::Cached { results: b }) => {
            SourceOutcome::Cached { results: a.saturating_add(b) }
        }
        (
            SourceOutcome::Ok { results: a } | SourceOutcome::Cached { results: a },
            SourceOutcome::Ok { results: b } | SourceOutcome::Cached { results: b },
        ) => SourceOutcome::Ok { results: a.saturating_add(b) },
        (failed, answered) if !failed.is_ok() && answered.is_ok() => answered,
        (first, _) => first,
    }
}

fn all_failed(sources: Vec<SourceReport>) -> Error {
    let names: Vec<&str> = sources.iter().map(|r| r.source.as_str()).collect();
    Error::new(ErrorCode::ProvidersUnavailable, format!("all sources failed ({})", names.join(", ")))
        .with_hint("check the network connection, or retry with a longer --timeout")
        .with_details(Details::Sources(sources))
}

#[derive(Clone)]
pub(crate) struct Candidate {
    pub release: Release,
    hash: Option<InfoHash>,
    private_url: Option<String>,
    trackers: Vec<String>,
    /// The page link came from a secret source, which may put a passkey or key in it.
    private_info: bool,
    /// How far its trackers and indexer counts can be trusted, from its sources.
    pub(crate) privacy: Privacy,
    pub(crate) relevance: Relevance,
    pub(crate) extra_words: u16,
    /// A trailer, a clip, or another extra, by a word the query does not hold.
    extra: bool,
    pub(crate) downloads: Option<u64>,
    pub(crate) lawful: bool,
    /// What is known of its live check.
    check: CheckState,
    /// Whether its swarm evidence is trusted for the early-start gate.
    pub(crate) verified: bool,
    /// Whether no swarm answered at all, so the indexer counts stand as a fallback.
    pub(crate) network_down: bool,
    pub(crate) quality: Quality,
    pub(crate) resolution: Option<Resolution>,
    pub(crate) arches: Vec<Arch>,
    pub(crate) spoken: Spoken,
    /// Set only in a title's search, for a release of the wanted title.
    pub(crate) title: Option<TitleFit>,
    /// The video files its catalog lists, in a title's search.
    pub(crate) videos: Vec<VideoFile>,
    /// What archive.org says of it, when only archive.org lists it.
    item: Option<Item>,
    /// An unresolved locator's stable key and link to fetch.
    locator_target: Option<(LocatorKey, String)>,
}

/// How a release of the wanted title plays here. Its span is in `release.span`.
#[derive(Clone)]
pub(crate) struct TitleFit {
    pub(crate) swarm: Swarm,
    /// Bitrate-scaled swarm bucket.
    pub(crate) saturation: Saturation,
    pub(crate) audio: rank::Audio,
    /// Other titles share the name and this release names no year.
    pub(crate) undated: bool,
    /// Mbit/s per film or episode. `None` when the size or the runtime is unknown.
    pub(crate) mbps: Option<f64>,
    /// Words in the name that say it is another version, or something other than the title.
    pub(crate) other_words: usize,
}

impl Candidate {
    /// The torrent identity of its swarm, including a locator resolved to a hash.
    fn check_id(&self) -> Option<TorrentId> {
        match self.release.id {
            ReleaseId::Torrent(id) => Some(id),
            ReleaseId::Locator(_) => self.hash.map(|hash| hash.id()),
        }
    }

    fn shown(&self) -> Release {
        let mut release = self.release.clone();
        if self.private_url.is_some() {
            release.torrent_url = None;
        }
        if self.privacy != Privacy::Public && !self.trackers.is_empty() {
            release.magnet = self.hash.map(|h| build_magnet(&h, &release.name, &[]));
        }
        if self.private_info {
            release.info_url = None;
        }
        release
    }
}

type Sighting<'a> = (&'a SourceMeta, &'a Observation);

/// A resolved locator merges into an existing torrent candidate with the same hash, sharing its
/// live check and failed/replace/pinned handling. A locator with no torrent row of its own keeps
/// its canonical [`LocatorId`], so its shown and pinned IDs stay stable across resolution.
fn merge<'a>(sightings: impl Iterator<Item = Sighting<'a>>, terms: &Terms, locators: &LocatorCache) -> Vec<Candidate> {
    let sightings: Vec<Sighting<'a>> = sightings.collect();
    let mut aliases: HashMap<TorrentId, TorrentId> = HashMap::new();
    for (_, o) in &sightings {
        if let Identity::Hash { hash: InfoHash::Hybrid { v1, v2 }, .. } = o.identity {
            let v1 = TorrentId::from_bytes(v1);
            aliases.entry(InfoHash::V2(v2).id()).and_modify(|known| *known = (*known).min(v1)).or_insert(v1);
        }
    }
    let mut present: HashSet<TorrentId> = HashSet::new();
    for (_, o) in &sightings {
        if let Identity::Hash { hash, .. } = &o.identity {
            let id = hash.id();
            present.insert(aliases.get(&id).copied().unwrap_or(id));
        }
    }
    let resolved_id = |o: &Observation| {
        let key = o.locator.as_ref()?;
        let found: Arc<ResolvedLocator> = locators.resolved(key)?;
        let id = found.hash.id();
        Some(aliases.get(&id).copied().unwrap_or(id))
    };
    let mut groups: HashMap<ReleaseId, Vec<Sighting<'a>>> = HashMap::new();
    for sighting in sightings {
        let o = sighting.1;
        let id = match &o.identity {
            Identity::Hash { hash, .. } => {
                let id = hash.id();
                ReleaseId::Torrent(aliases.get(&id).copied().unwrap_or(id))
            }
            Identity::Locator { torrent_url } => match resolved_id(o).filter(|id| present.contains(id)) {
                Some(id) => ReleaseId::Torrent(id),
                None => match &o.locator {
                    Some(key) => ReleaseId::Locator(key.id),
                    None => {
                        let name = o.info_url.as_deref().filter(|_| o.own_page).unwrap_or(torrent_url);
                        ReleaseId::Locator(LocatorId::from_bytes(Sha1::digest(name.as_bytes()).into()))
                    }
                },
            },
        };
        groups.entry(id).or_default().push(sighting);
    }
    groups.into_iter().map(|(id, group)| combine(id, &group, terms, locators)).collect()
}

fn resolved_of(locators: &LocatorCache, o: &Observation) -> Option<Arc<ResolvedLocator>> {
    let key = o.locator.as_ref()?;
    locators.resolved(key)
}

/// Each indexer's count, the highest it gave, most authoritative first.
fn seed_counts(group: &[Sighting<'_>]) -> Vec<SeedCount> {
    let mut counts: Vec<(u16, SeedCount)> = Vec::new();
    for (s, o) in group {
        let Some(peers) = o.peers else { continue };
        let indexer = o.origin.clone().unwrap_or_else(|| s.name.clone());
        match counts.iter_mut().find(|(_, c)| c.indexer == indexer) {
            Some((_, c)) => c.seeders = c.seeders.max(peers.seeders),
            None => counts.push((s.authority, SeedCount { indexer, seeders: peers.seeders })),
        }
    }
    counts.sort_by_key(|(authority, _)| *authority);
    counts.into_iter().map(|(_, c)| c).collect()
}

/// Puts each candidate's live count in place of the indexers', once taken. Evidence is trusted in
/// one order: a tracker scrape that knows the hash (positive, or zero seeders with leechers) beats
/// DHT peers (libtorrent's session API has no BEP 33 scrape, so DHT counts peers, not seeders);
/// an empty DHT or a tracker `(0, 0)` is no evidence, leaving the swarm unknown; indexer counts
/// are the last fallback and stay unverified for the gate. When no swarm in the search answered,
/// the network is likely down, so the indexers' counts stand. A lawful catalog serves its files
/// over HTTP, so its swarm is not counted. Returns whether some swarm answered with evidence.
fn live(candidates: &mut [Candidate], checks: &Checks) -> bool {
    for c in candidates.iter_mut().filter(|c| !c.lawful) {
        if let Some(id) = c.check_id() {
            c.release.live = checks.known(id);
        }
    }
    if !candidates.iter().any(|c| c.release.live.is_some_and(live_evidence)) {
        candidates.iter_mut().for_each(|c| c.release.live = None);
        return false;
    }
    for c in candidates.iter_mut() {
        let Some(live) = c.release.live else { continue };
        if !live_evidence(live) {
            continue;
        }
        match live {
            Live::Trackers { seeders, leechers } => {
                (c.release.seeders, c.release.leechers) = (Some(seeders), Some(leechers));
            }
            Live::Dht { peers } => (c.release.seeders, c.release.leechers) = (Some(peers), None),
            Live::Unreachable => {}
        }
    }
    true
}

/// The lower median of what the indexers count, since one alone often lists many times too many.
/// A zero is often a stale listing, so it counts only when no indexer sees a seeder.
fn agreed(group: &[Sighting<'_>]) -> Option<Peers> {
    let seeders = {
        let mut counts = seed_counts(group);
        if counts.iter().any(|count| count.seeders > 0) {
            counts.retain(|count| count.seeders > 0);
        }
        // One site under two names. Knaben counts its swarms anew.
        if counts.iter().any(|count| count.indexer == "thepiratebay") {
            counts.retain(|count| count.indexer != "apibay");
        }
        let mut counts: Vec<u32> = counts.iter().map(|count| count.seeders).collect();
        counts.sort_unstable();
        *counts.get(counts.len().checked_sub(1)? / 2)?
    };
    group.iter().filter_map(|(_, o)| o.peers).filter(|peers| peers.seeders == seeders).max()
}

fn combine(id: ReleaseId, group: &[Sighting<'_>], terms: &Terms, locators: &LocatorCache) -> Candidate {
    fn first<T: Ord + Clone>(group: &[Sighting<'_>], field: impl Fn(&Observation) -> Option<T>) -> Option<T> {
        group.iter().filter_map(|(s, o)| field(o).map(|v| (s.authority, v))).min().map(|(_, v)| v)
    }
    let name = group
        .iter()
        .map(|(s, o)| {
            // Indexes cut long titles and mark the cut with an ellipsis, which
            // makes the cut name longer than the whole one.
            let name = o.name();
            let whole = name.strip_suffix("...").or_else(|| name.strip_suffix('…')).map(str::trim_end);
            (std::cmp::Reverse(whole.unwrap_or(name).chars().count()), whole.is_some(), s.authority, name)
        })
        .min()
        .map(|(.., name)| name.to_string())
        .unwrap_or_default();
    let category = first(group, |o| o.category);
    let seeds = seed_counts(group);
    let peers = agreed(group);
    let mut flags: BTreeSet<Flag> = group.iter().flat_map(|(_, o)| o.flags.iter().copied()).collect();
    if group.iter().any(|(_, o)| classify::is_cam(o.name(), category)) {
        flags.insert(Flag::Cam);
    }
    if group.iter().any(|(_, o)| classify::is_adult(o.name())) {
        flags.insert(Flag::Adult);
    }
    let mut authorities: Vec<(u16, &str)> = group.iter().map(|(s, _)| (s.authority, s.name.as_str())).collect();
    authorities.sort();
    authorities.dedup();
    let privacy = if group.iter().any(|(s, _)| s.tracker_privacy == Privacy::Public) {
        Privacy::Public
    } else if group.iter().all(|(s, _)| s.tracker_privacy == Privacy::Private) {
        Privacy::Private
    } else {
        Privacy::Unknown
    };
    let any_public = privacy == Privacy::Public;
    let mut all_trackers: Vec<String> = Vec::new();
    for (_, o) in group.iter().filter(|(s, _)| s.tracker_privacy == Privacy::Public || !any_public) {
        all_trackers.extend(o.trackers.iter().cloned());
        if let Some(found) = resolved_of(locators, *o) {
            all_trackers.extend(found.trackers.iter().cloned());
        }
    }
    let trackers = order_trackers(all_trackers.iter());
    let trackers: Vec<String> = trackers.into_iter().take(MAX_TRACKERS).collect();
    let hash = combined_hash(group, locators);
    let locator_target = if matches!(id, ReleaseId::Locator(_)) && hash.is_none() {
        group
            .iter()
            .filter_map(|(s, o)| {
                if s.tracker_privacy == Privacy::Private {
                    return None;
                }
                let key = o.locator.as_ref()?;
                let url = o.torrent_url()?.to_string();
                Some((s.authority, key.clone(), url))
            })
            .min_by_key(|(authority, ..)| *authority)
            .map(|(_, key, url)| (key, url))
    } else {
        None
    };
    let link =
        group.iter().filter_map(|(s, o)| o.torrent_url().map(|url| (s.authority, s.links_secret, url, &s.name))).min();
    let info =
        group.iter().filter_map(|(s, o)| o.info_url.as_deref().map(|url| (s.authority, s.links_secret, url))).min();
    let relevance = group.iter().map(|(_, o)| terms.relevance(o.name())).max().unwrap_or(terms.relevance(""));
    let extra_words = terms.extra_words(&name);
    let quality = Quality::parse(&name);
    let size = first(group, |o| o.size);
    let extra = classify::is_extra(&name, terms);
    let resolution = quality.resolution.filter(|r| !extra && !rank::is_too_small(size, *r));
    let arches = Arch::named_in(&name);
    let spoken = Spoken::named_in(&name, terms.words());
    Candidate {
        hash,
        private_url: link.filter(|(_, secret, ..)| *secret).map(|(.., source)| source.clone()),
        trackers: trackers.clone(),
        private_info: info.is_some_and(|(_, secret, _)| secret),
        privacy,
        release: Release {
            id,
            magnet: hash.map(|h| build_magnet(&h, &name, &trackers)),
            name,
            size,
            seeders: peers.map(|p| p.seeders),
            leechers: peers.and_then(|p| p.leechers),
            published: first(group, |o| o.published),
            category,
            flags,
            sources: authorities.into_iter().map(|(_, name)| name.to_string()).collect(),
            torrent_url: link.map(|(_, _, url, _)| url.to_string()),
            info_url: info.map(|(.., url)| url.to_string()),
            span: None,
            swarm: None,
            spoken: None,
            failed: None,
            seeds,
            live: None,
            mismatch: None,
            demoted: None,
            tier: 0,
        },
        relevance,
        extra_words,
        extra,
        downloads: group.iter().filter_map(|(_, o)| o.downloads).max(),
        lawful: group.iter().any(|(s, _)| s.lawful),
        check: CheckState::Unchecked,
        verified: false,
        network_down: false,
        quality,
        resolution,
        arches,
        spoken,
        title: None,
        videos: group.iter().map(|(_, o)| &o.videos).find(|videos| !videos.is_empty()).cloned().unwrap_or_default(),
        item: archive_only_item(group),
        locator_target,
    }
}

fn archive_only_item(group: &[Sighting<'_>]) -> Option<Item> {
    let items: Option<Vec<&Item>> = group.iter().map(|(_, o)| o.item.as_ref()).collect();
    items?.into_iter().max_by_key(|item| item.listed).cloned()
}

fn combined_hash(group: &[Sighting<'_>], locators: &LocatorCache) -> Option<InfoHash> {
    let hashes = group.iter().filter_map(|(_, o)| match &o.identity {
        Identity::Hash { hash, .. } => Some(*hash),
        Identity::Locator { .. } => resolved_of(locators, *o).map(|found| found.hash),
    });
    let (v1, v2) = hashes.fold((None, None), |(v1, v2), h| (v1.max(h.v1()), v2.max(h.v2())));
    match (v1, v2) {
        (Some(v1), Some(v2)) => Some(InfoHash::Hybrid { v1, v2 }),
        (Some(v1), None) => Some(InfoHash::V1(v1)),
        (None, Some(v2)) => Some(InfoHash::V2(v2)),
        (None, None) => None,
    }
}

fn filter(
    candidates: Vec<Candidate>,
    q: &SearchQuery,
    archive_org: ArchiveOrg,
    counted: bool,
) -> (Vec<Candidate>, u32) {
    let mut hidden_adult = 0;
    let kept = candidates
        .into_iter()
        .filter(|c| {
            let r = &c.release;
            q.category.is_none_or(|want| r.category == Some(want))
                && q.min_seeds.is_none_or(|min| r.seeders.is_some_and(|s| s >= min))
                && q.max_size.is_none_or(|max| r.size.is_some_and(|s| s <= max))
        })
        .filter_map(|c| match &q.wanted {
            Some(wanted) => fitted(c, wanted, archive_org, counted, q.profile.preferences.language),
            None => Some(c),
        })
        .filter(|c| {
            let hide = !q.adult && c.release.flags.contains(&Flag::Adult);
            hidden_adult += u32::from(hide);
            !hide
        })
        .collect();
    (kept, hidden_adult)
}

/// The candidate as a release of the wanted title, or `None` when it is another title or an
/// extra such as its trailer, when its swarm is known to be dead, when its bitrate says it is a
/// fake, or when it is an archive.org item `archive_org` leaves out. Without a hash it cannot be
/// counted, so once the search has `counted` swarms it ranks as unknown.
fn fitted(
    mut c: Candidate,
    wanted: &Wanted,
    archive_org: ArchiveOrg,
    counted: bool,
    chosen: Option<Language>,
) -> Option<Candidate> {
    if c.extra {
        return None;
    }
    let reading = wanted.fit(&c.release.name)?;
    if let Some(item) = &c.item {
        if wanted.year.is_some_and(|year| year > LAST_LAPSED) {
            c.release.flags.remove(&Flag::PublicDomain);
        }
        let public = c.release.flags.contains(&Flag::PublicDomain);
        if !public && archive_org == ArchiveOrg::Off {
            return None;
        }
        c.release.demoted = archived(&c.release.name, item, &c.videos, reading.year, wanted)
            .map(|why| Demoted { why: format!("archive.org: {why}"), rejected: true })
            .or_else(|| {
                let why = "archive.org: not in the public domain, so it ranks after the torrents".to_string();
                (!public && archive_org == ArchiveOrg::Last).then_some(Demoted { why, rejected: false })
            });
    }
    let uncountable = counted && c.hash.is_none() && !c.lawful;
    let trusted = c.verified || c.network_down;
    let swarm = fitted_swarm(c.release.live, c.release.seeders, c.lawful, uncountable, trusted)?;
    // A batch that counts its episodes says how many it holds, which may be a few of a season.
    let batch = reading.counted.filter(|_| matches!(reading.span, Span::Season(_) | Span::Complete));
    let bitrate = match batch {
        Some((first, last)) => rank::per_episode(c.release.size, last - first + 1, wanted),
        None => rank::bitrate(c.release.size, reading.span, wanted),
    };
    if bitrate.is_some_and(|mbps| mbps < FAKE_MBPS) {
        return None;
    }
    c.release.span = Some(reading.span);
    c.release.swarm = Some(swarm);
    c.release.spoken = Some(c.spoken.clone());
    c.title = Some(TitleFit {
        swarm,
        saturation: Saturation::Fair,
        audio: rank::audio(&c.spoken, &wanted.languages, chosen),
        undated: wanted.namesakes == Namesakes::Leading && reading.year.is_none(),
        mbps: bitrate,
        other_words: wanted.other_words(&c.release.name),
    });
    Some(c)
}

/// The ranking tier of a release, with an unverified raw indexer count capped at `Fair`, except
/// when no swarm answered at all and the indexer counts stand as they do without checks.
fn fitted_swarm(
    live: Option<Live>,
    seeders: Option<u32>,
    lawful: bool,
    uncountable: bool,
    trusted: bool,
) -> Option<Swarm> {
    let swarm = match live {
        // A tracker that does not know the hash, or an empty DHT, is no evidence. It ranks
        // unknown, never dead, and is not filtered out as zero seeded.
        Some(Live::Trackers { seeders: 0, leechers: 0 }) | Some(Live::Dht { peers: 0 }) => Swarm::Unknown,
        Some(Live::Trackers { seeders, .. }) => rank::swarm(Some(seeders), lawful).unwrap_or(Swarm::Unknown),
        Some(Live::Dht { peers }) => rank::swarm(Some(peers), lawful).unwrap_or(Swarm::Unknown),
        Some(Live::Unreachable) => rank::swarm(seeders, lawful).unwrap_or(Swarm::Unknown).max(Swarm::Weak),
        None if uncountable => rank::swarm(seeders, lawful)?.max(Swarm::Unknown),
        None => rank::swarm(seeders, lawful)?,
    };
    Some(if !trusted && swarm == Swarm::Strong { Swarm::Fair } else { swarm })
}

/// Applies the evidence change after checks start or land to an already fitted candidate.
fn refresh_swarm(c: &mut Candidate, counted: bool) {
    let Some(title) = &mut c.title else { return };
    let uncountable = counted && c.hash.is_none() && !c.lawful;
    let trusted = c.verified || c.network_down;
    if let Some(swarm) = fitted_swarm(c.release.live, c.release.seeders, c.lawful, uncountable, trusted) {
        c.release.swarm = Some(swarm);
        title.swarm = swarm;
    }
}

/// Sets the candidate's bitrate-scaled swarm bucket. When `remember`, verified evidence is kept
/// for hysteresis on later checks so a count near an edge does not swap releases between refreshes.
fn set_saturation(c: &mut Candidate, buckets: &SaturationBuckets, remember: bool) {
    let Some(title) = &mut c.title else { return };
    // Its files come over HTTP, however few peers a site lists for it.
    if c.lawful && title.swarm == Swarm::Strong {
        title.saturation = Saturation::Comfortable;
        return;
    }
    let unverified = !(c.verified || c.network_down);
    let previous = buckets.bucket(c.release.id);
    let mut saturation = rank::saturation(c.release.seeders, title.mbps, title.swarm, unverified, previous);
    // Others' swarms were counted and this one never answered, so what a site claims for it ranks
    // with the weakest swarms.
    if unverified && c.release.live == Some(Live::Unreachable) {
        saturation = saturation.max(Saturation::Weak(rank::MOST_SHORT));
    }
    if remember && !unverified {
        buckets.remember(c.release.id, saturation);
    }
    title.saturation = saturation;
    // A swarm too small for this bitrate is weak, however many seeders that is.
    if matches!(saturation, Saturation::Weak(_)) {
        c.release.swarm = c.release.swarm.max(Some(Swarm::Weak));
    }
}

/// US works published up to 1989 could lapse into the public domain for lack of a copyright notice, and newer ones do not.
const LAST_LAPSED: u16 = 1989;
/// Words in an archive.org item's name that say it is about the title, not the title.
const ABOUT: [&[&str]; 9] = [
    &["interview"],
    &["interviews"],
    &["podcast"],
    &["review"],
    &["reaction"],
    &["trailer"],
    &["behind", "the", "scenes"],
    &["soundtrack"],
    &["commentary"],
];
/// The share of the title's runtime an item's main video must run.
const RUNTIME_SHARE: f64 = 0.8;

/// Why an archive.org item named `name` is likely not the wanted title: words that say it is about
/// it, a podcast, audio or texts collection, no video in its list of files, a main video far
/// shorter than the title, or a year not the title's. `year` is the one its name gives.
fn archived(name: &str, item: &Item, videos: &[VideoFile], year: Option<u16>, wanted: &Wanted) -> Option<String> {
    let words = torrential_core::name::tags(name);
    if let Some(about) = ABOUT.iter().find(|about| words.windows(about.len()).any(|w| w == **about)) {
        return Some(format!("its name says {}", about.join(" ")));
    }
    let filed = |kind: &str| item.collections.iter().find(|c| c.to_ascii_lowercase().contains(kind));
    if let Some(collection) = ["podcast", "audio", "texts"].into_iter().find_map(filed) {
        return Some(format!("filed under {collection}"));
    }
    if item.listed && videos.is_empty() {
        return Some("it holds no video file".into());
    }
    let main = videos.iter().max_by_key(|video| video.size).and_then(|video| video.length);
    if let (Some(length), Some(runtime)) = (main, wanted.runtime)
        && length.as_secs_f64() < runtime.as_secs_f64() * RUNTIME_SHARE
    {
        let minutes = |d: std::time::Duration| (d.as_secs_f64() / 60.0).round();
        return Some(format!("{} min, expected {}", minutes(length), minutes(runtime)));
    }
    match (year.or(item.year), wanted.year) {
        (Some(year), Some(expected)) if year.abs_diff(expected) > 1 && !wanted.known_year(year) => {
            Some(format!("from {year}, expected {expected}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
