//! The full list of the engine's Prometheus metrics: names, kinds, help text, labels, fixed label
//! values, histogram buckets, and the typed helpers that record them.

use crate::error::SourceOutcome;

pub const TITLE_PLAY_DURATION_SECONDS: &str = "torrential_title_play_duration_seconds";
pub const TITLE_PLAY_TIME_TO_PLAYING_SECONDS: &str = "torrential_title_play_time_to_playing_seconds";
pub const TITLE_PLAY_TIME_TO_FIRST_TRIAL_SECONDS: &str = "torrential_title_play_time_to_first_trial_seconds";
pub const TORRENT_FETCH_DURATION_SECONDS: &str = "torrential_torrent_fetch_duration_seconds";
pub const FFMPEG_FETCH_DURATION_SECONDS: &str = "torrential_ffmpeg_fetch_duration_seconds";
pub const TITLE_PLAY_ATTEMPTS_TOTAL: &str = "torrential_title_play_attempts_total";
pub const TITLE_PLAY_CHOSEN_SEEDERS: &str = "torrential_title_play_chosen_seeders";
pub const FIRST_LISTED_DELAY_SECONDS: &str = "torrential_first_listed_delay_seconds";
pub const SEARCH_DURATION_SECONDS: &str = "torrential_search_duration_seconds";
pub const SEARCH_TOTAL: &str = "torrential_search_total";
pub const LIVE_CHECK_DURATION_SECONDS: &str = "torrential_live_check_duration_seconds";
pub const LIVE_CHECKS_TOTAL: &str = "torrential_live_checks_total";
pub const LIVE_CHECK_QUEUE_TOTAL: &str = "torrential_live_check_queue_total";
pub const TRACKER_SCRAPES_TOTAL: &str = "torrential_tracker_scrapes_total";
pub const TRACKER_ZERO_SUPPRESSION_TOTAL: &str = "torrential_tracker_zero_suppression_total";
pub const DHT_PEERS: &str = "torrential_dht_peers";
pub const TITLE_CACHE_TOTAL: &str = "torrential_title_cache_total";
pub const TITLE_CACHE_REFRESH_DURATION_SECONDS: &str = "torrential_title_cache_refresh_duration_seconds";
pub const CINEMETA_REQUEST_DURATION_SECONDS: &str = "torrential_cinemeta_request_duration_seconds";
pub const CINEMETA_REQUESTS_TOTAL: &str = "torrential_cinemeta_requests_total";
pub const CINEMETA_RESPONSE_BYTES: &str = "torrential_cinemeta_response_bytes";
pub const CATALOG_CACHE_TOTAL: &str = "torrential_catalog_cache_total";
pub const CATALOG_PERMIT_WAIT_SECONDS: &str = "torrential_catalog_permit_wait_seconds";
pub const CATALOG_CACHE_BYTES: &str = "torrential_catalog_cache_bytes";
pub const CATALOG_LISTING_ROWS_TOTAL: &str = "torrential_catalog_listing_rows_total";
pub const CATALOG_LISTING_ANOMALIES_TOTAL: &str = "torrential_catalog_listing_anomalies_total";
pub const CATALOG_FILTER_ROWS_TOTAL: &str = "torrential_catalog_filter_rows_total";
pub const CATALOG_BROWSE_EMPTY_TOTAL: &str = "torrential_catalog_browse_empty_total";
pub const CATALOG_STREAM_ENDS_TOTAL: &str = "torrential_catalog_stream_ends_total";
pub const CATALOG_YEAR_ROLLOVERS_TOTAL: &str = "torrential_catalog_year_rollovers_total";
pub const CATALOG_LISTING_ASSETS_TOTAL: &str = "torrential_catalog_listing_assets_total";
pub const CATALOG_BROWSE_DURATION_SECONDS: &str = "torrential_catalog_browse_duration_seconds";
pub const CATALOG_BROWSE_PAGES_SCANNED: &str = "torrential_catalog_browse_pages_scanned";
pub const CATALOG_BROWSE_ITEMS_RETURNED: &str = "torrential_catalog_browse_items_returned";
pub const CATALOG_VALIDATION_ERRORS_TOTAL: &str = "torrential_catalog_validation_errors_total";
pub const HOME_TRENDING_TOTAL: &str = "torrential_home_trending_total";
pub const TITLE_ART_REQUESTS_TOTAL: &str = "torrential_title_art_requests_total";
pub const TITLE_DETAILS_PARSE_TOTAL: &str = "torrential_title_details_parse_total";
pub const TITLE_DETAILS_FIELDS_TOTAL: &str = "torrential_title_details_fields_total";
pub const TITLE_DETAILS_CACHE_TOTAL: &str = "torrential_title_details_cache_total";
pub const CACHE_IO_FAILURES_TOTAL: &str = "torrential_cache_io_failures_total";
pub const DOWNLOAD_RATE_BYTES_PER_SECOND: &str = "torrential_download_rate_bytes_per_second";
pub const UPLOAD_RATE_BYTES_PER_SECOND: &str = "torrential_upload_rate_bytes_per_second";
pub const PEERS: &str = "torrential_peers";
pub const SEEDS: &str = "torrential_seeds";
pub const ACTIVE_DOWNLOADS: &str = "torrential_active_downloads";
pub const VERIFIED_BYTES: &str = "torrential_verified_bytes";
pub const STREAM_LEAD_SECONDS: &str = "torrential_stream_lead_seconds";
pub const STREAM_HOLDS_TOTAL: &str = "torrential_stream_holds_total";
pub const STREAM_BYTES_SERVED_TOTAL: &str = "torrential_stream_bytes_served_total";
pub const STREAM_WAIT_SECONDS: &str = "torrential_stream_wait_seconds";
pub const HLS_FFMPEG_RUN_DURATION_SECONDS: &str = "torrential_hls_ffmpeg_run_duration_seconds";
pub const HLS_SEGMENTS_TOTAL: &str = "torrential_hls_segments_total";
pub const HLS_STARTUP_DURATION_SECONDS: &str = "torrential_hls_startup_duration_seconds";
pub const HLS_SEEK_DURATION_SECONDS: &str = "torrential_hls_seek_duration_seconds";
pub const FFMPEG_RESTARTS_TOTAL: &str = "torrential_ffmpeg_restarts_total";
pub const HTTP_REQUEST_DURATION_SECONDS: &str = "torrential_http_request_duration_seconds";
pub const HTTP_REQUESTS_TOTAL: &str = "torrential_http_requests_total";
pub const HTTP_RESPONSE_BYTES_TOTAL: &str = "torrential_http_response_bytes_total";
pub const PLAYER_REPORTS_TOTAL: &str = "torrential_player_reports_total";
pub const PROCESS_CPU_SECONDS_TOTAL: &str = "process_cpu_seconds_total";
pub const PROCESS_RESIDENT_MEMORY_BYTES: &str = "process_resident_memory_bytes";
pub const PROCESS_VIRTUAL_MEMORY_BYTES: &str = "process_virtual_memory_bytes";
pub const PROCESS_THREADS: &str = "process_threads";
pub const FFMPEG_CPU_SECONDS_TOTAL: &str = "torrential_ffmpeg_cpu_seconds_total";
pub const FFMPEG_RESIDENT_MEMORY_BYTES: &str = "torrential_ffmpeg_resident_memory_bytes";
pub const HOST_CPU_SECONDS_TOTAL: &str = "torrential_host_cpu_seconds_total";
pub const HOST_MEMORY_TOTAL_BYTES: &str = "torrential_host_memory_total_bytes";
pub const HOST_MEMORY_AVAILABLE_BYTES: &str = "torrential_host_memory_available_bytes";
pub const HOST_CPU_CORES: &str = "torrential_host_cpu_cores";
pub const CGROUP_MEMORY_WORKING_SET_BYTES: &str = "torrential_cgroup_memory_working_set_bytes";
pub const CGROUP_MEMORY_LIMIT_BYTES: &str = "torrential_cgroup_memory_limit_bytes";
pub const CGROUP_CPU_SECONDS_TOTAL: &str = "torrential_cgroup_cpu_seconds_total";
pub const CGROUP_CPU_CORES: &str = "torrential_cgroup_cpu_cores";
pub const RESOURCE_SAMPLER_UP: &str = "torrential_resource_sampler_up";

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
const STREAM_LEAD_BUCKETS: &[f64] =
    &[0.0, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 45.0, 60.0, 90.0, 120.0, 180.0, 300.0, 600.0];
const STREAM_WAIT_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
const HLS_RUN_BUCKETS: &[f64] = &[0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0];
const HLS_START_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 15.0, 20.0, 30.0, 60.0];
const HTTP_BUCKETS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
const BYTES_BUCKETS: &[f64] = &[1024.0, 4096.0, 16384.0, 65536.0, 262144.0, 524288.0, 1048576.0, 4194304.0, 8388608.0];
const PERMIT_WAIT_BUCKETS: &[f64] = &[0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0];
const PAGES_BUCKETS: &[f64] = &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 12.0, 20.0, 40.0, 60.0];
const ITEMS_BUCKETS: &[f64] = &[0.0, 1.0, 4.0, 8.0, 12.0, 16.0, 20.0, 24.0];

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
        name: FFMPEG_FETCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time fetching the ffmpeg build, in seconds.",
        labels: &["outcome"],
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
        name: LIVE_CHECK_QUEUE_TOTAL,
        kind: MetricKind::Counter,
        help: "Live swarm checks queued and dropped by priority.",
        labels: &["event", "priority"],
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
    Metric {
        name: CINEMETA_REQUEST_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Cinemeta upstream request durations in seconds.",
        labels: &["endpoint", "catalog", "outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: CINEMETA_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Cinemeta upstream requests by endpoint and outcome.",
        labels: &["endpoint", "catalog", "outcome"],
        buckets: &[],
    },
    Metric {
        name: CINEMETA_RESPONSE_BYTES,
        kind: MetricKind::Histogram,
        help: "Cinemeta upstream response body sizes in bytes.",
        labels: &["endpoint", "catalog"],
        buckets: BYTES_BUCKETS,
    },
    Metric {
        name: CATALOG_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Catalog source page cache events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_PERMIT_WAIT_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time waiting for an outbound catalog permit, in seconds.",
        labels: &[],
        buckets: PERMIT_WAIT_BUCKETS,
    },
    Metric {
        name: CATALOG_CACHE_BYTES,
        kind: MetricKind::Gauge,
        help: "Bytes of Cinemeta catalog source pages kept on disk after trimming.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: CATALOG_LISTING_ROWS_TOTAL,
        kind: MetricKind::Counter,
        help: "Cinemeta catalog listing rows kept or dropped while parsing.",
        labels: &["kind", "outcome"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_LISTING_ANOMALIES_TOTAL,
        kind: MetricKind::Counter,
        help: "Cinemeta catalog listing page-shape anomalies.",
        labels: &["kind", "anomaly"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_FILTER_ROWS_TOTAL,
        kind: MetricKind::Counter,
        help: "Catalog listing rows dropped by local filters or deduplication.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_BROWSE_EMPTY_TOTAL,
        kind: MetricKind::Counter,
        help: "Empty or truncated catalog browse terminal states.",
        labels: &["sort", "state"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_STREAM_ENDS_TOTAL,
        kind: MetricKind::Counter,
        help: "Catalog browse streams ended by reason.",
        labels: &["kind", "reason"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_YEAR_ROLLOVERS_TOTAL,
        kind: MetricKind::Counter,
        help: "Multi-year new catalog stream year rollovers.",
        labels: &["kind"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_LISTING_ASSETS_TOTAL,
        kind: MetricKind::Counter,
        help: "Poster and background coverage on remembered catalog listing rows.",
        labels: &["asset", "outcome"],
        buckets: &[],
    },
    Metric {
        name: CATALOG_BROWSE_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Explore catalog browse durations in seconds.",
        labels: &["sort", "outcome"],
        buckets: SEARCH_BUCKETS,
    },
    Metric {
        name: CATALOG_BROWSE_PAGES_SCANNED,
        kind: MetricKind::Histogram,
        help: "Cinemeta source pages scanned per browse response.",
        labels: &["sort"],
        buckets: PAGES_BUCKETS,
    },
    Metric {
        name: CATALOG_BROWSE_ITEMS_RETURNED,
        kind: MetricKind::Histogram,
        help: "Catalog items returned per browse response.",
        labels: &["sort"],
        buckets: ITEMS_BUCKETS,
    },
    Metric {
        name: CATALOG_VALIDATION_ERRORS_TOTAL,
        kind: MetricKind::Counter,
        help: "Explore catalog requests and cursors rejected by validation, by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: HOME_TRENDING_TOTAL,
        kind: MetricKind::Counter,
        help: "Home trending responses by outcome.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: TITLE_ART_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Title art requests by kind and outcome.",
        labels: &["kind", "outcome"],
        buckets: &[],
    },
    Metric {
        name: TITLE_DETAILS_PARSE_TOTAL,
        kind: MetricKind::Counter,
        help: "Title details meta parse outcomes.",
        labels: &["kind", "outcome"],
        buckets: &[],
    },
    Metric {
        name: TITLE_DETAILS_FIELDS_TOTAL,
        kind: MetricKind::Counter,
        help: "Title details field coverage by kind and field.",
        labels: &["kind", "field", "state"],
        buckets: &[],
    },
    Metric {
        name: TITLE_DETAILS_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Title details disk cache events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: CACHE_IO_FAILURES_TOTAL,
        kind: MetricKind::Counter,
        help: "Cache storage and corrupt-cache failures by cache and operation.",
        labels: &["cache", "operation"],
        buckets: &[],
    },
    Metric {
        name: DOWNLOAD_RATE_BYTES_PER_SECOND,
        kind: MetricKind::Gauge,
        help: "Total download rate across torrents, in bytes per second.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: UPLOAD_RATE_BYTES_PER_SECOND,
        kind: MetricKind::Gauge,
        help: "Total upload rate across torrents, in bytes per second.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PEERS,
        kind: MetricKind::Gauge,
        help: "Connected peers across torrents.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: SEEDS,
        kind: MetricKind::Gauge,
        help: "Connected seeds across torrents.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: ACTIVE_DOWNLOADS,
        kind: MetricKind::Gauge,
        help: "Unpaused torrents in the engine.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: VERIFIED_BYTES,
        kind: MetricKind::Gauge,
        help: "Verified bytes across torrents.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: STREAM_LEAD_SECONDS,
        kind: MetricKind::Histogram,
        help: "Stream lead ahead of the player, in seconds.",
        labels: &[],
        buckets: STREAM_LEAD_BUCKETS,
    },
    Metric {
        name: STREAM_HOLDS_TOTAL,
        kind: MetricKind::Counter,
        help: "Times streaming downloads held or freed the other downloads.",
        labels: &["direction"],
        buckets: &[],
    },
    Metric {
        name: STREAM_BYTES_SERVED_TOTAL,
        kind: MetricKind::Counter,
        help: "Bytes streamed to players.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: STREAM_WAIT_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time a player waited for stream bytes, in seconds.",
        labels: &[],
        buckets: STREAM_WAIT_BUCKETS,
    },
    Metric {
        name: HLS_FFMPEG_RUN_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "HLS ffmpeg run durations in seconds.",
        labels: &["outcome"],
        buckets: HLS_RUN_BUCKETS,
    },
    Metric {
        name: HLS_SEGMENTS_TOTAL,
        kind: MetricKind::Counter,
        help: "HLS segments produced, refused, or skipped.",
        labels: &["kind", "outcome"],
        buckets: &[],
    },
    Metric {
        name: HLS_STARTUP_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time from a play's first request to its first media, in seconds.",
        labels: &[],
        buckets: HLS_START_BUCKETS,
    },
    Metric {
        name: HLS_SEEK_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time from a seek request to its requested media, in seconds.",
        labels: &[],
        buckets: HLS_START_BUCKETS,
    },
    Metric {
        name: FFMPEG_RESTARTS_TOTAL,
        kind: MetricKind::Counter,
        help: "HLS ffmpeg runs restarted after a first start.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: HTTP_REQUEST_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "HTTP request durations in seconds.",
        labels: &["method", "route_class", "status"],
        buckets: HTTP_BUCKETS,
    },
    Metric {
        name: HTTP_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "HTTP requests by method, route class, and status.",
        labels: &["method", "route_class", "status"],
        buckets: &[],
    },
    Metric {
        name: HTTP_RESPONSE_BYTES_TOTAL,
        kind: MetricKind::Counter,
        help: "HTTP response body bytes sent.",
        labels: &["method", "route_class", "status"],
        buckets: &[],
    },
    Metric {
        name: PLAYER_REPORTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Player reports by result.",
        labels: &["result"],
        buckets: &[],
    },
    Metric {
        name: PROCESS_CPU_SECONDS_TOTAL,
        kind: MetricKind::Gauge,
        help: "Total user and system CPU time spent in seconds.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PROCESS_RESIDENT_MEMORY_BYTES,
        kind: MetricKind::Gauge,
        help: "Resident memory size in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PROCESS_VIRTUAL_MEMORY_BYTES,
        kind: MetricKind::Gauge,
        help: "Virtual memory size in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PROCESS_THREADS,
        kind: MetricKind::Gauge,
        help: "Number of OS threads in the process.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: FFMPEG_CPU_SECONDS_TOTAL,
        kind: MetricKind::Gauge,
        help: "Total CPU time of ffmpeg and ffprobe children, in seconds.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: FFMPEG_RESIDENT_MEMORY_BYTES,
        kind: MetricKind::Gauge,
        help: "Resident memory of live ffmpeg and ffprobe children, in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: HOST_CPU_SECONDS_TOTAL,
        kind: MetricKind::Gauge,
        help: "Host CPU time not idle, in seconds.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: HOST_MEMORY_TOTAL_BYTES,
        kind: MetricKind::Gauge,
        help: "Host memory total, in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: HOST_MEMORY_AVAILABLE_BYTES,
        kind: MetricKind::Gauge,
        help: "Host memory available, in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric { name: HOST_CPU_CORES, kind: MetricKind::Gauge, help: "Host CPU cores.", labels: &[], buckets: &[] },
    Metric {
        name: CGROUP_MEMORY_WORKING_SET_BYTES,
        kind: MetricKind::Gauge,
        help: "Cgroup memory working set in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: CGROUP_MEMORY_LIMIT_BYTES,
        kind: MetricKind::Gauge,
        help: "Cgroup memory limit in bytes.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: CGROUP_CPU_SECONDS_TOTAL,
        kind: MetricKind::Gauge,
        help: "Cgroup CPU time in seconds.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: CGROUP_CPU_CORES,
        kind: MetricKind::Gauge,
        help: "Cgroup CPU quota in cores.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: RESOURCE_SAMPLER_UP,
        kind: MetricKind::Gauge,
        help: "Whether a resource sampler scope read data, 1 or 0.",
        labels: &["scope"],
        buckets: &[],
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
pub enum LiveQueueEvent {
    Queued,
    Dropped,
}

impl LiveQueueEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Dropped => "dropped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LivePriority {
    Play,
    Prefetch,
    Background,
}

impl LivePriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Play => "play",
            Self::Prefetch => "prefetch",
            Self::Background => "background",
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
    FailureHit,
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
            Self::FailureHit => "failure_hit",
            Self::Miss => "miss",
            Self::StaleServe => "stale_serve",
            Self::RefreshStart => "refresh_start",
            Self::RefreshDone => "refresh_done",
            Self::SingleFlightJoin => "single_flight_join",
            Self::Invalidation => "invalidation",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamHoldDirection {
    Hold,
    Free,
}

impl StreamHoldDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Free => "free",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsRunOutcome {
    Clean,
    Failed,
    Broken,
    Stopped,
}

impl HlsRunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Failed => "failed",
            Self::Broken => "broken",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsSegmentKind {
    Video,
    Audio,
}

impl HlsSegmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsSegmentOutcome {
    Ok,
    Unfit,
    Skipped,
}

impl HlsSegmentOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unfit => "unfit",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsRestartReason {
    Seek,
    Retry,
}

impl HlsRestartReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Seek => "seek",
            Self::Retry => "retry",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CinemetaEndpoint {
    Catalog,
    Meta,
    Search,
}

impl CinemetaEndpoint {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::Meta => "meta",
            Self::Search => "search",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CinemetaCatalog {
    Top,
    ImdbRating,
    Year,
    None,
}

impl CinemetaCatalog {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::ImdbRating => "imdb_rating",
            Self::Year => "year",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CinemetaOutcome {
    Ok,
    HttpError,
    Timeout,
    TooLarge,
    RedirectRefused,
    ParseError,
    Network,
}

impl CinemetaOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::HttpError => "http_error",
            Self::Timeout => "timeout",
            Self::TooLarge => "too_large",
            Self::RedirectRefused => "redirect_refused",
            Self::ParseError => "parse_error",
            Self::Network => "network",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogCacheEvent {
    MemoryHit,
    DiskHit,
    Miss,
    StaleServed,
    SingleFlightJoined,
    OfflineMiss,
}

impl CatalogCacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MemoryHit => "memory_hit",
            Self::DiskHit => "disk_hit",
            Self::Miss => "miss",
            Self::StaleServed => "stale_served",
            Self::SingleFlightJoined => "single_flight_joined",
            Self::OfflineMiss => "offline_miss",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CinemetaKind {
    Movie,
    Series,
}

impl CinemetaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListingRowOutcome {
    Kept,
    DroppedDeserialize,
    DroppedNoCard,
}

impl ListingRowOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::DroppedDeserialize => "dropped_deserialize",
            Self::DroppedNoCard => "dropped_no_card",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListingAnomaly {
    HasMoreAbsent,
    HasMoreInferred,
    EmptyWithHasMore,
    ShortHasMore,
    Over50Rows,
    DuplicateId,
}

impl ListingAnomaly {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HasMoreAbsent => "has_more_absent",
            Self::HasMoreInferred => "has_more_inferred",
            Self::EmptyWithHasMore => "empty_with_has_more",
            Self::ShortHasMore => "short_has_more",
            Self::Over50Rows => "over_50_rows",
            Self::DuplicateId => "duplicate_id",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogFilterReason {
    KindMismatch,
    Genre,
    Year,
    Rating,
    DuplicateId,
}

impl CatalogFilterReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KindMismatch => "kind_mismatch",
            Self::Genre => "genre",
            Self::Year => "year",
            Self::Rating => "rating",
            Self::DuplicateId => "duplicate_id",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogBrowseEmptyState {
    EmptyWithCursor,
    EmptyEnd,
    TruncatedNonempty,
    TruncatedEmpty,
}

impl CatalogBrowseEmptyState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmptyWithCursor => "empty_with_cursor",
            Self::EmptyEnd => "empty_end",
            Self::TruncatedNonempty => "truncated_nonempty",
            Self::TruncatedEmpty => "truncated_empty",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogStreamEnd {
    NoHasMore,
    ManifestMin,
    PageCap,
    OfflineMiss,
    CacheOnly,
}

impl CatalogStreamEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoHasMore => "no_has_more",
            Self::ManifestMin => "manifest_min",
            Self::PageCap => "page_cap",
            Self::OfflineMiss => "offline_miss",
            Self::CacheOnly => "cache_only",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogAsset {
    Poster,
    Background,
}

impl CatalogAsset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Background => "background",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogAssetOutcome {
    Present,
    Missing,
    Unparseable,
}

impl CatalogAssetOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
            Self::Unparseable => "unparseable",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleArtKind {
    Poster,
    Background,
    Logo,
    Thumbnail,
}

impl TitleArtKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Background => "background",
            Self::Logo => "logo",
            Self::Thumbnail => "thumbnail",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleArtOutcome {
    CacheHit,
    Remembered,
    Fetched,
    MissCached,
    MissNoAddress,
    MissBadHost,
    MissNotImage,
    MissTooLarge,
    MissUpstreamStatus,
    MissOffline,
    MissNotConfigured,
    FetchFailed,
}

impl TitleArtOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CacheHit => "cache_hit",
            Self::Remembered => "remembered",
            Self::Fetched => "fetched",
            Self::MissCached => "miss_cached",
            Self::MissNoAddress => "miss_no_address",
            Self::MissBadHost => "miss_bad_host",
            Self::MissNotImage => "miss_not_image",
            Self::MissTooLarge => "miss_too_large",
            Self::MissUpstreamStatus => "miss_upstream_status",
            Self::MissOffline => "miss_offline",
            Self::MissNotConfigured => "miss_not_configured",
            Self::FetchFailed => "fetch_failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsKind {
    Movie,
    Series,
    Unknown,
}

impl TitleDetailsKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsParseOutcome {
    Ok,
    EmptyAnswer,
    MissingKind,
    MissingCard,
    IdMismatch,
    DeserializeDrop,
    VideoDrop,
}

impl TitleDetailsParseOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::EmptyAnswer => "empty_answer",
            Self::MissingKind => "missing_kind",
            Self::MissingCard => "missing_card",
            Self::IdMismatch => "id_mismatch",
            Self::DeserializeDrop => "deserialize_drop",
            Self::VideoDrop => "video_drop",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsField {
    Released,
    Languages,
    CountryNames,
    Status,
    Directors,
    Writers,
    Creators,
    Awards,
    RuntimeMin,
    Genres,
    Cast,
    Countries,
    Synopsis,
    Rating,
    Poster,
    Background,
    Logo,
    Seasons,
}

impl TitleDetailsField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::Languages => "languages",
            Self::CountryNames => "country_names",
            Self::Status => "status",
            Self::Directors => "directors",
            Self::Writers => "writers",
            Self::Creators => "creators",
            Self::Awards => "awards",
            Self::RuntimeMin => "runtime_min",
            Self::Genres => "genres",
            Self::Cast => "cast",
            Self::Countries => "countries",
            Self::Synopsis => "synopsis",
            Self::Rating => "rating",
            Self::Poster => "poster",
            Self::Background => "background",
            Self::Logo => "logo",
            Self::Seasons => "seasons",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsFieldState {
    Present,
    Missing,
}

impl TitleDetailsFieldState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsCacheEvent {
    FreshHit,
    StaleHit,
    Miss,
    OfflineHit,
    OfflineMiss,
    Corrupt,
}

impl TitleDetailsCacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FreshHit => "fresh_hit",
            Self::StaleHit => "stale_hit",
            Self::Miss => "miss",
            Self::OfflineHit => "offline_hit",
            Self::OfflineMiss => "offline_miss",
            Self::Corrupt => "corrupt",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CacheKind {
    CatalogPages,
    Titles,
    Pictures,
    ArchiveFiles,
}

impl CacheKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CatalogPages => "catalog_pages",
            Self::Titles => "titles",
            Self::Pictures => "pictures",
            Self::ArchiveFiles => "archive_files",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CacheOperation {
    Read,
    Write,
    Trim,
    Touch,
    DecodeCorrupt,
}

impl CacheOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Trim => "trim",
            Self::Touch => "touch",
            Self::DecodeCorrupt => "decode_corrupt",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogBrowseSort {
    Popular,
    Featured,
    New,
}

impl CatalogBrowseSort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Popular => "popular",
            Self::Featured => "featured",
            Self::New => "new",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogBrowseOutcome {
    Ok,
    Truncated,
    FetchFailed,
    Offline,
    Stale,
}

impl CatalogBrowseOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Truncated => "truncated",
            Self::FetchFailed => "fetch_failed",
            Self::Offline => "offline",
            Self::Stale => "stale",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CatalogValidation {
    Filter,
    CursorSize,
    CursorFormat,
    CursorQuery,
    CursorBounds,
    CursorYear,
    CursorOffset,
}

impl CatalogValidation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::CursorSize => "cursor_size",
            Self::CursorFormat => "cursor_format",
            Self::CursorQuery => "cursor_query",
            Self::CursorBounds => "cursor_bounds",
            Self::CursorYear => "cursor_year",
            Self::CursorOffset => "cursor_offset",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HomeTrendingOutcome {
    Ok,
    Stale,
    Offline,
    Failed,
}

impl HomeTrendingOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Stale => "stale",
            Self::Offline => "offline",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Other,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Other => "OTHER",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpRouteClass {
    Stream,
    Hls,
    Events,
    PlayerReport,
    TitlePlay,
    Title,
    Search,
    Play,
    Subtitles,
    Ffmpeg,
    Explore,
    ExploreOptions,
    HomeTrending,
    Api,
    CastHello,
    Cast,
    Prowlarr,
    Web,
    Other,
}

impl HttpRouteClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Hls => "hls",
            Self::Events => "events",
            Self::PlayerReport => "player_report",
            Self::TitlePlay => "title_play",
            Self::Title => "title",
            Self::Search => "search",
            Self::Play => "play",
            Self::Subtitles => "subtitles",
            Self::Ffmpeg => "ffmpeg",
            Self::Explore => "explore",
            Self::ExploreOptions => "explore_options",
            Self::HomeTrending => "home_trending",
            Self::Api => "api",
            Self::CastHello => "cast_hello",
            Self::Cast => "cast",
            Self::Prowlarr => "prowlarr",
            Self::Web => "web",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpStatusClass {
    Success,
    Redirect,
    ClientError,
    ServerError,
    Other,
}

impl HttpStatusClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "2xx",
            Self::Redirect => "3xx",
            Self::ClientError => "4xx",
            Self::ServerError => "5xx",
            Self::Other => "other",
        }
    }

    pub fn of_code(code: u16) -> Self {
        match code {
            200..=299 => Self::Success,
            300..=399 => Self::Redirect,
            400..=499 => Self::ClientError,
            500..=599 => Self::ServerError,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerReportResult {
    Logged,
    Muted,
    Dropped,
    Invalid,
}

impl PlayerReportResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Logged => "logged",
            Self::Muted => "muted",
            Self::Dropped => "dropped",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResourceScope {
    Process,
    Children,
    Host,
    Cgroup,
}

impl ResourceScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Process => "process",
            Self::Children => "children",
            Self::Host => "host",
            Self::Cgroup => "cgroup",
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

pub fn ffmpeg_fetch(outcome: FetchOutcome, secs: f64) {
    metrics::histogram!(FFMPEG_FETCH_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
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

pub fn live_check_queue(event: LiveQueueEvent, priority: LivePriority) {
    metrics::counter!(LIVE_CHECK_QUEUE_TOTAL, "event" => event.as_str(), "priority" => priority.as_str()).increment(1);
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

pub fn cinemeta_request(endpoint: CinemetaEndpoint, catalog: CinemetaCatalog, outcome: CinemetaOutcome, secs: f64) {
    metrics::counter!(
        CINEMETA_REQUESTS_TOTAL,
        "endpoint" => endpoint.as_str(),
        "catalog" => catalog.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
    metrics::histogram!(
        CINEMETA_REQUEST_DURATION_SECONDS,
        "endpoint" => endpoint.as_str(),
        "catalog" => catalog.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn cinemeta_response_bytes(endpoint: CinemetaEndpoint, catalog: CinemetaCatalog, bytes: usize) {
    metrics::histogram!(
        CINEMETA_RESPONSE_BYTES,
        "endpoint" => endpoint.as_str(),
        "catalog" => catalog.as_str()
    )
    .record(bytes as f64);
}

pub fn catalog_cache(event: CatalogCacheEvent) {
    metrics::counter!(CATALOG_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn catalog_permit_wait(secs: f64) {
    metrics::histogram!(CATALOG_PERMIT_WAIT_SECONDS).record(secs);
}

pub fn catalog_cache_bytes(bytes: u64) {
    metrics::gauge!(CATALOG_CACHE_BYTES).set(bytes as f64);
}

pub fn catalog_listing_row(kind: CinemetaKind, outcome: ListingRowOutcome) {
    metrics::counter!(
        CATALOG_LISTING_ROWS_TOTAL,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn catalog_listing_anomaly(kind: CinemetaKind, anomaly: ListingAnomaly) {
    metrics::counter!(
        CATALOG_LISTING_ANOMALIES_TOTAL,
        "kind" => kind.as_str(),
        "anomaly" => anomaly.as_str()
    )
    .increment(1);
}

pub fn catalog_filter_row(reason: CatalogFilterReason) {
    metrics::counter!(CATALOG_FILTER_ROWS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn catalog_browse_empty_state(sort: CatalogBrowseSort, state: CatalogBrowseEmptyState) {
    metrics::counter!(
        CATALOG_BROWSE_EMPTY_TOTAL,
        "sort" => sort.as_str(),
        "state" => state.as_str()
    )
    .increment(1);
}

pub fn catalog_stream_end(kind: CinemetaKind, reason: CatalogStreamEnd) {
    metrics::counter!(
        CATALOG_STREAM_ENDS_TOTAL,
        "kind" => kind.as_str(),
        "reason" => reason.as_str()
    )
    .increment(1);
}

pub fn catalog_year_rollover(kind: CinemetaKind) {
    metrics::counter!(CATALOG_YEAR_ROLLOVERS_TOTAL, "kind" => kind.as_str()).increment(1);
}

pub fn catalog_listing_asset(asset: CatalogAsset, outcome: CatalogAssetOutcome) {
    metrics::counter!(
        CATALOG_LISTING_ASSETS_TOTAL,
        "asset" => asset.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn title_art_request(kind: TitleArtKind, outcome: TitleArtOutcome) {
    metrics::counter!(
        TITLE_ART_REQUESTS_TOTAL,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn title_details_parse(kind: TitleDetailsKind, outcome: TitleDetailsParseOutcome) {
    metrics::counter!(
        TITLE_DETAILS_PARSE_TOTAL,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn title_details_field(kind: TitleDetailsKind, field: TitleDetailsField, state: TitleDetailsFieldState) {
    metrics::counter!(
        TITLE_DETAILS_FIELDS_TOTAL,
        "kind" => kind.as_str(),
        "field" => field.as_str(),
        "state" => state.as_str()
    )
    .increment(1);
}

pub fn title_details_cache(event: TitleDetailsCacheEvent) {
    metrics::counter!(TITLE_DETAILS_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn cache_io_failure(cache: CacheKind, operation: CacheOperation) {
    metrics::counter!(
        CACHE_IO_FAILURES_TOTAL,
        "cache" => cache.as_str(),
        "operation" => operation.as_str()
    )
    .increment(1);
}

pub fn catalog_browse(sort: CatalogBrowseSort, outcome: CatalogBrowseOutcome, secs: f64) {
    metrics::histogram!(
        CATALOG_BROWSE_DURATION_SECONDS,
        "sort" => sort.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn catalog_browse_stats(sort: CatalogBrowseSort, pages_scanned: u32, items_returned: usize) {
    metrics::histogram!(CATALOG_BROWSE_PAGES_SCANNED, "sort" => sort.as_str()).record(f64::from(pages_scanned));
    metrics::histogram!(CATALOG_BROWSE_ITEMS_RETURNED, "sort" => sort.as_str()).record(items_returned as f64);
}

pub fn catalog_validation_error(reason: CatalogValidation) {
    metrics::counter!(CATALOG_VALIDATION_ERRORS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn home_trending(outcome: HomeTrendingOutcome) {
    metrics::counter!(HOME_TRENDING_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn title_cache_event(event: CacheEvent) {
    metrics::counter!(TITLE_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn title_cache_refresh_duration(secs: f64) {
    metrics::histogram!(TITLE_CACHE_REFRESH_DURATION_SECONDS).record(secs);
}

#[derive(Clone, Copy, Default, Debug)]
pub struct EngineStats {
    pub down_rate: u64,
    pub up_rate: u64,
    pub peers: u32,
    pub seeds: u32,
    pub active_downloads: u64,
    pub verified_bytes: u64,
}

pub fn engine_stats(stats: EngineStats) {
    metrics::gauge!(DOWNLOAD_RATE_BYTES_PER_SECOND).set(stats.down_rate as f64);
    metrics::gauge!(UPLOAD_RATE_BYTES_PER_SECOND).set(stats.up_rate as f64);
    metrics::gauge!(PEERS).set(f64::from(stats.peers));
    metrics::gauge!(SEEDS).set(f64::from(stats.seeds));
    metrics::gauge!(ACTIVE_DOWNLOADS).set(stats.active_downloads as f64);
    metrics::gauge!(VERIFIED_BYTES).set(stats.verified_bytes as f64);
}

pub fn stream_lead(secs: f64) {
    metrics::histogram!(STREAM_LEAD_SECONDS).record(secs);
}

pub fn stream_hold(direction: StreamHoldDirection) {
    metrics::counter!(STREAM_HOLDS_TOTAL, "direction" => direction.as_str()).increment(1);
}

pub fn stream_bytes_served(bytes: u64) {
    metrics::counter!(STREAM_BYTES_SERVED_TOTAL).increment(bytes);
}

pub fn stream_wait(secs: f64) {
    metrics::histogram!(STREAM_WAIT_SECONDS).record(secs);
}

pub fn hls_ffmpeg_run_duration(outcome: HlsRunOutcome, secs: f64) {
    metrics::histogram!(HLS_FFMPEG_RUN_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn hls_segment(kind: HlsSegmentKind, outcome: HlsSegmentOutcome) {
    metrics::counter!(
        HLS_SEGMENTS_TOTAL,
        "kind" => kind.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn hls_startup_duration(secs: f64) {
    metrics::histogram!(HLS_STARTUP_DURATION_SECONDS).record(secs);
}

pub fn hls_seek_duration(secs: f64) {
    metrics::histogram!(HLS_SEEK_DURATION_SECONDS).record(secs);
}

pub fn ffmpeg_restart(reason: HlsRestartReason) {
    metrics::counter!(FFMPEG_RESTARTS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn http_request(method: HttpMethod, route: HttpRouteClass, status: HttpStatusClass, secs: f64, bytes: u64) {
    metrics::counter!(
        HTTP_REQUESTS_TOTAL,
        "method" => method.as_str(),
        "route_class" => route.as_str(),
        "status" => status.as_str()
    )
    .increment(1);
    metrics::histogram!(
        HTTP_REQUEST_DURATION_SECONDS,
        "method" => method.as_str(),
        "route_class" => route.as_str(),
        "status" => status.as_str()
    )
    .record(secs);
    metrics::counter!(
        HTTP_RESPONSE_BYTES_TOTAL,
        "method" => method.as_str(),
        "route_class" => route.as_str(),
        "status" => status.as_str()
    )
    .increment(bytes);
}

pub fn player_report(result: PlayerReportResult) {
    metrics::counter!(PLAYER_REPORTS_TOTAL, "result" => result.as_str()).increment(1);
}

pub fn process_cpu_seconds(secs: f64) {
    metrics::gauge!(PROCESS_CPU_SECONDS_TOTAL).set(secs);
}

pub fn process_resident_memory(bytes: u64) {
    metrics::gauge!(PROCESS_RESIDENT_MEMORY_BYTES).set(bytes as f64);
}

pub fn process_virtual_memory(bytes: u64) {
    metrics::gauge!(PROCESS_VIRTUAL_MEMORY_BYTES).set(bytes as f64);
}

pub fn process_threads(threads: u64) {
    metrics::gauge!(PROCESS_THREADS).set(threads as f64);
}

pub fn ffmpeg_cpu_seconds(secs: f64) {
    metrics::gauge!(FFMPEG_CPU_SECONDS_TOTAL).set(secs);
}

pub fn ffmpeg_resident_memory(bytes: u64) {
    metrics::gauge!(FFMPEG_RESIDENT_MEMORY_BYTES).set(bytes as f64);
}

pub fn host_cpu_seconds(secs: f64) {
    metrics::gauge!(HOST_CPU_SECONDS_TOTAL).set(secs);
}

pub fn host_memory(total_bytes: u64, available_bytes: u64) {
    metrics::gauge!(HOST_MEMORY_TOTAL_BYTES).set(total_bytes as f64);
    metrics::gauge!(HOST_MEMORY_AVAILABLE_BYTES).set(available_bytes as f64);
}

pub fn host_cpu_cores(cores: f64) {
    metrics::gauge!(HOST_CPU_CORES).set(cores);
}

pub fn cgroup_memory_working_set(bytes: u64) {
    metrics::gauge!(CGROUP_MEMORY_WORKING_SET_BYTES).set(bytes as f64);
}

pub fn cgroup_memory_limit(bytes: u64) {
    metrics::gauge!(CGROUP_MEMORY_LIMIT_BYTES).set(bytes as f64);
}

pub fn cgroup_cpu_seconds(secs: f64) {
    metrics::gauge!(CGROUP_CPU_SECONDS_TOTAL).set(secs);
}

pub fn cgroup_cpu_cores(cores: f64) {
    metrics::gauge!(CGROUP_CPU_CORES).set(cores);
}

pub fn resource_sampler_up(scope: ResourceScope, up: bool) {
    metrics::gauge!(RESOURCE_SAMPLER_UP, "scope" => scope.as_str()).set(if up { 1.0 } else { 0.0 });
}
