//! The full list of the engine's Prometheus metrics: names, kinds, help text, labels, fixed label
//! values, histogram buckets, and the typed helpers that record them.

use crate::error::SourceOutcome;

pub const TITLE_PLAY_DURATION_SECONDS: &str = "torrential_title_play_duration_seconds";
pub const TITLE_PLAY_TIME_TO_PLAYING_SECONDS: &str = "torrential_title_play_time_to_playing_seconds";
pub const TITLE_PLAY_TIME_TO_FIRST_TRIAL_SECONDS: &str = "torrential_title_play_time_to_first_trial_seconds";
pub const TORRENT_FETCH_DURATION_SECONDS: &str = "torrential_torrent_fetch_duration_seconds";
pub const TITLE_PLAY_ATTEMPTS_TOTAL: &str = "torrential_title_play_attempts_total";
pub const TITLE_PLAY_CHOSEN_SEEDERS: &str = "torrential_title_play_chosen_seeders";
pub const FIRST_LISTED_DELAY_SECONDS: &str = "torrential_first_listed_delay_seconds";
pub const SEARCH_DURATION_SECONDS: &str = "torrential_search_duration_seconds";
pub const SEARCH_TOTAL: &str = "torrential_search_total";
pub const LIVE_CHECK_DURATION_SECONDS: &str = "torrential_live_check_duration_seconds";
pub const LIVE_CHECKS_TOTAL: &str = "torrential_live_checks_total";
pub const TRACKER_SCRAPES_TOTAL: &str = "torrential_tracker_scrapes_total";
pub const TRACKER_ZERO_SUPPRESSION_TOTAL: &str = "torrential_tracker_zero_suppression_total";
pub const DHT_PEERS: &str = "torrential_dht_peers";
pub const TITLE_CACHE_TOTAL: &str = "torrential_title_cache_total";
pub const TITLE_CACHE_REFRESH_DURATION_SECONDS: &str = "torrential_title_cache_refresh_duration_seconds";

const PLAY_BUCKETS: &[f64] =
    &[0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 15.0, 30.0, 60.0, 120.0, 180.0, 300.0, 600.0, 1800.0];
const FETCH_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 15.0, 20.0, 30.0, 60.0];
const SEED_BUCKETS: &[f64] =
    &[0.0, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0, 50000.0];
const FIRST_LISTED_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 30.0];
const SEARCH_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0, 6.0, 10.0, 20.0, 30.0, 60.0];
const LIVE_BUCKETS: &[f64] = &[0.05, 0.1, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0];
const DHT_BUCKETS: &[f64] = &[1.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 5000.0];
const REFRESH_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 60.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MetricKind {
    Counter,
    Gauge,
    Histogram,
}

pub struct Metric {
    pub name: &'static str,
    pub kind: MetricKind,
    pub help: &'static str,
    pub labels: &'static [&'static str],
    pub buckets: &'static [f64],
}

pub const METRICS: &[Metric] = &[
    Metric {
        name: TITLE_PLAY_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Title play phase durations in seconds.",
        labels: &["phase", "result", "cached", "trigger"],
        buckets: PLAY_BUCKETS,
    },
    Metric {
        name: TITLE_PLAY_TIME_TO_PLAYING_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time from a title play request to playback, in seconds.",
        labels: &["trigger", "cached", "result", "path"],
        buckets: PLAY_BUCKETS,
    },
    Metric {
        name: TITLE_PLAY_TIME_TO_FIRST_TRIAL_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time from a title play request to its first source trial, in seconds.",
        labels: &["trigger", "cached", "path"],
        buckets: PLAY_BUCKETS,
    },
    Metric {
        name: TORRENT_FETCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time fetching a release's source details, in seconds.",
        labels: &["kind", "outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: TITLE_PLAY_ATTEMPTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Source trials and skips during title plays.",
        labels: &["result", "reason"],
        buckets: &[],
    },
    Metric {
        name: TITLE_PLAY_CHOSEN_SEEDERS,
        kind: MetricKind::Histogram,
        help: "Seeders of the release that reached playback.",
        labels: &["confidence"],
        buckets: SEED_BUCKETS,
    },
    Metric {
        name: FIRST_LISTED_DELAY_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time spent choosing the first listed source, in seconds.",
        labels: &[],
        buckets: FIRST_LISTED_BUCKETS,
    },
    Metric {
        name: SEARCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Fresh source search durations in seconds.",
        labels: &["source", "outcome", "cached"],
        buckets: SEARCH_BUCKETS,
    },
    Metric {
        name: SEARCH_TOTAL,
        kind: MetricKind::Counter,
        help: "Source search outcomes.",
        labels: &["source", "outcome", "cached"],
        buckets: &[],
    },
    Metric {
        name: LIVE_CHECK_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Live swarm check durations in seconds.",
        labels: &["kind", "outcome"],
        buckets: LIVE_BUCKETS,
    },
    Metric {
        name: LIVE_CHECKS_TOTAL,
        kind: MetricKind::Counter,
        help: "Live swarm check outcomes.",
        labels: &["kind", "outcome"],
        buckets: &[],
    },
    Metric {
        name: TRACKER_SCRAPES_TOTAL,
        kind: MetricKind::Counter,
        help: "Tracker scrape outcomes.",
        labels: &["protocol", "outcome"],
        buckets: &[],
    },
    Metric {
        name: TRACKER_ZERO_SUPPRESSION_TOTAL,
        kind: MetricKind::Counter,
        help: "Tracker (0, 0) answers suppressed as no evidence.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: DHT_PEERS,
        kind: MetricKind::Histogram,
        help: "Peers reported by DHT replies.",
        labels: &[],
        buckets: DHT_BUCKETS,
    },
    Metric {
        name: TITLE_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Title source answer cache events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: TITLE_CACHE_REFRESH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Title source answer cache refresh durations in seconds.",
        labels: &[],
        buckets: REFRESH_BUCKETS,
    },
];

/// Registers help text for every metric with the current recorder.
pub fn describe() {
    for metric in METRICS {
        match metric.kind {
            MetricKind::Counter => metrics::describe_counter!(metric.name, metric.help),
            MetricKind::Gauge => metrics::describe_gauge!(metric.name, metric.help),
            MetricKind::Histogram => metrics::describe_histogram!(metric.name, metric.help),
        }
    }
}

/// Each histogram's name and fixed bucket bounds.
pub fn histogram_buckets() -> impl Iterator<Item = (&'static str, &'static [f64])> {
    METRICS.iter().filter(|metric| metric.kind == MetricKind::Histogram).map(|metric| (metric.name, metric.buckets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_names_are_unique_and_their_labels_are_named() {
        let mut names = std::collections::HashSet::new();
        for metric in METRICS {
            assert!(names.insert(metric.name), "duplicate metric {}", metric.name);
            let mut labels = std::collections::HashSet::new();
            for label in metric.labels {
                assert!(labels.insert(*label), "{} repeats label {label}", metric.name);
                assert!(
                    label.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
                    "{} has an invalid label {label}",
                    metric.name
                );
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Total,
    Catalog,
    SearchWait,
    LocatorFetch,
    Metadata,
    FirstTrial,
    FirstPiece,
    Start,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Catalog => "catalog",
            Self::SearchWait => "search_wait",
            Self::LocatorFetch => "locator_fetch",
            Self::Metadata => "metadata",
            Self::FirstTrial => "first_trial",
            Self::FirstPiece => "first_piece",
            Self::Start => "start",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayResult {
    Playing,
    Failed,
    Cancelled,
}

impl PlayResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cached {
    All,
    Some,
    None,
    Local,
}

impl Cached {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Some => "some",
            Self::None => "none",
            Self::Local => "local",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    Click,
    Replace,
    Pin,
    Prefetch,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Replace => "replace",
            Self::Pin => "pin",
            Self::Prefetch => "prefetch",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayPath {
    Held,
    Search,
    Locator,
}

impl PlayPath {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Search => "search",
            Self::Locator => "locator",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FetchKind {
    LocatorTorrent,
    FileList,
    Metadata,
}

impl FetchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocatorTorrent => "locator_torrent",
            Self::FileList => "file_list",
            Self::Metadata => "metadata",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FetchOutcome {
    Ok,
    MagnetRedirect,
    Failed,
    Timeout,
}

impl FetchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::MagnetRedirect => "magnet_redirect",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttemptResult {
    Played,
    Skipped,
}

impl AttemptResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Played => "played",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttemptReason {
    None,
    NoFileList,
    NoVideo,
    Unplayable,
    NotOnTv,
    TooLarge,
    NoData,
    Stalled,
    Failed,
}

impl AttemptReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NoFileList => "no_file_list",
            Self::NoVideo => "no_video",
            Self::Unplayable => "unplayable",
            Self::NotOnTv => "not_on_tv",
            Self::TooLarge => "too_large",
            Self::NoData => "no_data",
            Self::Stalled => "stalled",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Confidence {
    Tracker,
    TrackerZero,
    Dht,
    Indexer,
    Private,
    Lawful,
    Unknown,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tracker => "tracker",
            Self::TrackerZero => "tracker_zero",
            Self::Dht => "dht",
            Self::Indexer => "indexer",
            Self::Private => "private",
            Self::Lawful => "lawful",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchOutcome {
    Ok,
    Timeout,
    Http,
    Connect,
    BadResponse,
    Irrelevant,
}

impl SearchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Timeout => "timeout",
            Self::Http => "http",
            Self::Connect => "connect",
            Self::BadResponse => "bad_response",
            Self::Irrelevant => "irrelevant",
        }
    }

    pub fn of(outcome: &SourceOutcome) -> Self {
        match outcome {
            SourceOutcome::Ok { .. } | SourceOutcome::Cached { .. } => Self::Ok,
            SourceOutcome::Timeout => Self::Timeout,
            SourceOutcome::Http { .. } => Self::Http,
            SourceOutcome::Connect { .. } => Self::Connect,
            SourceOutcome::BadResponse { .. } => Self::BadResponse,
            SourceOutcome::Irrelevant => Self::Irrelevant,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchCached {
    Fresh,
    Cached,
}

impl SearchCached {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "false",
            Self::Cached => "true",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveKind {
    Dht,
    Combined,
}

impl LiveKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dht => "dht",
            Self::Combined => "combined",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveOutcome {
    PositiveTrackers,
    ZeroWithLeechers,
    Dht,
    Unreachable,
    Timeout,
}

impl LiveOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PositiveTrackers => "positive_trackers",
            Self::ZeroWithLeechers => "zero_with_leechers",
            Self::Dht => "dht",
            Self::Unreachable => "unreachable",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrackerProtocol {
    Udp,
    Http,
}

impl TrackerProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Udp => "udp",
            Self::Http => "http",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrackerOutcome {
    Positive,
    ZeroWithLeechers,
    Zero,
    Unreachable,
    Timeout,
}

impl TrackerOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Positive => "positive",
            Self::ZeroWithLeechers => "zero_with_leechers",
            Self::Zero => "zero",
            Self::Unreachable => "unreachable",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CacheEvent {
    Hit,
    Miss,
    StaleServe,
    RefreshStart,
    RefreshDone,
    SingleFlightJoin,
    Invalidation,
}

impl CacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::StaleServe => "stale_serve",
            Self::RefreshStart => "refresh_start",
            Self::RefreshDone => "refresh_done",
            Self::SingleFlightJoin => "single_flight_join",
            Self::Invalidation => "invalidation",
        }
    }
}

pub fn title_play_duration(phase: Phase, result: PlayResult, cached: Cached, trigger: Trigger, secs: f64) {
    metrics::histogram!(
        TITLE_PLAY_DURATION_SECONDS,
        "phase" => phase.as_str(),
        "result" => result.as_str(),
        "cached" => cached.as_str(),
        "trigger" => trigger.as_str()
    )
    .record(secs);
}

pub fn title_play_time_to_playing(trigger: Trigger, cached: Cached, result: PlayResult, path: PlayPath, secs: f64) {
    metrics::histogram!(
        TITLE_PLAY_TIME_TO_PLAYING_SECONDS,
        "trigger" => trigger.as_str(),
        "cached" => cached.as_str(),
        "result" => result.as_str(),
        "path" => path.as_str()
    )
    .record(secs);
}

pub fn title_play_time_to_first_trial(trigger: Trigger, cached: Cached, path: PlayPath, secs: f64) {
    metrics::histogram!(
        TITLE_PLAY_TIME_TO_FIRST_TRIAL_SECONDS,
        "trigger" => trigger.as_str(),
        "cached" => cached.as_str(),
        "path" => path.as_str()
    )
    .record(secs);
}

pub fn torrent_fetch(kind: FetchKind, outcome: FetchOutcome, secs: f64) {
    metrics::histogram!(
        TORRENT_FETCH_DURATION_SECONDS,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn title_play_attempt(result: AttemptResult, reason: AttemptReason) {
    metrics::counter!(
        TITLE_PLAY_ATTEMPTS_TOTAL,
        "result" => result.as_str(),
        "reason" => reason.as_str()
    )
    .increment(1);
}

pub fn title_play_chosen_seeders(confidence: Confidence, seeders: u32) {
    metrics::histogram!(TITLE_PLAY_CHOSEN_SEEDERS, "confidence" => confidence.as_str()).record(f64::from(seeders));
}

pub fn first_listed_delay(secs: f64) {
    metrics::histogram!(FIRST_LISTED_DELAY_SECONDS).record(secs);
}

pub fn search_finished(source: &str, outcome: SearchOutcome, cached: SearchCached, secs: f64) {
    let source = source.to_string();
    metrics::counter!(
        SEARCH_TOTAL,
        "source" => source.clone(),
        "outcome" => outcome.as_str(),
        "cached" => cached.as_str()
    )
    .increment(1);
    if cached == SearchCached::Fresh {
        metrics::histogram!(
            SEARCH_DURATION_SECONDS,
            "source" => source,
            "outcome" => outcome.as_str(),
            "cached" => cached.as_str()
        )
        .record(secs);
    }
}

pub fn live_check(kind: LiveKind, outcome: LiveOutcome, secs: f64) {
    metrics::histogram!(
        LIVE_CHECK_DURATION_SECONDS,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
    metrics::counter!(LIVE_CHECKS_TOTAL, "kind" => kind.as_str(), "outcome" => outcome.as_str()).increment(1);
}

pub fn tracker_scrape(protocol: TrackerProtocol, outcome: TrackerOutcome) {
    metrics::counter!(
        TRACKER_SCRAPES_TOTAL,
        "protocol" => protocol.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn tracker_zero_suppressed() {
    metrics::counter!(TRACKER_ZERO_SUPPRESSION_TOTAL).increment(1);
}

pub fn dht_peers(peers: u32) {
    metrics::histogram!(DHT_PEERS).record(f64::from(peers));
}

pub fn title_cache_event(event: CacheEvent) {
    metrics::counter!(TITLE_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn title_cache_refresh_duration(secs: f64) {
    metrics::histogram!(TITLE_CACHE_REFRESH_DURATION_SECONDS).record(secs);
}
