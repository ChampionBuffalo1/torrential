//! One play of a title: find its sources, try them one at a time best first, move past each that
//! will not start, clean up after it, and play the first that works.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use crate::playback::stream::{self, Playable};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant as TokioInstant;
use torrential_core::catalog::Episode;
use torrential_core::filetype;
use torrential_core::metrics::{
    self, AttemptReason, AttemptResult, Cached, Confidence, FetchKind, FetchOutcome, Phase, PlayPath, PlayResult,
    RaceWinner, SourceChange, Trigger,
};
use torrential_core::text::sanitize;
use torrential_core::title::{Span, absolute};
use torrential_core::{
    AttemptEvent, Check, Error, ErrorCode, InfoHash, Job, JobStatus, Language, Live, LocatorId, Opens, Player, Plays,
    Preferences, Quality, Release, ReleaseId, Resolution, Skip, SourceOutcome, SourceReport, Swarm, TitleLink,
    TorrentId, Tried, VideoRef,
};

use super::super::accounts::UserId;
use super::super::book::Hidden;
use super::super::ctx::{Ctx, OwnerHandle};
use super::super::downloads::{self, Answer};
use super::super::magnet::{self, Magnet};
use super::super::media;
use super::super::metainfo::Metainfo;
use super::super::owner::plays::Destination;
use super::super::owner::{Command, FilesInfo, Finish, Hold, MetaTarget, Origin, PlayCommand, Source, TitlePlay};
use super::super::search_port::{CheckPriority, CheckState, CheckStates, Progress};
use super::choice::{self, Season, near};
use super::clock::Clock;
use super::prefetch::{self, Seed};
use super::watching::Started;
use super::{Resolved, Titles, Viewing, contents, listed_as};
use crate::log::log;

/// Sources whose file lists are asked for at once, so a play starts with the first that answers
/// and dead swarms in a row cost one wait.
pub const RACED: usize = 3;
/// How long a source whose file list was asked for early still waits for it, however long ago
/// that was.
const ANSWER_WITHIN: Duration = Duration::from_millis(100);
/// How often a trial looks for the first bytes of its video.
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// The share of the rate the video plays at under which a source counts as silent: it would stall.
const TOO_THIN: u64 = 2;
/// The share of a silent source's wait after which one that has stopped sending counts as silent.
const STOPPED: u32 = 6;
/// How long a title's search runs before a strong swarm from any index may go first. The quick
/// indexes have answered by then, and a lawful catalog among them would lead.
const STRONG_AFTER: Duration = Duration::from_millis(2500);
/// From a title play request to its first source trial: the whole wait before it, shared by the
/// gate, metadata race, and locator resolution.
const CHOOSE_BY: Duration = Duration::from_secs(8);
/// How long a higher-ranked source gets to answer its file list before a lower rank may try.
const LISTED_AFTER: Duration = Duration::from_secs(4);
/// How long the gate waits on an unresolved locator before choosing now anyway.
const LOCATOR_AFTER: Duration = Duration::from_secs(3);

/// What made the web app ask, when the request does not say it otherwise.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum Why {
    /// The person picked `source`. Going back to the source before is not a pick.
    Picked,
    /// The video froze on `replace`, whose download goes on, so nothing of a lower resolution takes over.
    Stalled,
}

/// What a caller asks a title play for.
#[derive(Clone)]
pub struct PlayTitle {
    pub video: VideoRef,
    /// Play only this release, with no fallback.
    pub pin: Option<ReleaseId>,
    /// The download that stalled. It is never tried, and once another source plays it is let go.
    pub replace: Option<TorrentId>,
    /// The download the person switches away from. It plays on until the new source does, and is
    /// then let go.
    pub leaving: Option<TorrentId>,
    pub why: Option<Why>,
    /// What the title plays in, which its sources are ranked for.
    pub player: Player,
    /// What the screen plays, which a source's file must suit.
    pub plays: Plays,
    /// Where its download goes. A title played into the plays folder downloads in playing order
    /// to be watched; one played into a folder downloads as `get` downloads, to be kept.
    pub to: Destination,
    /// What the web app keeps a download this starts from.
    pub hidden: Hidden,
    /// Whose place it resumes from and whose download it is, or no one's.
    pub user: Option<UserId>,
    /// Whether to play only a download already here, never search or try another release.
    pub held_only: bool,
}

pub enum Outcome {
    Played(Box<Played>),
    Failed { error: Error, tried: Vec<Tried> },
}

/// The source a title plays from, and the sources tried before it.
pub struct Played {
    /// The film's name and year, or the series' name and the episode.
    pub name: String,
    pub video: VideoRef,
    pub release: Release,
    pub job: TorrentId,
    /// The index of the video in the download.
    pub file: u32,
    /// Seconds into the video where the person stopped, unless they finished it.
    pub resume_at: Option<f64>,
    /// The languages its audio should be in, best first.
    pub hears: Vec<Language>,
    /// The sources that did not play, in the order they were tried.
    pub tried: Vec<Tried>,
}

impl Outcome {
    /// The play's last step, which says how it ended.
    fn step(&self) -> AttemptEvent {
        match self {
            Outcome::Played(played) => AttemptEvent::Playing {
                video: played.video.clone(),
                release: played.release.clone(),
                job: played.job,
                file: played.file,
                resume_at: played.resume_at,
            },
            Outcome::Failed { error, tried } => AttemptEvent::Failed { error: error.clone(), tried: tried.clone() },
        }
    }
}

/// Reports `outcome` as the play's last step, and answers it.
fn ended(report: &mut impl FnMut(AttemptEvent), outcome: Outcome) -> Outcome {
    report(outcome.step());
    outcome
}

/// Plays `ask`, reports each step, the last being `playing` or `failed`, and answers how it ended.
/// A download here that holds the video plays first, before any search. While the network
/// interface torrents are bound to is down, only a finished one plays, and the play fails at once
/// rather than try sources no peer can send. Otherwise sources are
/// tried once the search so far holds one that could lead, while slower indexes go on answering,
/// and each next source is the best of what has been found by then. Dropping the future stops the
/// play and gives up the source under test.
pub async fn run(ctx: &Ctx, ask: PlayTitle, report: impl FnMut(AttemptEvent) + Send) -> Outcome {
    run_since(ctx, ask, TokioInstant::now(), report).await
}

/// Like [`run`], with the clock starting when the request that asked for the play arrived.
pub async fn run_since(
    ctx: &Ctx,
    ask: PlayTitle,
    started: TokioInstant,
    report: impl FnMut(AttemptEvent) + Send,
) -> Outcome {
    walk(ctx, ask, None, started, report).await
}

/// Plays `ask` as a prefetch of the episode after the one `beside` plays: its first bytes and its
/// end come, and nothing more of its file. A source held back for the play on screen is not
/// judged by the time that takes, and a pack's next file waits until the file on screen is here.
pub async fn prefetch(ctx: &Ctx, ask: PlayTitle, beside: (TorrentId, u32)) -> Outcome {
    walk(ctx, ask, Some(beside), TokioInstant::now(), |_| {}).await
}

struct PlayMetrics {
    started: TokioInstant,
    trigger: Trigger,
    cached: Cached,
    path: PlayPath,
    first_trial: bool,
    done: bool,
    phases: Vec<(Phase, Duration)>,
}

impl PlayMetrics {
    fn new(started: TokioInstant, trigger: Trigger) -> Self {
        Self {
            started,
            trigger,
            cached: Cached::None,
            path: PlayPath::Search,
            first_trial: false,
            done: false,
            phases: Vec::new(),
        }
    }

    fn record_phase(&mut self, phase: Phase, elapsed: Duration) {
        self.phases.push((phase, elapsed));
    }

    fn first_trial(&mut self) {
        if self.first_trial {
            return;
        }
        self.first_trial = true;
        let elapsed = self.started.elapsed();
        metrics::title_play_time_to_first_trial(self.trigger, self.cached, self.path, elapsed.as_secs_f64());
        self.phases.push((Phase::FirstTrial, elapsed));
    }

    fn finish(&mut self, result: PlayResult) {
        if self.done {
            return;
        }
        self.done = true;
        let total = self.started.elapsed().as_secs_f64();
        metrics::title_play_duration(Phase::Total, result, self.cached, self.trigger, total);
        for (phase, elapsed) in &self.phases {
            metrics::title_play_duration(*phase, result, self.cached, self.trigger, elapsed.as_secs_f64());
        }
        metrics::title_play_time_to_playing(self.trigger, self.cached, result, self.path, total);
    }
}

impl Drop for PlayMetrics {
    fn drop(&mut self) {
        if !self.done {
            self.finish(PlayResult::Cancelled);
        }
    }
}

async fn walk(
    ctx: &Ctx,
    ask: PlayTitle,
    beside: Option<(TorrentId, u32)>,
    started: TokioInstant,
    report: impl FnMut(AttemptEvent) + Send,
) -> Outcome {
    let trigger = if beside.is_some() {
        Trigger::Prefetch
    } else if ask.replace.is_some() {
        Trigger::Replace
    } else if ask.pin.is_some() {
        Trigger::Pin
    } else {
        Trigger::Click
    };
    let mut play = PlayMetrics::new(started, trigger);
    let outcome = walk_started(ctx, &ask, beside, report, &mut play).await;
    if let Outcome::Played(played) = &outcome
        && let Some(seeders) = played.release.seeders
    {
        let private = ctx.search.known_private(&played.release.sources);
        metrics::title_play_chosen_seeders(confidence(&played.release, private), seeders);
    }
    let result = match &outcome {
        Outcome::Played(_) => PlayResult::Playing,
        Outcome::Failed { .. } => PlayResult::Failed,
    };
    play.finish(result);
    outcome
}

fn confidence(release: &Release, private: bool) -> Confidence {
    match release.live {
        Some(Live::Trackers { seeders, .. }) if seeders > 0 => Confidence::Tracker,
        Some(Live::Trackers { leechers, .. }) if leechers > 0 => Confidence::TrackerZero,
        Some(Live::Dht { .. }) => Confidence::Dht,
        Some(_) => Confidence::Unknown,
        None if release.seeders.is_some() => {
            if release.sources.iter().any(|source| torrential_search::lawful(source)) {
                Confidence::Lawful
            } else if private {
                Confidence::Private
            } else {
                Confidence::Indexer
            }
        }
        None => Confidence::Unknown,
    }
}

fn cached_from_sources(sources: &[SourceReport]) -> Cached {
    let cached = |report: &SourceReport| matches!(report.outcome, SourceOutcome::Cached { .. });
    if sources.is_empty() {
        Cached::None
    } else if sources.iter().all(cached) {
        Cached::All
    } else if sources.iter().any(cached) {
        Cached::Some
    } else {
        Cached::None
    }
}

fn skip_reason(reason: &Skip) -> AttemptReason {
    match reason {
        Skip::NoFileList { .. } => AttemptReason::NoFileList,
        Skip::NoVideo => AttemptReason::NoVideo,
        Skip::Unplayable { .. } => AttemptReason::Unplayable,
        Skip::NotOnTv { .. } => AttemptReason::NotOnTv,
        Skip::TooLarge { .. } => AttemptReason::TooLarge,
        Skip::NoData { .. } => AttemptReason::NoData,
        Skip::Stalled => AttemptReason::Stalled,
        Skip::Failed { .. } => AttemptReason::Failed,
    }
}

async fn walk_started(
    ctx: &Ctx,
    ask: &PlayTitle,
    beside: Option<(TorrentId, u32)>,
    mut report: impl FnMut(AttemptEvent) + Send,
    play: &mut PlayMetrics,
) -> Outcome {
    let resolve_started = TokioInstant::now();
    let title = match ctx.titles.resolve(&ask.video, torrential_core::time::now(), ask.user.as_ref()).await {
        Ok(title) => title,
        Err(error) => {
            play.record_phase(Phase::Catalog, resolve_started.elapsed());
            return ended(&mut report, Outcome::Failed { error, tried: Vec::new() });
        }
    };
    play.record_phase(Phase::Catalog, resolve_started.elapsed());
    if beside.is_none()
        && let Some(user) = &ask.user
    {
        ctx.titles.prefetch.cancel(user, &title.video);
    }
    report(AttemptEvent::Resolved {
        video: title.video.clone(),
        title: title.details.card.clone(),
        episode: title.episode.clone(),
    });
    let jobs = match ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await {
        Ok(jobs) => jobs,
        Err(error) => return ended(&mut report, Outcome::Failed { error, tried: Vec::new() }),
    };
    let waiting_for = match ctx.owner.ask(|reply| Command::WaitingFor { reply }).await {
        Ok(waiting_for) => waiting_for,
        Err(error) => return ended(&mut report, Outcome::Failed { error, tried: Vec::new() }),
    };
    let here: BTreeSet<TorrentId> = jobs.iter().map(|j| j.id).collect();
    let ask = &PlayTitle { pin: ask.pin.map(|pin| listed_as(pin, &jobs)), ..ask.clone() };
    let request_choose_by = if beside.is_some() {
        None
    } else {
        let already = play.started.elapsed().min(CHOOSE_BY);
        Some(TokioInstant::now() + (CHOOSE_BY - already))
    };
    let whole = whole(ctx, ask.plays, &title, &jobs).await;
    let mut index_late = false;
    if let Some(id) = ask.replace {
        let replaced = ReleaseId::Torrent(id);
        // One that is all here or still sends was too slow for the player, not dead. One that sends
        // all but its keyframe index cannot play, so it goes behind every other source.
        let sending = jobs.iter().any(|j| j.id == id && j.progress.down_rate > 0);
        let file = held_file(ctx, ask.plays, &title, id).await;
        // A prefetch leaves only a source whose start or index does not come.
        index_late = sending && (beside.is_some() || file.is_some_and(|file| ctx.media.index_late(id, file)));
        let sends = whole.contains(&replaced) || (sending && !index_late);
        // What a prefetch leaves still plays at once unless another source takes over.
        if waiting_for.is_none() && !sends && beside.is_none() {
            ctx.titles.health.failed(replaced, &title.video, Skip::Stalled, torrential_core::time::now());
        }
        ctx.search.forget_live(replaced);
    }
    let everyones = ctx.titles.season(&title.video);
    let preferences = (ctx.preferences)();
    let prefers = everyones.prefers(preferences);
    let season = everyones.clone().on(ask.player, ask.user.as_ref(), preferences);
    let counts = season.chosen.is_some() || everyones.chosen.is_none();
    let clock = match beside {
        Some(_) => Clock::unhurried(TokioInstant::now(), prefetch::QUALITY_WITHIN, prefetch::BUDGET),
        None => Clock::new(play.started, &season, ask.replace.is_some(), &ctx.titles.timing),
    };
    let end = clock.end;
    let before = match ask.replace.or(ask.leaving) {
        Some(id) => jobs.iter().find(|j| j.id == id).and_then(|j| Quality::parse(j.name.as_deref()?).resolution),
        None => everyones.quality().and_then(|quality| quality.resolution),
    };
    let may_try = |release: &Release| {
        ask.may_try(release, |id: &LocatorId| resolved_torrent(ctx, id)) && ask.good_enough(release, before)
    };
    let mut walk = Walk {
        ctx,
        ask,
        title: &title,
        here: &here,
        own: ctx.titles.own(ask.user.as_ref(), &title.video, &jobs),
        whole: &whole,
        index_late,
        season,
        before,
        prefers,
        counts,
        clock,
        beside,
        tried: Vec::new(),
        asked: HashMap::new(),
        metrics: play,
        searched: false,
        choose_by: request_choose_by,
        search_started: None,
        trial_started: false,
    };
    // While no peer can be reached, only a video that is all here plays.
    let healthy: Vec<Job> = jobs
        .iter()
        .filter(|j| match j.status {
            JobStatus::Error { .. } => false,
            JobStatus::Done { .. } => true,
            _ => waiting_for.is_none() || whole.contains(&ReleaseId::Torrent(j.id)),
        })
        .cloned()
        .collect();
    let ffmpeg = ask.plays.remux && ctx.media.ffmpeg.converts();
    let user = ask.user.as_ref();
    let viewing = |late: bool| Viewing { player: ask.player, ffmpeg, user, whole: &whole, late, preferences };
    let held = ctx.titles.line(&healthy, &title.video, Vec::new(), viewing(false));
    let held = held.into_iter().filter(|r| {
        (r.failed.is_none() || whole.contains(&r.id))
            && may_try(r)
            && ask.player.reuses(Quality::parse(&r.name), ffmpeg)
    });
    if waiting_for.is_some() {
        walk.clock.quality = TokioInstant::now();
    }
    // The rest wait for the search, which may find what the season should play in.
    let (held, spare): (Vec<Release>, Vec<Release>) =
        held.partition(|r| ask.pin.is_some() || waiting_for.is_some() || walk.at_once(r));
    let of = held.len() as u32;
    let mut held = held.into_iter();
    let mut race = Race::default();
    loop {
        if race.tests.is_empty() {
            let Some(release) = held.next() else { break };
            walk.begin(release, of, &mut race, &mut report);
        }
        let search_at = race.tests[0].since + ctx.titles.timing.search_beside;
        tokio::select! {
            event = race.next() => {
                if let Some(outcome) = walk.hear(event, &mut race, &mut report).await {
                    return outcome;
                }
            }
            () = tokio::time::sleep_until(search_at), if walk.races() && waiting_for.is_none() => break,
        }
    }
    if ask.held_only {
        let error = failure(&title.name(), &walk.tried, ask.pin.is_some(), ask.replace.is_some());
        return ended(&mut report, Outcome::Failed { error, tried: walk.tried });
    }
    if let Some(interface) = waiting_for {
        return ended(&mut report, Outcome::Failed { error: unreachable(&interface), tried: walk.tried });
    }

    let search_started = TokioInstant::now();
    let query = {
        let query = ctx.titles.query(&title, walk.prefers.clone(), ask.player);
        tokio::pin!(query);
        loop {
            tokio::select! {
                query = &mut query => break query,
                event = race.next() => {
                    if let Some(outcome) = walk.hear(event, &mut race, &mut report).await {
                        return outcome;
                    }
                }
            }
        }
    };
    let query = match query {
        Ok(query) => query,
        Err(error) => {
            // What is here is all there is, in any quality.
            walk.clock.quality = TokioInstant::now();
            let of = (race.tests.len() + spare.len()) as u32;
            let mut spare = spare.into_iter();
            loop {
                if race.tests.is_empty() {
                    let Some(release) = spare.next().filter(|_| TokioInstant::now() < end) else { break };
                    walk.begin(release, of, &mut race, &mut report);
                }
                let event = race.next().await;
                if let Some(outcome) = walk.hear(event, &mut race, &mut report).await {
                    return outcome;
                }
            }
            walk.metrics.record_phase(Phase::SearchWait, search_started.elapsed());
            return ended(&mut report, Outcome::Failed { error, tried: walk.tried });
        }
    };
    walk.searched = true;
    walk.search_started = Some(TokioInstant::now());
    walk.metrics.cached = Cached::None;
    let priority = if beside.is_some() { CheckPriority::Prefetch } else { CheckPriority::Play };
    let mut search = Searching {
        search: downloads::Searching::start_with(ctx, query, priority),
        started: TokioInstant::now(),
        releases: Vec::new(),
        sources: Vec::new(),
        checks: CheckStates::new(),
        answered: false,
        error: None,
    };
    // The sources left to try, best first, however many the play may still try.
    let line_up = |search: &Searching, late: bool| {
        let line = ctx.titles.line(&jobs, &title.video, search.releases.clone(), viewing(late));
        let now = torrential_core::time::now();
        let blocked = |r: &Release| ask.pin.is_none() && !whole.contains(&r.id) && ctx.titles.health.blocked(r.id, now);
        let line = unblocked(line, search.sources_answered() || search.over(), may_try, blocked);
        line.into_iter().filter(may_try).collect::<Vec<Release>>()
    };
    let tries = ctx.titles.timing.tries;
    let mut locator_wait: Option<TokioInstant> = None;
    let mut locator_started: Option<TokioInstant> = None;
    loop {
        let now = TokioInstant::now();
        let ran = search.started.elapsed();
        let first = next_up(line_up(&search, false), &race.taken(&walk.tried), tries).into_iter().next();
        let (verified, network_down) = first.as_ref().map_or((false, false), |release| {
            search.checks.get(&release.id).map_or((false, false), |info| (info.verified, info.network_down))
        });
        let trusted = verified || network_down;
        let answered = search.sources_answered() || search.over();
        let unresolved = first.as_ref().is_some_and(|release| {
            matches!(release.id, ReleaseId::Locator(_))
                && search.checks.get(&release.id).is_none_or(|info| info.state == CheckState::Uncheckable)
        });
        let locator = answered && !trusted && unresolved;
        if locator && locator_started.is_none() {
            locator_started = Some(TokioInstant::now());
        }
        if !locator && let Some(at) = locator_started.take() {
            walk.metrics.record_phase(Phase::LocatorFetch, at.elapsed());
        }
        let locator_spent = if locator {
            let at = *locator_wait.get_or_insert(now + LOCATOR_AFTER);
            now >= at
        } else {
            locator_wait = None;
            false
        };
        if locator_spent && let Some(at) = locator_started.take() {
            walk.metrics.record_phase(Phase::LocatorFetch, at.elapsed());
        }
        let choose_now_done = answered && !locator && search.choose_now_done(tries);
        let spent = walk.choose_spent(now) || locator_spent || choose_now_done || now >= end;
        if may_start(first.as_ref(), trusted, ran, answered, spent) || now >= end {
            if let Some(at) = locator_started.take() {
                walk.metrics.record_phase(Phase::LocatorFetch, at.elapsed());
            }
            break;
        }
        let strong_after = search.started + STRONG_AFTER;
        let choose_at = if spent { None } else { walk.choose_deadline() };
        let locator_at = locator.then_some(locator_wait).flatten();
        tokio::select! {
            event = race.next() => {
                if let Some(outcome) = walk.hear(event, &mut race, &mut report).await {
                    return outcome;
                }
            }
            () = search.next() => {}
            () = tokio::time::sleep_until(strong_after), if ran < STRONG_AFTER => {}
            () = sleep_until_opt(choose_at) => {}
            () = sleep_until_opt(locator_at), if locator => {}
            () = tokio::time::sleep_until(end), if now < end => {}
        }
    }
    walk.metrics.record_phase(Phase::SearchWait, search_started.elapsed());
    if search.releases.is_empty()
        && race.tests.is_empty()
        && next_up(line_up(&search, true), &walk.tried, tries).is_empty()
        && let Some(error) = search.error.take()
    {
        return ended(&mut report, Outcome::Failed { error, tried: walk.tried });
    }
    report(AttemptEvent::Searched { found: search.releases.len() as u32, sources: search.sources.clone() });
    // The search takes the source under test off the screen.
    if let Some(test) = race.tests.first() {
        test.announce(&mut report);
    }
    loop {
        let now = TokioInstant::now();
        let late = now >= walk.clock.quality;
        let taken = race.taken(&walk.tried);
        let line = line_up(&search, late);
        let candidates = next_up(line.clone(), &taken, tries);
        let searching = !(search.sources_answered() || search.over());
        let hopes = (searching && taken.len() < tries)
            || candidates.iter().any(|r| walk.wanted(r))
            || race.tests.iter().any(|test| walk.wanted(&test.release));
        if race.heard.is_none()
            && (late || now >= end || !hopes)
            && let Some(ready) = race.ready.take()
        {
            return walk.play(ready, &mut race, &mut report).await;
        }
        let room = now < end
            && race.heard.is_none()
            && (race.tests.is_empty() || (race.admits() && walk.races() && now >= walk.clock.second));
        if room {
            walk.metrics.cached = cached_from_sources(&search.sources);
            let next = if race.ready.is_some() {
                // Only the quality it waits for is worth another.
                candidates.iter().find(|r| walk.wanted(r)).cloned()
            } else if walk.falls_back(late, race.tests.first()) {
                walk.standby(line.iter().filter(|r| !taken.iter().any(|t| t.release == r.id)))
                    .filter(|_| !candidates.is_empty())
                    .cloned()
            } else {
                None
            };
            let of = (taken.len() + candidates.len()) as u32;
            if let Some(release) = next {
                walk.begin(release, of, &mut race, &mut report);
                continue;
            }
            if let Some(leads) = candidates.first().map(|r| walk.wanted(r)).filter(|_| race.ready.is_none()) {
                let alike: Vec<Release> = candidates.into_iter().take_while(|r| walk.wanted(r) == leads).collect();
                let first = {
                    let first = walk.first_listed(&alike);
                    tokio::pin!(first);
                    loop {
                        tokio::select! {
                            first = &mut first => break Ok(first),
                            event = race.next() => break Err(event),
                            () = search.next() => {}
                        }
                    }
                };
                match first {
                    Ok(first) => {
                        let release = alike.get(first).unwrap_or(&alike[0]).clone();
                        walk.begin(release, of, &mut race, &mut report);
                    }
                    Err(event) => race.heard = Some(event),
                }
                continue;
            }
            if race.tests.is_empty() && race.ready.is_none() && (search.over() || walk.choose_spent(now)) {
                break;
            }
        } else if race.tests.is_empty() && race.ready.is_none() && race.heard.is_none() {
            break;
        }
        let wake = match &race.ready {
            Some(_) => Some(walk.clock.quality.min(end)),
            None => (!race.tests.is_empty() && race.admits() && walk.races()).then_some(walk.clock.second),
        };
        tokio::select! {
            event = race.next() => {
                if let Some(outcome) = walk.hear(event, &mut race, &mut report).await {
                    return outcome;
                }
            }
            () = search.next() => {}
            () = sleep_until_opt(wake.filter(|at| *at > now)) => {}
        }
    }
    let error = failure(&title.name(), &walk.tried, ask.pin.is_some(), ask.replace.is_some());
    ended(&mut report, Outcome::Failed { error, tried: walk.tried })
}

/// Why a title play tries no source: torrents reach peers only through `interface`, which is down.
fn unreachable(interface: &str) -> Error {
    Error::new(
        ErrorCode::NetworkUnavailable,
        format!("torrential is waiting for {interface}, the torrent.interface in config.yaml, to come up"),
    )
    .with_hint(format!(
        "bring {interface} up, or remove torrent.interface from config.yaml and run torrential engine stop"
    ))
}

/// Whether a title play may stop waiting for its sources and try `first`, the best of its sources
/// so far, `ran` into the search. Before every source has answered (`answered` false), only a
/// lawful strong release may start at once, and any other verified strong release (known-private,
/// checks off, or network-down fallback) after [`STRONG_AFTER`]; a checked new fair or weak
/// release, and any unverified one, waits. Once sources have answered or the search deadline
/// passed, a verified top release of any tier may start, while an unverified one waits for its
/// check to land or for the choose-now budget (`spent`) to run out, when the best-ranked
/// candidate left starts. With no candidate it waits until sources finish and then fails.
fn may_start(first: Option<&Release>, verified: bool, ran: Duration, answered: bool, spent: bool) -> bool {
    let Some(first) = first else { return answered };
    if spent {
        return true;
    }
    let lawful = |r: &Release| r.sources.iter().any(|source| torrential_search::lawful(source));
    let strong = first.swarm == Some(Swarm::Strong);
    if answered { verified } else { strong && (lawful(first) || (verified && ran >= STRONG_AFTER)) }
}

/// The earlier of a wait's own cap and the choose-now budget, if one applies.
fn within(now: TokioInstant, own: Duration, choose_by: Option<TokioInstant>) -> TokioInstant {
    let own = now + own;
    choose_by.map_or(own, |budget| own.min(budget))
}

async fn sleep_until_opt(at: Option<TokioInstant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// A title's search as it runs, and the best of what it has found so far.
struct Searching<'a> {
    search: downloads::Searching<'a>,
    started: TokioInstant,
    /// Ranked for playing here.
    releases: Vec<Release>,
    sources: Vec<SourceReport>,
    /// What is known of each shown release's live check.
    checks: CheckStates,
    /// Every source has answered, or the search deadline passed.
    answered: bool,
    error: Option<Error>,
}

impl Searching<'_> {
    fn over(&self) -> bool {
        self.search.over()
    }

    /// Every source has answered, or the search deadline passed.
    fn sources_answered(&self) -> bool {
        self.answered
    }

    /// The checks of the releases at the top `tries` positions are done or uncheckable.
    fn choose_now_done(&self, tries: usize) -> bool {
        self.releases
            .iter()
            .take(tries)
            .all(|release| self.checks.get(&release.id).is_some_and(|state| state.settled()))
    }

    /// Waits for the next source answer or check update, and keeps what the search has found by
    /// then. Once the search is over it never returns.
    async fn next(&mut self) {
        match self.search.next().await {
            Answer::SoFar(Progress { result, pending, checks, .. }) => {
                self.releases = result.releases;
                self.sources = result.sources;
                self.checks = checks;
                self.answered = pending.is_empty();
            }
            Answer::Done(Ok(snapshot)) => {
                self.releases = snapshot.result.releases;
                self.sources = snapshot.result.sources;
                self.checks = snapshot.checks;
                self.answered = true;
            }
            Answer::Done(Err(error)) => self.error = Some(error),
        }
    }
}

/// Where `user` stopped `video`, unless they finished it. A place that cannot be read plays from
/// the beginning, and the log says why.
fn resume_at(ctx: &Ctx, user: Option<&UserId>, video: &VideoRef) -> Option<f64> {
    let user = user?;
    ctx.titles.watching.resume_at(user, video).unwrap_or_else(|error| {
        log(&format!("{video} plays from the beginning, for where it stopped cannot be read: {error}"));
        None
    })
}

/// A title play's way through its sources.
struct Walk<'a, 'm> {
    ctx: &'a Ctx,
    ask: &'a PlayTitle,
    title: &'a Resolved,
    /// The downloads on this machine.
    here: &'a BTreeSet<TorrentId>,
    /// The release the person is partway through the video in.
    own: Option<ReleaseId>,
    /// The downloads that have all of the video.
    whole: &'a HashSet<ReleaseId>,
    /// The source this play replaces still sends, but its keyframe index is late.
    index_late: bool,
    /// As it is for this screen.
    season: Season,
    /// The resolution of the source it takes over from, or else the one the season should play in.
    before: Option<Resolution>,
    prefers: Preferences,
    /// Whether the season goes by what plays, see [`Started::counts`].
    counts: bool,
    clock: Clock,
    /// For a prefetch, the download and file of the play on screen.
    beside: Option<(TorrentId, u32)>,
    /// The sources that did not play, in the order they were tried.
    tried: Vec<Tried>,
    /// When the play first asked for each source's file list.
    asked: HashMap<ReleaseId, TokioInstant>,
    metrics: &'m mut PlayMetrics,
    searched: bool,
    /// Request time plus [`CHOOSE_BY`], unless this is a prefetch with its own budget.
    choose_by: Option<TokioInstant>,
    /// When this play's search started, the clock for later choices' fresh budget.
    search_started: Option<TokioInstant>,
    trial_started: bool,
}

impl<'a> Walk<'a, '_> {
    fn choose_deadline(&self) -> Option<TokioInstant> {
        if self.choose_by.is_none() {
            return None;
        }
        if self.trial_started { self.search_started.map(|start| start + CHOOSE_BY) } else { self.choose_by }
    }

    fn choose_spent(&self, now: TokioInstant) -> bool {
        self.choose_deadline().is_some_and(|deadline| now >= deadline)
    }

    fn within_choose(&self, now: TokioInstant, own: Duration) -> TokioInstant {
        within(now, own, self.choose_deadline())
    }

    /// Asks for the file lists of the first [`RACED`] of `candidates` in parallel as prefetch, and
    /// answers which to try first in rank order. A higher-ranked source is given a realistic
    /// deadline to answer before a lower one may go first; a download here, a `.torrent` release,
    /// a locator, or a release whose link lost its key is not an answer that can jump the queue.
    /// If nothing answered by the deadline, the first successful answer wins; only when all fail
    /// does the first rank go.
    async fn first_listed(&mut self, candidates: &[Release]) -> usize {
        let started = TokioInstant::now();
        if self.choose_spent(started) {
            metrics::first_listed_delay(started.elapsed().as_secs_f64());
            return 0;
        }
        let raced = &candidates[..candidates.len().min(RACED)];
        let timing = self.ctx.titles.timing;
        let wait_cap = timing.file_list.min(LISTED_AFTER);
        let hard_until = self.within_choose(started, timing.file_list);
        let deadline = self.clock.end.min(hard_until);
        let choose_by = self.choose_deadline();
        let mut state: Vec<Listed> = vec![Listed::Pending; raced.len()];
        let mut grace: Vec<TokioInstant> = vec![started; raced.len()];
        let mut latest = started;
        let mut asking = JoinSet::new();
        for (index, release) in raced.iter().enumerate() {
            let Some(magnet) = magnet_for(self.ctx, self.here, release) else {
                state[index] = Listed::Ready;
                continue;
            };
            let asked = *self.asked.entry(release.id).or_insert_with(TokioInstant::now);
            let remaining = wait_cap.saturating_sub(asked.elapsed());
            grace[index] = within(started, remaining, choose_by);
            let own = deadline.min(asked + timing.file_list);
            latest = latest.max(own);
            let (reply, answer) = oneshot::channel();
            self.ctx.owner.tell(Command::Metadata {
                target: MetaTarget::Magnet(magnet),
                deadline: own.into_std(),
                reply,
            });
            asking.spawn(async move { (index, answer.await.ok().and_then(Result::ok)) });
        }
        // A list asked for by an earlier race has had part of its wait already.
        let hard_until = hard_until.min(latest);
        let chosen = loop {
            match choose_listed(&state, &grace, TokioInstant::now(), hard_until) {
                Choice::Try(index) => break index,
                Choice::Wait(until) => match tokio::time::timeout_at(until, asking.join_next()).await {
                    Ok(Some(joined)) => record_listed(&mut state, joined, self.ctx, raced, &self.title.video),
                    Ok(None) => {
                        for listed in &mut state {
                            if *listed == Listed::Pending {
                                *listed = Listed::Failed;
                            }
                        }
                    }
                    Err(_) => {}
                },
            }
        };
        metrics::first_listed_delay(started.elapsed().as_secs_f64());
        chosen
    }

    /// Whether someone picked `job` by hand. A player asks for its source by name too when the
    /// person gives up a switch from it, and when it moves to a TV.
    fn picked(&self, job: TorrentId) -> bool {
        let moves = self.ask.leaving.is_some() || matches!(self.ask.plays.opens, Opens::Only(_));
        let watches =
            || self.ask.user.as_ref().and_then(|user| self.ctx.titles.watching.watches(user, &self.title.video));
        self.ask.pin.is_some() && !(moves && watches() == Some(job))
    }

    /// Whether `release` plays as soon as it is ready. Another waits until [`Clock::quality`] for
    /// one that does.
    fn wanted(&self, release: &Release) -> bool {
        if self.own == Some(release.id) || self.season.chosen.as_ref().is_some_and(|chosen| chosen.is(release.id)) {
            return true;
        }
        let whole = self.whole.contains(&release.id);
        if !whole && !self.ask.player.plays(Quality::parse(&release.name)) {
            return false;
        }
        let Some(quality) = self.season.quality() else { return true };
        let here = matches!(release.id, ReleaseId::Torrent(id) if self.here.contains(&id));
        (!self.season.picked && whole)
            || (near(quality, &release.name) && (here || torrential_search::rank::proper(release.tier)))
    }

    /// Whether a download here plays without a search for others.
    fn at_once(&self, release: &Release) -> bool {
        let health = &self.ctx.titles.health;
        let now = torrential_core::time::now();
        let whole = self.whole.contains(&release.id);
        let here = matches!(release.id, ReleaseId::Torrent(id) if self.here.contains(&id));
        let partial_over_limit = here
            && !whole
            && !self.season.picked
            && self.own != Some(release.id)
            && self.prefers.over_limit(Quality::parse(&release.name).resolution);
        self.wanted(release)
            && !partial_over_limit
            && (whole || !(health.struck(release.id, now) || health.blocked(release.id, now)))
    }

    /// Whether the next source is the one most likely to start: beside one that should play, `under`
    /// test, or once it is `late` for the quality.
    fn falls_back(&self, late: bool, under: Option<&Test>) -> bool {
        under.map_or(late && self.season.quality().is_some(), |test| self.wanted(&test.release))
    }

    /// Of `line`, the source most likely to start: what the season last played from, or else a
    /// download here.
    fn standby<'r>(&self, line: impl Iterator<Item = &'r Release> + Clone) -> Option<&'r Release> {
        let now = torrential_core::time::now();
        let steady = |r: &&Release| {
            r.failed.is_none() && (self.whole.contains(&r.id) || !self.ctx.titles.health.struck(r.id, now))
        };
        let last = |r: &&Release| self.season.last.as_ref().is_some_and(|last| last.is(r.id));
        let here = |r: &&Release| matches!(r.id, ReleaseId::Torrent(id) if self.here.contains(&id));
        let mut steady_line = line.filter(steady);
        let mut again = steady_line.clone();
        steady_line.find(last).or_else(|| again.find(here))
    }

    /// `release`, and the torrent it is when only a link to it was found: once that downloads it is
    /// listed as the torrent.
    fn known_as(&self, release: ReleaseId) -> Vec<ReleaseId> {
        let torrent = match &release {
            ReleaseId::Torrent(_) => None,
            ReleaseId::Locator(link) => resolved_torrent(self.ctx, link).map(ReleaseId::Torrent),
        };
        [release].into_iter().chain(torrent).collect()
    }

    /// Whether a second source may start beside one that is slow to. No one waits for a prefetch,
    /// and a play to keep leaves nothing else in its folder.
    fn races(&self) -> bool {
        self.ask.pin.is_none()
            && self.beside.is_none()
            && !self.ask.held_only
            && matches!(self.ask.to, Destination::Plays)
    }

    /// Starts to test `release`, one of `of` sources, beside those in `race`.
    fn begin(
        &mut self,
        release: Release,
        of: u32,
        race: &mut Race<'a>,
        report: &mut (impl FnMut(AttemptEvent) + Send),
    ) {
        let scene = Scene {
            ctx: self.ctx,
            ask: self.ask,
            title: self.title,
            here: self.here,
            end: self.clock.end,
            beside: self.beside,
        };
        let path = match release.id {
            ReleaseId::Torrent(id) if self.here.contains(&id) => PlayPath::Held,
            ReleaseId::Locator(_) => PlayPath::Locator,
            _ => PlayPath::Search,
        };
        self.trial_started = true;
        self.metrics.path = path;
        if path == PlayPath::Held && !self.searched {
            self.metrics.cached = Cached::Local;
        }
        self.metrics.first_trial();
        let rank = race.taken(&self.tried).len() as u32 + 1;
        let asked = *self.asked.entry(release.id).or_insert_with(TokioInstant::now);
        let searching = !self.searched && !self.ask.held_only;
        let others = self.ask.pin.is_none() && (searching || of > rank);
        // No one waits for a prefetch.
        let left = self.beside.is_none().then(|| Left {
            titles: &scene.ctx.titles,
            release: self.known_as(release.id),
            video: self.title.video.clone(),
            since: TokioInstant::now(),
        });
        // One that starts beside another as good may never play, so nothing leaves to make room for it.
        let mut others_running = race.tests.iter().chain(race.ready.iter().map(|ready| &ready.test)).peekable();
        let spare = others_running.peek().is_some()
            && (!self.wanted(&release) || others_running.any(|test| self.wanted(&test.release)));
        race.full &= !race.tests.is_empty();
        let (tell, steps) = mpsc::unbounded_channel();
        let tested = release.clone();
        let running = Box::pin(async move {
            let mut trial = Trial { owner: &scene.ctx.owner, hold: None, phases: Vec::new() };
            let result = trial.run(scene, &tested, asked, others, spare, &tell).await;
            Box::new((trial, result))
        });
        let since = TokioInstant::now();
        let test = Test {
            release,
            rank,
            of,
            path,
            spare,
            since,
            check: None,
            stuck: false,
            left,
            steps,
            running: Some(running),
            over: None,
        };
        if race.tests.is_empty() {
            test.announce(report);
        }
        race.raced |= !race.tests.is_empty() || race.ready.is_some();
        race.tests.push(test);
    }

    /// Takes in what the sources in `race` have to say, of which the person sees the first, and
    /// answers how the play ended once it is over: it plays, or the engine is going away. The first
    /// to start plays, unless there is still time for one of the wanted quality.
    async fn hear(
        &mut self,
        event: Event<'a>,
        race: &mut Race<'a>,
        report: &mut (impl FnMut(AttemptEvent) + Send),
    ) -> Option<Outcome> {
        let (at, (mut trial, result)) = match event {
            Event::Step(at, Step::Stuck) => {
                race.tests[at].stuck = true;
                return None;
            }
            Event::Step(at, Step::Check(check)) => {
                race.tests[at].check = Some(check);
                if at == 0 {
                    report(AttemptEvent::Check { check });
                }
                return None;
            }
            Event::Over(at, over) => (at, *over),
        };
        let mut test = race.tests.remove(at);
        test.judged();
        for (phase, elapsed) in std::mem::take(&mut trial.phases) {
            self.metrics.record_phase(phase, elapsed);
        }
        match result {
            Ok(started) => {
                let held_back = self.races() && TokioInstant::now() < self.clock.quality && !self.wanted(&test.release);
                let ready = Ready { test, trial, started, held_back };
                if !held_back {
                    return Some(self.play(ready, race, report).await);
                }
                match &race.ready {
                    None => race.ready = Some(ready),
                    Some(_) => race.passed.push(ready.test.release.id),
                }
                if let Some(first) = race.tests.first().filter(|_| at == 0) {
                    first.announce(report);
                }
                None
            }
            Err(reason) if test.spare && refused(&reason) == Some(ErrorCode::DiskFull) => {
                trial.give_up().await;
                // It may have its turn once the other is out.
                race.full = true;
                None
            }
            Err(reason) => {
                trial.give_up().await;
                if at > 0 {
                    test.announce(report);
                }
                self.pass_over(&test.release, *reason, report);
                if let Some(first) = race.tests.first() {
                    first.announce(report);
                }
                None
            }
        }
    }

    /// `ready` plays, and the sources beside it stop. Those that had long enough were too slow.
    async fn play(
        &mut self,
        ready: Ready<'a>,
        race: &mut Race<'a>,
        report: &mut (impl FnMut(AttemptEvent) + Send),
    ) -> Outcome {
        let Ready { test, trial, started, held_back } = ready;
        if race.raced {
            metrics::title_play_race(match &self.season.last {
                _ if test.rank == 1 => RaceWinner::First,
                Some(last) if last.is(test.release.id) => RaceWinner::LastWorking,
                _ => RaceWinner::Next,
            });
        }
        let on_screen = !held_back && race.tests.first().is_none_or(|first| first.rank > test.rank);
        let enough = self.ctx.titles.timing.second * 2 / 3;
        for mut slower in race.tests.drain(..) {
            slower.judged();
            let waited = slower.since.elapsed();
            if waited >= enough {
                self.pass_over(&slower.release, Skip::NoData { waited_s: seconds(waited) }, report);
            }
        }
        race.ready = None;
        if !on_screen {
            test.announce(report);
        }
        self.metrics.path = test.path;
        self.won(test.release.clone(), trial, started, report).await
    }

    /// `release` does not play, for `reason`. It joins `tried`.
    fn pass_over(&mut self, release: &Release, reason: Skip, report: &mut (impl FnMut(AttemptEvent) + Send)) {
        metrics::title_play_attempt(AttemptResult::Skipped, skip_reason(&reason));
        if self.ask.hidden.incognito.is_none() {
            log(&format!("{} does not play from {}: {reason}", self.title.name(), sanitize(&release.name)));
        }
        let (health, video, now) = (&self.ctx.titles.health, &self.title.video, torrential_core::time::now());
        let blamed = match (&reason, self.ask.replace) {
            // It is the source this play replaces, by another name.
            (Skip::Stalled, Some(replaced)) => health.why(ReleaseId::Torrent(replaced), video, now).is_some(),
            // A full disk or an engine that stops says nothing of the source.
            _ => !matches!(
                refused(&reason),
                Some(ErrorCode::DiskFull | ErrorCode::StorageError | ErrorCode::DaemonUnavailable)
            ),
        };
        for id in self.known_as(release.id).into_iter().filter(|_| blamed) {
            health.failed(id, video, reason.clone(), now);
        }
        self.ctx.search.forget_live(release.id);
        report(AttemptEvent::Skipped { release: release.id, reason: reason.clone() });
        self.tried.push(Tried { release: release.id, reason });
    }

    /// `release` plays: ends its trial and the play.
    async fn won(
        &mut self,
        release: Release,
        mut trial: Trial<'a>,
        (job, file, arrived): (Job, u32, bool),
        report: &mut (impl FnMut(AttemptEvent) + Send),
    ) -> Outcome {
        let ctx = self.ctx;
        let id = job.id;
        let user = self.ask.user.as_ref();
        let prefetch = self.beside.is_some();
        let played = async {
            ctx.owner.ask(|reply| Command::Played { id, reply }).await?;
            match user.filter(|_| !prefetch) {
                Some(user) => ctx.titles.shelf.join(user, id, torrential_core::time::now()),
                None => Ok(()),
            }
        };
        if let Err(error) = played.await {
            return ended(report, Outcome::Failed { error, tried: std::mem::take(&mut self.tried) });
        }
        metrics::title_play_attempt(AttemptResult::Played, AttemptReason::None);
        let found_as = job.title.as_ref().and_then(|link| link.release);
        let mut known: Vec<ReleaseId> = [release.id, ReleaseId::Torrent(id)].into_iter().chain(found_as).collect();
        known.dedup();
        for release in &known {
            ctx.titles.health.plays(*release, &self.title.video, arrived);
        }
        // It came in where these did not, so the network was not what held them up. One that lacked
        // only its index is a last resort for this video, and counts toward no block.
        let replaced = self.ask.replace.map(ReleaseId::Torrent);
        let spared = replaced.filter(|_| self.index_late);
        if let Some(stuck) = replaced.filter(|_| prefetch) {
            ctx.titles.health.failed(stuck, &self.title.video, Skip::Stalled, torrential_core::time::now());
        }
        let tried = self.tried.iter().map(|tried| self.known_as(tried.release)).chain(replaced.map(|r| vec![r]));
        let slower = tried.filter(|names| spared.is_none_or(|spared| !names.contains(&spared))).flatten();
        for release in slower.filter(|_| arrived) {
            ctx.titles.health.counts(release, &self.title.video, torrential_core::time::now());
        }
        if self.ask.hidden.incognito.is_none() {
            log(&format!("{} plays from {}", self.title.name(), sanitize(&release.name)));
        }
        trial.hold = None;
        let video = self.title.video.clone();
        if let Some(user) = user.filter(|_| !prefetch)
            && matches!(self.ask.to, Destination::Plays)
            && self.ask.hidden.incognito.is_none()
        {
            let ask = self.ask;
            let span = release.span.unwrap_or_else(|| self.title.video.episode.map_or(Span::Film, Span::Episode));
            let seed = Seed { player: ask.player, plays: ask.plays, hidden: ask.hidden.clone(), job: id, file, span };
            ctx.titles.prefetch.seed(user, &video, seed);
        }
        if let Some(user) = user.filter(|_| !prefetch)
            && matches!(self.ask.to, Destination::Plays)
            && self.ask.hidden.incognito.is_none()
        {
            let source = choice::Source { release: release.id, job: id, name: release.name.clone() };
            let picked = self.picked(id);
            let converted = !self.ask.player.plays(Quality::parse(&release.name));
            let counts = picked || self.counts;
            let changed =
                (self.ask.why == Some(Why::Picked)).then(|| choice::change(self.before, Quality::parse(&release.name)));
            ctx.titles.watching.starts(user, &video, Started { source, known, picked, converted, counts, changed });
        }
        let resume_at = resume_at(ctx, user, &video);
        let hears = ctx.titles.hears(self.title, self.prefers.clone()).await;
        let tried = std::mem::take(&mut self.tried);
        let played = Played { name: self.title.name(), video, release, job: id, file, resume_at, hears, tried };
        let outcome = ended(report, Outcome::Played(Box::new(played)));
        // Someone else may watch either, so each stops only once no one streams it. A prefetch may
        // leave the pack on screen, which goes on.
        let on_screen = self.beside.map(|(job, _)| job);
        let left = [self.ask.replace, self.ask.leaving].into_iter().flatten();
        for old in left.filter(|old| *old != id && Some(*old) != on_screen) {
            ctx.owner.tell(Command::LetGo { id: old });
        }
        outcome
    }
}

impl PlayTitle {
    /// Whether this play may try `release`: never the download it replaces, only the pinned
    /// release when one is, one likely not the title only when pinned, and never one whose name
    /// says a codec the screen does not decode, held here or not. A trial checks again once it
    /// knows the release's torrent. A resolved locator also matches its torrent's hash, so
    /// replacing a stalled torrent skips its locator row and a pin on its old locator ID still
    /// plays it.
    fn may_try(&self, release: &Release, resolve: impl Fn(&LocatorId) -> Option<TorrentId>) -> bool {
        let rejected = release.demoted.as_ref().is_some_and(|demoted| demoted.rejected);
        let resolved = match release.id {
            ReleaseId::Torrent(id) => Some(id),
            ReleaseId::Locator(id) => resolve(&id),
        };
        let replaces = self.replace.is_some_and(|old| release.id == ReleaseId::Torrent(old) || resolved == Some(old));
        let pinned = match self.pin {
            None => !rejected,
            Some(pin) => {
                release.id == pin
                    || match pin {
                        ReleaseId::Locator(id) => {
                            resolve(&id).is_some_and(|found| release.id == ReleaseId::Torrent(found))
                        }
                        ReleaseId::Torrent(_) => false,
                    }
            }
        };
        !replaces && pinned && self.plays.decodes(Quality::parse(&release.name))
    }

    /// Whether `release` may take over from a source that froze, in the resolution `before`.
    fn good_enough(&self, release: &Release, before: Option<Resolution>) -> bool {
        self.why != Some(Why::Stalled)
            || before.is_none_or(|before| {
                matches!(
                    choice::change(Some(before), Quality::parse(&release.name)),
                    SourceChange::Higher | SourceChange::Same
                )
            })
    }
}

/// The torrent identity a locator release resolves to, including one resolved in the burst.
fn resolved_torrent(ctx: &Ctx, id: &LocatorId) -> Option<TorrentId> {
    ctx.search.locators().cached_by_locator(id).map(|found| found.hash.id())
}

/// What the metadata race knows of one ranked candidate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Listed {
    Pending,
    Ready,
    Matched,
    Mismatch,
    NoVideo,
    Failed,
}

/// What the file-list race does next: try a ranked candidate now, or wait for a probe answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    Try(usize),
    Wait(TokioInstant),
}

/// The next choice of the file-list race from what is known of each ranked candidate: the first
/// `Ready` or `Matched` rank wins; otherwise a pending rank waits out its `grace`, then the race
/// waits until `hard_until` for an answer before falling back to the first mismatch.
fn choose_listed(state: &[Listed], grace: &[TokioInstant], now: TokioInstant, hard_until: TokioInstant) -> Choice {
    for (index, listed) in state.iter().enumerate() {
        match listed {
            Listed::Matched | Listed::Ready => return Choice::Try(index),
            Listed::Pending if now < grace[index] => return Choice::Wait(grace[index]),
            _ => {}
        }
    }
    if now < hard_until && state.contains(&Listed::Pending) {
        return Choice::Wait(hard_until);
    }
    Choice::Try(first_rank(state, Listed::Mismatch).unwrap_or(0))
}

fn first_rank(state: &[Listed], kind: Listed) -> Option<usize> {
    state.iter().position(|listed| *listed == kind)
}

fn record_listed(
    state: &mut [Listed],
    joined: Result<(usize, Option<FilesInfo>), tokio::task::JoinError>,
    ctx: &Ctx,
    raced: &[Release],
    video: &VideoRef,
) {
    let Ok((index, info)) = joined else { return };
    let Some(slot) = state.get_mut(index) else { return };
    let Some(info) = info else {
        *slot = Listed::Failed;
        return;
    };
    let release = &raced[index];
    ctx.titles.listed(release, &info.metainfo, video);
    *slot = match contents::mismatch(&release.name, release.size, &info.metainfo, video.episode) {
        None => Listed::Matched,
        Some(why) if why == contents::NO_VIDEO => Listed::NoVideo,
        Some(_) => Listed::Mismatch,
    };
}

/// The magnet a trial of `release` asks peers for its file list with. `None` for a download in
/// `here`, and for a release with a .torrent file.
fn magnet_for(ctx: &Ctx, here: &BTreeSet<TorrentId>, release: &Release) -> Option<Magnet> {
    if matches!(release.id, ReleaseId::Torrent(id) if here.contains(&id))
        || !matches!(ctx.search.torrent_url(release), Ok(None))
    {
        return None;
    }
    match (&release.magnet, release.id) {
        (Some(uri), _) => magnet::parse(uri).ok(),
        (None, ReleaseId::Torrent(id)) => Some(magnet::from_hash(InfoHash::V1(*id.as_bytes()))),
        (None, ReleaseId::Locator(_)) => None,
    }
}

/// Asks peers for the file lists of `releases`, so a play of one soon finds it here. The owner
/// keeps what arrives and drops each probe once nobody waits for it, so a probe never downloads.
pub fn fetch_early(ctx: &Ctx, here: &BTreeSet<TorrentId>, releases: &[Release]) {
    let deadline = std::time::Instant::now() + ctx.titles.timing.file_list;
    for magnet in releases.iter().filter_map(|release| magnet_for(ctx, here, release)) {
        let (reply, _) = oneshot::channel();
        ctx.owner.tell(Command::Metadata { target: MetaTarget::Magnet(magnet), deadline, reply });
    }
}

/// The sources of `line` a play tries next: those not `taken`, as many as it has left of its
/// `tries`.
fn next_up(line: Vec<Release>, taken: &[Tried], tries: usize) -> Vec<Release> {
    let ids: HashSet<ReleaseId> = taken.iter().map(|t| t.release).collect();
    line.into_iter().filter(|r| !ids.contains(&r.id)).take(tries.saturating_sub(taken.len())).collect()
}

/// `line` without its `blocked` sources. Once the search has `answered` with no other that the
/// play `may_try`, as after the network was down for a while, they are all there is.
fn unblocked(
    line: Vec<Release>,
    answered: bool,
    may_try: impl Fn(&Release) -> bool,
    blocked: impl Fn(&Release) -> bool,
) -> Vec<Release> {
    let (blocked, open): (Vec<Release>, Vec<Release>) = line.into_iter().partition(blocked);
    if answered && !open.iter().any(may_try) { blocked } else { open }
}

/// Notes that a source was too slow when the person leaves after waiting on it for long, so they do
/// not wait for it again. Once the trial is over its `release` is empty.
struct Left<'a> {
    titles: &'a Titles,
    release: Vec<ReleaseId>,
    video: VideoRef,
    since: TokioInstant,
}

impl Drop for Left<'_> {
    fn drop(&mut self) {
        let waited = self.since.elapsed();
        if waited >= self.titles.timing.silent {
            for id in &self.release {
                let why = Skip::NoData { waited_s: seconds(waited) };
                self.titles.health.failed(*id, &self.video, why, torrential_core::time::now());
            }
        }
    }
}

/// The file of download `id` that the video of `title` plays from.
async fn held_file(ctx: &Ctx, plays: Plays, title: &Resolved, id: TorrentId) -> Option<u32> {
    let number = title.video.episode.and_then(|episode| absolute(&title.details, episode));
    let metainfo = ctx.owner.ask(|reply| Command::Cached { id, reply }).await.ok().flatten()?;
    let playable = video_of(&metainfo, title.video.episode, number, plays, ctx.media.ffmpeg.converts());
    playable.ok().map(|playable| playable.video)
}

/// The downloads of `jobs` that have all of the video of `title` already.
pub async fn whole(ctx: &Ctx, plays: Plays, title: &Resolved, jobs: &[Job]) -> HashSet<ReleaseId> {
    let mut whole = HashSet::new();
    let holds = |job: &&Job| {
        job.title.as_ref().is_some_and(|link| link.title == title.video.title && link.span.covers(title.video.episode))
    };
    for id in jobs.iter().filter(holds).map(|job| job.id) {
        let Some(index) = held_file(ctx, plays, title, id).await else { continue };
        let Ok(file) = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await else { continue };
        let here = file.complete || {
            let progress = ctx.engine.ask(move |engine| engine.file_progress(id)).await;
            progress.is_ok_and(|files| files.get(index as usize).is_some_and(|bytes| *bytes >= file.size))
        };
        if here {
            whole.insert(ReleaseId::Torrent(id));
        }
    }
    whole
}

/// What every source of a play is tested for.
#[derive(Clone, Copy)]
struct Scene<'a> {
    ctx: &'a Ctx,
    ask: &'a PlayTitle,
    title: &'a Resolved,
    here: &'a BTreeSet<TorrentId>,
    end: TokioInstant,
    beside: Option<(TorrentId, u32)>,
}

/// The download and the file that play, and whether any of the file arrived during the trial, or
/// why the source does not play.
type Tested = Result<(Job, u32, bool), Box<Skip>>;

type Running<'a> = Pin<Box<dyn Future<Output = Box<(Trial<'a>, Tested)>> + Send + 'a>>;

/// A source under test. Dropped, it is given up.
struct Test<'a> {
    release: Release,
    rank: u32,
    of: u32,
    path: PlayPath,
    spare: bool,
    since: TokioInstant,
    /// The last step it reached.
    check: Option<Check>,
    stuck: bool,
    left: Option<Left<'a>>,
    steps: mpsc::UnboundedReceiver<Step>,
    running: Option<Running<'a>>,
    /// How it ended, until every step before that is heard.
    over: Option<Box<(Trial<'a>, Tested)>>,
}

/// A source that could play now.
struct Ready<'a> {
    test: Test<'a>,
    trial: Trial<'a>,
    started: (Job, u32, bool),
    /// It waited for one of the wanted quality, off the screen.
    held_back: bool,
}

impl Test<'_> {
    /// Puts it on the screen as the source under test.
    fn announce(&self, report: &mut impl FnMut(AttemptEvent)) {
        report(AttemptEvent::Trying { rank: self.rank, of: self.of, release: self.release.clone() });
        if let Some(check) = self.check {
            report(AttemptEvent::Check { check });
        }
    }

    /// How it did is known, so leaving now says nothing of it.
    fn judged(&mut self) {
        if let Some(left) = &mut self.left {
            left.release.clear();
        }
    }
}

/// What a trial tells the race while it runs.
enum Step {
    Check(Check),
    /// The source sends, but what a player reads first is still missing after as long as a second
    /// source waits.
    Stuck,
}

/// What the test at a place in a race has to say.
enum Event<'a> {
    Step(usize, Step),
    Over(usize, Box<(Trial<'a>, Tested)>),
}

/// The sources under test at once, in the order they began.
#[derive(Default)]
struct Race<'a> {
    tests: Vec<Test<'a>>,
    /// An event taken from `next` and yet to be heard.
    heard: Option<Event<'a>>,
    /// The one that plays when none of the wanted quality starts in time.
    ready: Option<Ready<'a>>,
    /// Sources that could play too, given up for `ready`.
    passed: Vec<ReleaseId>,
    /// Whether two ever ran at once.
    raced: bool,
    /// There is no room for a second source, so they run one at a time.
    full: bool,
}

impl<'a> Race<'a> {
    /// Whether another source may start beside those under test, once it is time: beside one, or
    /// beside any number that are stuck.
    fn admits(&self) -> bool {
        self.ready.is_none() && !self.full && (self.tests.len() == 1 || self.tests.iter().all(|test| test.stuck))
    }

    /// The next thing a test has to say. With no test it never returns.
    async fn next(&mut self) -> Event<'a> {
        if let Some(event) = self.heard.take() {
            return event;
        }
        std::future::poll_fn(|cx| {
            for (at, test) in self.tests.iter_mut().enumerate() {
                if let Some(running) = &mut test.running
                    && let Poll::Ready(over) = running.as_mut().poll(cx)
                {
                    test.running = None;
                    test.over = Some(over);
                }
                if let Ok(step) = test.steps.try_recv() {
                    return Poll::Ready(Event::Step(at, step));
                }
                if let Some(over) = test.over.take() {
                    return Poll::Ready(Event::Over(at, over));
                }
            }
            Poll::Pending
        })
        .await
    }

    /// The sources that are not to be tried next: those `tried`, and those that did or may start.
    fn taken(&self, tried: &[Tried]) -> Vec<Tried> {
        let ready = self.ready.iter().map(|ready| ready.test.release.id);
        let others = self.tests.iter().map(|test| test.release.id).chain(ready).chain(self.passed.iter().copied());
        tried.iter().cloned().chain(others.map(|release| Tried { release, reason: Skip::Stalled })).collect()
    }
}

/// The trial of a source. Dropped before it plays, it gives the source up.
struct Trial<'a> {
    owner: &'a OwnerHandle,
    /// Its hold on the download, from before it asks for one until that download plays.
    hold: Option<Hold>,
    phases: Vec<(Phase, Duration)>,
}

impl Trial<'_> {
    /// Checks `release` for `scene`, telling `steps` each step, and answers the download and the file that play, and
    /// whether any of the file arrived meanwhile. Its file list has been on its way since `asked`.
    /// With `others` to try, it gets less time to send something. A `spare` one starts only if there is room.
    async fn run(
        &mut self,
        scene: Scene<'_>,
        release: &Release,
        asked: TokioInstant,
        others: bool,
        spare: bool,
        steps: &mpsc::UnboundedSender<Step>,
    ) -> Tested {
        let Scene { ctx, ask, title, here, end, beside } = scene;
        let timing = ctx.titles.timing;
        let _ = steps.send(Step::Check(Check::FileList));
        let deadline = end.min(asked + timing.file_list).max(TokioInstant::now() + ANSWER_WITHIN);
        let files_result = files(ctx, release, deadline).await;
        let (source, metainfo) = match files_result {
            Ok(found) => found,
            Err(error) if error.code != ErrorCode::MetadataTimeout => return Err(Skip::Failed { error }.into()),
            Err(_) => return Err(Skip::NoFileList { waited_s: seconds(asked.elapsed()) }.into()),
        };
        // A download here is listed at the size of its chosen files, not of its torrent.
        let here = matches!(release.id, ReleaseId::Torrent(id) if here.contains(&id));
        let listing = Release { size: release.size.filter(|_| !here), ..release.clone() };
        ctx.titles.listed(&listing, &metainfo, &title.video);
        // A release found by its .torrent link names no torrent until the file is read.
        if let Some(stalled) = ask.replace
            && download_of(ctx, &source).await == Some(stalled)
        {
            return Err(Skip::Stalled.into());
        }
        let remux = ctx.media.ffmpeg.converts();
        let number = title.video.episode.and_then(|episode| absolute(&title.details, episode));
        let playable = video_of(&metainfo, title.video.episode, number, ask.plays, remux)?;
        let size = metainfo.files[playable.video as usize].size;
        let head = beside.map(|_| prefetch::head_bytes(size, title.details.runtime_min));
        if let (Some((current, file)), Some(head), Source::Download(id)) = (beside, head, &source) {
            if *id == current {
                prefetch::after(ctx, current, file, metainfo.files[file as usize].size).await;
            }
            if prefetch::here(ctx, *id, playable.video, head, size).await
                && let Ok(mut jobs) = ctx.owner.ask(|reply| Command::Status { refs: vec![id.to_hex()], reply }).await
                && !jobs.is_empty()
            {
                return Ok((jobs.remove(0), playable.video, false));
            }
        }
        // ffmpeg comes while the download starts, when the screen cannot read this file itself.
        if !ask.plays.opens(&metainfo.files[playable.video as usize].path, false) {
            let _ = ctx.media.ffmpeg.fetch();
        }

        let _ = steps.send(Step::Check(Check::Start));
        let span = release.span.unwrap_or_else(|| title.video.episode.map_or(Span::Film, Span::Episode));
        let link = TitleLink { title: title.video.title.clone(), span, release: Some(release.id) };
        let hold = Hold::fresh();
        // Held before the owner is asked, so a play that goes away at any point after gives it up.
        self.hold = Some(hold);
        let finish = match (&ask.to, head) {
            (_, Some(_)) => Finish::Prefetch,
            (Destination::Plays, None) => Finish::Stream,
            (Destination::Folder(_), None) => Finish::Keep,
        };
        // The bytes of the video that were here before. A piece it shares with the episode beside it
        // may be, and says nothing of its peers now.
        let mut before = (!matches!(source, Source::Download(_))).then_some(0);
        let play = PlayCommand {
            source,
            to: ask.to.clone(),
            files: [playable.video].into_iter().chain(playable.subtitles.iter().copied()).collect(),
            setup_max_size: (ctx.preferences)().max_size,
            title: Some(TitlePlay { link, hold }),
            finish,
            hidden: ask.hidden.clone(),
            spare,
        };
        let start_started = TokioInstant::now();
        let start_result = ctx.owner.ask(|reply| Command::Play { play: Box::new(play), reply }).await;
        self.phases.push((Phase::Start, start_started.elapsed()));
        let (job, _) = start_result.map_err(|error| match error.code {
            ErrorCode::TooLarge | ErrorCode::DiskFull => Skip::TooLarge { error },
            _ => Skip::Failed { error },
        })?;
        let video = &metainfo.files[playable.video as usize];
        match head {
            Some(head) => prefetch::fetch_head(ctx, job.id, playable.video, head, size),
            None => downloads::fetch_end(ctx, job.id, playable.video, video),
        }

        let _ = steps.send(Step::Check(Check::FirstBytes));
        let begun = TokioInstant::now();
        let left = if head.is_some() { Duration::MAX } else { end.saturating_duration_since(begun) };
        let quiet = if others && head.is_none() { timing.silent } else { timing.first_bytes };
        let quiet = quiet.min(timing.first_bytes).min(left);
        // One that sends data may take longer over its first piece, and with no other to try as
        // long as the play has.
        let most = if others { timing.first_bytes.max(quiet).min(left) } else { left };
        // A browser that is sent the picture of a Matroska file as it is starts only once the
        // file's index is here, for the engine cuts the picture at its keyframes.
        let mut indexed = head.is_some()
            || ask.plays.opens != Opens::Browser
            || filetype::Container::of_path(&video.path) != Some(filetype::Container::Mkv)
            || !ask.player.copies(Quality::parse(&release.name));
        let mut index = std::pin::pin!(media::fetch_index(ctx, job.id, playable.video));
        let (mut sent, mut stuck) = (false, false);
        let enough = prefetch::rate(size, title.details.runtime_min) / TOO_THIN;
        let start = prefetch::head_bytes(size, title.details.runtime_min);
        let (mut unheld, mut silent, mut looked) = (Duration::ZERO, Duration::ZERO, begun);
        let mut look = tokio::time::interval(LOOK_EVERY);
        loop {
            tokio::select! {
                _ = look.tick() => {}
                () = &mut index, if sent && !indexed => indexed = true,
            }
            let id = job.id;
            let tick = looked.elapsed();
            looked = TokioInstant::now();
            if head.is_none() || !prefetch::held_back(ctx, id).await {
                unheld += tick;
                silent += tick;
            }
            let now = match ctx.owner.ask(|reply| Command::Status { refs: vec![id.to_hex()], reply }).await {
                Ok(mut jobs) if !jobs.is_empty() => jobs.remove(0),
                Ok(_) => {
                    let error = Error::new(ErrorCode::NotFound, "the download is gone");
                    return Err(Skip::Failed { error }.into());
                }
                Err(error) => return Err(Skip::Failed { error }.into()),
            };
            if now.progress.down_rate > enough {
                silent = Duration::ZERO;
            }
            let file = playable.video;
            let here = ctx
                .engine
                .ask(move |engine| {
                    let bytes = engine.file_progress(id)?.get(file as usize).copied().unwrap_or(0);
                    let arrived = before.is_some_and(|before| bytes > before);
                    let ahead = engine.written(id, file, 0, start, 1)?.iter().all(|slice| slice.is_complete());
                    let sent = arrived || ahead;
                    let readable = sent && (head.is_some() || downloads::opened(engine, id, file, size)?);
                    Ok((bytes, arrived, sent, readable))
                })
                .await
                .ok()
                .filter(|_| now.status != JobStatus::Checking);
            let (mut arrived, mut starts) = (before == Some(0), false);
            sent = false;
            if let Some((bytes, came, some, readable)) = here {
                before.get_or_insert(bytes);
                (arrived, sent, starts) = (came, some, (readable && indexed) || bytes >= size);
            }
            let sends = silent < quiet / STOPPED;
            // One that lacks only what a player reads first is waited for beside a second source.
            // With no better one by the end, it plays, and the player waits for the rest.
            let within = match (sends, sent) {
                (true, true) => left,
                (true, false) => most,
                (false, _) => quiet,
            };
            starts |= sent && unheld >= within && (sends || !others);
            if sent && !starts && !stuck && unheld >= timing.second {
                stuck = true;
                let _ = steps.send(Step::Stuck);
            }
            if let Some(outcome) = first_bytes(&now.status, starts, unheld, within) {
                self.phases.push((Phase::FirstPiece, begun.elapsed()));
                return outcome.map(|()| (now, file, arrived)).map_err(Box::new);
            }
        }
    }

    /// Gives the source up, and waits until the owner has started to put its download back.
    async fn give_up(&mut self) {
        if let Some(hold) = self.hold.take() {
            let _ = self.owner.ask(|reply| Command::Release { hold, reply }).await;
        }
    }
}

impl Drop for Trial<'_> {
    fn drop(&mut self) {
        if let Some(hold) = self.hold.take() {
            self.owner.tell(Command::Release { hold, reply: oneshot::channel().0 });
        }
    }
}

/// The source of `release` and its file list, from a download on this machine, from the
/// release's .torrent file as the engine kept it or fetches it now, or from peers, by `deadline`. The owner judges the deadline for a file
/// list from peers, so one that arrived in time counts however long a slow disk keeps the owner
/// from answering.
async fn files(ctx: &Ctx, release: &Release, deadline: TokioInstant) -> Result<(Source, Arc<Metainfo>), Error> {
    let started = TokioInstant::now();
    let result = files_inner(ctx, release, deadline).await;
    let outcome = match &result {
        Ok(_) => FetchOutcome::Ok,
        Err(error) if error.code == ErrorCode::MetadataTimeout || torrential_search::timed_out(error) => {
            FetchOutcome::Timeout
        }
        Err(_) => FetchOutcome::Failed,
    };
    metrics::torrent_fetch(FetchKind::FileList, outcome, started.elapsed().as_secs_f64());
    result
}

async fn files_inner(ctx: &Ctx, release: &Release, deadline: TokioInstant) -> Result<(Source, Arc<Metainfo>), Error> {
    if let ReleaseId::Torrent(id) = release.id
        && ctx.owner.ask(|reply| Command::Status { refs: vec![id.to_hex()], reply }).await.is_ok()
    {
        let info = downloads::metadata(ctx, MetaTarget::Job(id), deadline.into_std()).await?;
        return Ok((Source::Download(id), info.metainfo));
    }
    let cached = match release.id {
        ReleaseId::Torrent(id) => ctx.owner.ask(|reply| Command::Cached { id, reply }).await.ok().flatten(),
        ReleaseId::Locator(id) => ctx.owner.ask(|reply| Command::CachedLocator { id, reply }).await.ok().flatten(),
    };
    let source = tokio::time::timeout_at(deadline, downloads::release_source(ctx, release.clone(), cached))
        .await
        .map_err(|_| Error::new(ErrorCode::MetadataTimeout, "the .torrent file did not arrive in time"))??;
    match source {
        Source::Magnet(magnet) => {
            let info = downloads::metadata(ctx, MetaTarget::Magnet(magnet), deadline.into_std()).await?;
            let source = match info.download {
                Some(_) => Source::Download(info.id),
                None => Source::Torrent { metainfo: (*info.metainfo).clone(), origin: Origin::Peers },
            };
            Ok((source, info.metainfo))
        }
        Source::Torrent { metainfo, origin } => {
            let shared = Arc::new(metainfo.clone());
            Ok((Source::Torrent { metainfo, origin }, shared))
        }
        Source::Download(id) => {
            let info = downloads::metadata(ctx, MetaTarget::Job(id), deadline.into_std()).await?;
            Ok((Source::Download(id), info.metainfo))
        }
    }
}

/// The download on this machine that `source` is, by either hash of its torrent.
async fn download_of(ctx: &Ctx, source: &Source) -> Option<TorrentId> {
    let reference = match source {
        Source::Download(id) => id.to_hex(),
        Source::Magnet(magnet) => magnet.uri.clone(),
        Source::Torrent { metainfo, .. } => magnet::from_hash(metainfo.info_hash).uri,
    };
    let jobs = ctx.owner.ask(|reply| Command::Status { refs: vec![reference], reply }).await.ok()?;
    jobs.first().map(|job| job.id)
}

fn seconds(elapsed: Duration) -> u32 {
    elapsed.as_secs_f64().round() as u32
}

/// The file of the film, or of `episode` in a pack, and its subtitles, or why none plays on a
/// screen that `plays` them. A torrent that holds only sample clips holds no video. `number` is
/// the episode's counted from the series' first, which finds it in a pack that counts so when no
/// file names its season and episode.
fn video_of(
    metainfo: &Metainfo,
    episode: Option<Episode>,
    number: Option<u32>,
    plays: Plays,
    remux: bool,
) -> Result<Playable, Box<Skip>> {
    let listing = metainfo.listing();
    let torrent = sanitize(&metainfo.name);
    let playable = match episode {
        Some(episode) => stream::episode(&listing, &torrent, episode)
            .or_else(|| stream::counted(&listing, &torrent, episode, number?)),
        None => stream::pick(&listing, plays),
    };
    let playable = playable.filter(|p| !stream::is_sample(&listing[p.video as usize].path)).ok_or(Skip::NoVideo)?;
    let path = &listing[playable.video as usize].path;
    if plays.opens(path, remux) {
        Ok(playable)
    } else {
        let container = filetype::extension(path);
        let skip = match plays.opens {
            Opens::Only(_) => Skip::NotOnTv { container },
            Opens::Browser | Opens::Any => Skip::Unplayable { container },
        };
        Err(skip.into())
    }
}

/// Whether a download under test has started: the video `starts`, or the download is done. A
/// download that fails, or that gets nothing `within` its start, will not do.
fn first_bytes(status: &JobStatus, starts: bool, waited: Duration, within: Duration) -> Option<Result<(), Skip>> {
    match status {
        JobStatus::Done { .. } => Some(Ok(())),
        _ if starts => Some(Ok(())),
        JobStatus::Error { error } => Some(Err(Skip::Failed { error: error.clone() })),
        _ if waited >= within => Some(Err(Skip::NoData { waited_s: seconds(waited) })),
        _ => None,
    }
}

/// The error a source was refused with.
fn refused(reason: &Skip) -> Option<ErrorCode> {
    match reason {
        Skip::Failed { error } | Skip::TooLarge { error } => Some(error.code),
        _ => None,
    }
}

/// Why no source played `name`.
fn failure(name: &str, tried: &[Tried], pinned: bool, replacing: bool) -> Error {
    let every = |skip: fn(&Skip) -> bool| tried.iter().all(|t| skip(&t.reason));
    if tried.is_empty() {
        return Error::new(ErrorCode::NoSource, format!("no source of {name} was found"))
            .with_hint("search the torrents for it by name");
    }
    if every(|s| matches!(s, Skip::Unplayable { .. })) {
        return Error::new(ErrorCode::NoSource, format!("no source of {name} plays in the browser without ffmpeg"))
            .with_hint(format!("{}, then play it again", crate::ffmpeg::INSTALL));
    }
    if every(|s| matches!(s, Skip::NotOnTv { .. })) {
        return Error::new(ErrorCode::NoSource, format!("no source of {name} comes in a container the TV plays"))
            .with_hint("play it here, or choose a source in MKV or MP4");
    }
    if every(|s| matches!(s, Skip::TooLarge { .. }))
        && let Some(Skip::TooLarge { error }) = tried.first().map(|t| &t.reason)
    {
        return error.clone();
    }
    let (message, hint) = match (pinned, replacing) {
        (true, _) => (format!("this source of {name} does not play now"), "let torrential choose a source"),
        (false, true) => {
            (format!("no other source of {name} plays now"), "keep waiting on this one, or try again later")
        }
        (false, false) => (format!("no source of {name} plays now"), "try again later, or choose a source"),
    };
    Error::new(ErrorCode::NoSource, message).with_hint(hint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::fake;
    use torrential_core::{InfoHash, LocatorId};

    /// What a play tries unless config.yaml says.
    const TRIES: usize = 6;

    fn release(n: u8) -> Release {
        Release {
            id: ReleaseId::Torrent(TorrentId::from_bytes([n; 20])),
            name: format!("release {n}"),
            size: None,
            seeders: None,
            leechers: None,
            published: None,
            category: None,
            flags: BTreeSet::new(),
            sources: Vec::new(),
            magnet: None,
            torrent_url: None,
            info_url: None,
            span: None,
            swarm: None,
            spoken: None,
            failed: None,
            seeds: Vec::new(),
            live: None,
            mismatch: None,
            demoted: None,
            tier: 0,
        }
    }

    fn numbers(releases: Vec<Release>) -> Vec<u8> {
        releases.iter().map(|r| r.name.trim_start_matches("release ").parse::<u8>().unwrap()).collect()
    }

    #[test]
    fn a_play_tries_at_most_six_sources_never_the_one_it_replaces_and_with_a_pin_only_that() {
        let ask = |replace: Option<u8>, pin: Option<u8>| PlayTitle {
            video: "tt0063350".parse().unwrap(),
            pin: pin.map(|n| release(n).id),
            replace: replace.map(|n| TorrentId::from_bytes([n; 20])),
            leaving: None,
            why: None,
            player: Player::External,
            plays: Plays::BROWSER,
            to: Destination::Plays,
            hidden: Default::default(),
            user: None,
            held_only: false,
        };
        let line: Vec<Release> = (1..=12).map(release).collect();
        type Row<'a> = (Option<u8>, Option<u8>, &'a [u8], &'a [u8]);
        let table: [Row; 5] = [
            (None, None, &[], &[1, 2, 3, 4, 5, 6]),
            (None, None, &[1, 4], &[2, 3, 5, 6]),
            (Some(2), None, &[], &[1, 3, 4, 5, 6, 7]),
            (None, Some(9), &[], &[9]),
            (None, Some(9), &[9], &[]),
        ];
        for (replace, pin, tried, expected) in table {
            let tried: Vec<Tried> =
                tried.iter().map(|n| Tried { release: release(*n).id, reason: Skip::NoVideo }).collect();
            let ask = ask(replace, pin);
            let line = line.iter().filter(|release| ask.may_try(release, |_: &LocatorId| None)).cloned().collect();
            let next = numbers(next_up(line, &tried, TRIES));
            assert_eq!(next, expected, "replacing {replace:?}, pinned to {pin:?}, {} tried", tried.len());
        }
    }

    #[test]
    fn a_play_tries_a_release_that_is_likely_not_the_title_only_when_pinned_to_it() {
        let ask = |pin: Option<u8>| PlayTitle {
            video: "tt0063350".parse().unwrap(),
            pin: pin.map(|n| release(n).id),
            replace: None,
            leaving: None,
            why: None,
            player: Player::External,
            plays: Plays::BROWSER,
            to: Destination::Plays,
            hidden: Default::default(),
            user: None,
            held_only: false,
        };
        let demoted = |n: u8, rejected: bool| Release {
            demoted: Some(torrential_core::Demoted { why: "archive.org: 42 min, expected 96".into(), rejected }),
            ..release(n)
        };
        let line = vec![release(1), demoted(2, false), demoted(3, true)];
        let tried = |ask: PlayTitle| -> Vec<u8> {
            let line = line.iter().filter(|release| ask.may_try(release, |_: &LocatorId| None)).cloned();
            numbers(line.collect())
        };
        assert_eq!(tried(ask(None)), [1, 2]);
        assert_eq!(tried(ask(Some(3))), [3]);
    }

    #[test]
    fn a_play_starts_before_its_search_ends_only_on_a_source_that_could_lead() {
        let listed = |source: &str, seeders: Option<u32>| Release {
            seeders,
            sources: vec![source.into()],
            swarm: torrential_search::rank::swarm(seeders, torrential_search::lawful(source)),
            ..release(1)
        };
        let archive = listed("archive.org", None);
        let crowded = listed("knaben", Some(40));
        let fair = listed("knaben", Some(9));
        let counted_none = listed("archive.org", Some(0));
        let here = release(2);
        let ms = Duration::from_millis;
        type Row<'a> = (Option<&'a Release>, bool, Duration, bool, bool, bool);
        let table: [Row; 18] = [
            (Some(&archive), true, ms(0), false, false, true),
            (Some(&crowded), false, ms(0), false, false, false),
            (Some(&crowded), true, ms(0), false, false, false),
            (Some(&crowded), true, ms(2499), false, false, false),
            (Some(&crowded), true, ms(2500), false, false, true),
            (Some(&crowded), false, ms(2500), false, false, false),
            (Some(&crowded), false, ms(0), false, true, true),
            (Some(&fair), true, ms(7000), false, false, false),
            (Some(&fair), false, ms(10), true, false, false),
            (Some(&fair), true, ms(10), true, false, true),
            (Some(&fair), false, ms(10), true, true, true),
            (Some(&counted_none), true, ms(7000), false, false, false),
            (Some(&counted_none), true, ms(10), true, false, true),
            (Some(&here), false, ms(7000), true, false, false),
            (None, false, ms(10), false, false, false),
            (None, false, ms(10), false, true, false),
            (None, false, ms(10), true, false, true),
            (None, false, ms(10), true, true, true),
        ];
        for (n, (first, verified, ran, answered, spent, expected)) in table.into_iter().enumerate() {
            assert_eq!(may_start(first, verified, ran, answered, spent), expected, "row {n}");
        }
    }

    #[test]
    fn the_file_list_race_tries_a_ready_rank_waits_out_a_pending_grace_then_falls_back_to_the_first_mismatch() {
        let start = TokioInstant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (pending, ready, matched, mismatch, no_video) =
            (Listed::Pending, Listed::Ready, Listed::Matched, Listed::Mismatch, Listed::NoVideo);
        let grace = [at(100), at(200)];
        assert_eq!(choose_listed(&[pending, ready], &grace, at(50), at(300)), Choice::Wait(at(100)));
        assert_eq!(choose_listed(&[matched, ready], &grace, at(50), at(300)), Choice::Try(0));
        assert_eq!(choose_listed(&[pending, pending], &grace, at(150), at(300)), Choice::Wait(at(200)));
        let early = [at(100), at(100)];
        assert_eq!(choose_listed(&[pending, no_video], &early, at(150), at(300)), Choice::Wait(at(300)));
        assert_eq!(choose_listed(&[no_video, mismatch], &early, at(150), at(300)), Choice::Try(1));
        assert_eq!(choose_listed(&[no_video], &early, at(350), at(300)), Choice::Try(0));
    }

    fn torrent(name: &str, files: &[(&str, u64)]) -> Metainfo {
        let files = files.iter().map(|(path, size)| (path.to_string(), *size)).collect();
        fake::TorrentFile { info_hash: InfoHash::V1([7; 20]), name: name.into(), files }.metainfo().unwrap()
    }

    #[test]
    fn the_video_is_the_film_or_the_episode_never_a_sample_and_a_browser_without_ffmpeg_opens_only_its_containers() {
        let film = torrent("Night", &[("Night.mp4", 900), ("Night.en.srt", 9), ("Sample.mp4", 99)]);
        let pack = torrent(
            "Harbor.Lights.S01.1080p",
            &[("Harbor.Lights.S01E01.mkv", 900), ("Harbor.Lights.S01E02.mp4", 900), ("Harbor.Lights.S01E02.srt", 9)],
        );
        let disc = torrent("Night DVD", &[("NIGHT.iso", 900), ("readme.txt", 9)]);
        let samples = torrent("Night", &[("Sample/Night.sample.mp4", 90), ("sample-night.mkv", 80)]);
        let episode = |season, episode| Some(Episode { season, episode });
        let read = |m: &Metainfo, e, remux| video_of(m, e, None, Plays::BROWSER, remux).map(|p| (p.video, p.subtitles));
        let table = [
            (read(&film, None, false), Ok((0, vec![1]))),
            (read(&pack, episode(1, 2), false), Ok((1, vec![2]))),
            (read(&pack, episode(1, 1), true), Ok((0, vec![2]))),
            (read(&pack, episode(1, 1), false), Err(Box::new(Skip::Unplayable { container: "mkv".into() }))),
            (read(&pack, episode(1, 3), true), Err(Box::new(Skip::NoVideo))),
            (read(&disc, None, true), Err(Box::new(Skip::NoVideo))),
            (read(&samples, None, true), Err(Box::new(Skip::NoVideo))),
        ];
        for (n, (got, expected)) in table.into_iter().enumerate() {
            assert_eq!(got, expected, "row {n}");
        }
        let paths = ["a.mp4", "a.M4V", "a.mov", "a.webm", "a.mkv", "a.avi", "mp4"];
        let open = |plays: Plays, remux| paths.map(|p| plays.opens(p, remux));
        assert_eq!(open(Plays::BROWSER, false), [true, true, true, true, false, false, false]);
        assert_eq!(open(Plays::BROWSER, true), [true; 7]);
        assert_eq!(open(Plays::ANY, false), [true; 7]);
    }

    #[test]
    fn a_download_under_test_starts_with_its_first_bytes_and_not_later_than_its_deadline() {
        let within = Duration::from_secs(30);
        let error = Error::new(ErrorCode::StorageError, "cannot write");
        let downloading = JobStatus::Downloading;
        let table = [
            (JobStatus::Done { finished_at: 1 }, false, 0, Some(Ok(()))),
            (downloading.clone(), true, 0, Some(Ok(()))),
            (downloading.clone(), false, 29, None),
            (JobStatus::Metadata, false, 29, None),
            (downloading.clone(), false, 30, Some(Err(Skip::NoData { waited_s: 30 }))),
            (JobStatus::Error { error: error.clone() }, false, 1, Some(Err(Skip::Failed { error }))),
        ];
        for (status, starts, waited, expected) in table {
            assert_eq!(first_bytes(&status, starts, Duration::from_secs(waited), within), expected, "{status:?}");
        }
    }

    #[test]
    fn a_failed_play_says_why_no_source_played() {
        let tried = |reason: Skip| Tried { release: release(1).id, reason };
        let too_large = Error::new(ErrorCode::DiskFull, "not enough space");
        let read = |tried: &[Tried], pinned, replacing| {
            let e = failure("Night of the Living Dead (1968)", tried, pinned, replacing);
            (e.code, e.message)
        };
        let no_source = |message: &str| (ErrorCode::NoSource, message.to_string());
        assert_eq!(read(&[], false, false), no_source("no source of Night of the Living Dead (1968) was found"));
        assert_eq!(
            read(&[tried(Skip::Unplayable { container: "mkv".into() })], false, false),
            no_source("no source of Night of the Living Dead (1968) plays in the browser without ffmpeg")
        );
        assert_eq!(
            read(&[tried(Skip::TooLarge { error: too_large.clone() })], false, false),
            (ErrorCode::DiskFull, "not enough space".into())
        );
        let mixed = [tried(Skip::NoVideo), tried(Skip::NoData { waited_s: 30 })];
        assert_eq!(read(&mixed, false, false), no_source("no source of Night of the Living Dead (1968) plays now"));
        assert_eq!(
            read(&mixed[..1], true, false),
            no_source("this source of Night of the Living Dead (1968) does not play now")
        );
        assert_eq!(
            read(&mixed, false, true),
            no_source("no other source of Night of the Living Dead (1968) plays now")
        );
    }
}
