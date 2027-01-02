//! The full list of the engine's Prometheus metrics: names, kinds, help text, labels, fixed label
//! values, histogram buckets, and the typed helpers that record them.

use crate::error::{ErrorCode, SourceOutcome};
use crate::job::SeedingState;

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
// HTTP server, auth, state, and search metrics.
pub const API_ERRORS_TOTAL: &str = "torrential_api_errors_total";
pub const STATE_ERRORS_TOTAL: &str = "torrential_state_errors_total";
pub const AUTH_EVENTS_TOTAL: &str = "torrential_auth_events_total";
pub const HTTP_REFUSALS_TOTAL: &str = "torrential_http_refusals_total";
pub const HTTP_CONNECTIONS: &str = "torrential_http_connections";
pub const HTTP_ACCEPT_ERRORS_TOTAL: &str = "torrential_http_accept_errors_total";
pub const PROCESS_OPEN_FDS: &str = "torrential_process_open_fds";
pub const SSE_CLIENTS: &str = "torrential_sse_clients";
pub const HLS_PLAYS: &str = "torrential_hls_plays";
pub const SOURCE_ROWS_TOTAL: &str = "torrential_source_rows_total";
pub const SEARCH_PARTIAL_TOTAL: &str = "torrential_search_partial_total";
pub const LIVE_CHECK_QUEUE_DEPTH: &str = "torrential_live_check_queue_depth";
pub const LIVE_CHECK_WAIT_SECONDS: &str = "torrential_live_check_wait_seconds";
pub const DHT_NODES: &str = "torrential_dht_nodes";
pub const DHT_RESTARTS_TOTAL: &str = "torrential_dht_restarts_total";
pub const ENGINE_INTERFACE_UP: &str = "torrential_engine_interface_up";
pub const TRACKER_SCRAPE_DURATION_SECONDS: &str = "torrential_tracker_scrape_duration_seconds";
pub const LOCATOR_CACHE_TOTAL: &str = "torrential_locator_cache_total";
pub const WEB_SEED_LOOKUP_TOTAL: &str = "torrential_web_seed_lookup_total";
pub const SEGMENTS_FETCH_DURATION_SECONDS: &str = "torrential_segments_fetch_duration_seconds";
pub const SEGMENTS_CACHE_TOTAL: &str = "torrential_segments_cache_total";
pub const SUBTITLE_REQUESTS_TOTAL: &str = "torrential_subtitle_requests_total";
pub const SUBTITLE_FETCH_DURATION_SECONDS: &str = "torrential_subtitle_fetch_duration_seconds";
pub const TITLE_SEARCH_DURATION_SECONDS: &str = "torrential_title_search_duration_seconds";
pub const TITLE_SEARCH_PROVIDER_TOTAL: &str = "torrential_title_search_provider_total";
pub const TITLE_BY_PERSON_DURATION_SECONDS: &str = "torrential_title_by_person_duration_seconds";
pub const TITLE_BY_PERSON_DROPPED_TOTAL: &str = "torrential_title_by_person_dropped_total";
pub const TITLE_LANGUAGES_DURATION_SECONDS: &str = "torrential_title_languages_duration_seconds";
pub const TITLE_LANGUAGES_CACHE_TOTAL: &str = "torrential_title_languages_cache_total";

// Engine, downloads, storage, owner queues.
pub const JOB_FAILURES_TOTAL: &str = "torrential_job_failures_total";
pub const ENGINE_ERRORS_TOTAL: &str = "torrential_engine_errors_total";
pub const TORRENTS_ADDED_TOTAL: &str = "torrential_torrents_added_total";
pub const DISK_AVAILABLE_BYTES: &str = "torrential_disk_available_bytes";
pub const PLAYS_USED_BYTES: &str = "torrential_plays_used_bytes";
pub const PLAYS_MAX_BYTES: &str = "torrential_plays_max_bytes";
pub const PLAYS_EVICTIONS_TOTAL: &str = "torrential_plays_evictions_total";
pub const PLAYS_REFUSALS_TOTAL: &str = "torrential_plays_refusals_total";
pub const DELETIONS_TOTAL: &str = "torrential_deletions_total";
pub const OWNER_COMMANDS_PENDING: &str = "torrential_owner_commands_pending";
pub const OWNER_EVENTS_PENDING: &str = "torrential_owner_events_pending";
pub const METADATA_WAITERS: &str = "torrential_metadata_waiters";
pub const DOWNLOADS_QUEUED: &str = "torrential_downloads_queued";
pub const DISK_REACH_UNREACHABLE: &str = "torrential_disk_reach_unreachable";
pub const DISK_REACH_EVENTS_TOTAL: &str = "torrential_disk_reach_events_total";
pub const WATCH_TIME_FLUSH_TOTAL: &str = "torrential_watch_time_flush_total";
pub const PREFETCH_TOTAL: &str = "torrential_prefetch_total";
pub const TITLE_PLAY_RACES_TOTAL: &str = "torrential_title_play_races_total";
pub const SEASON_SOURCE_TOTAL: &str = "torrential_season_source_total";
pub const SOURCE_FAILURES_TOTAL: &str = "torrential_source_failures_total";
pub const SOURCE_CHANGES_TOTAL: &str = "torrential_source_changes_total";
pub const UPDATE_EVENTS_TOTAL: &str = "torrential_update_events_total";
pub const INDEXER_PROBE_TOTAL: &str = "torrential_indexer_probe_total";
pub const SEEDING_TORRENTS: &str = "torrential_seeding_torrents";
pub const SEEDING_ENDED_TOTAL: &str = "torrential_seeding_ended_total";
pub const UPLOADED_BYTES_TOTAL: &str = "torrential_uploaded_bytes_total";
pub const UPLOAD_LIMIT_BYTES_PER_SECOND: &str = "torrential_upload_limit_bytes_per_second";
pub const SEEDING_SECONDS: &str = "torrential_seeding_seconds";
// Play log and admin analytics.
pub const PLAY_BEATS_TOTAL: &str = "torrential_play_beats_total";
pub const PLAY_LOG_TOTAL: &str = "torrential_play_log_total";
pub const PLAY_LOG_ROWS_TOTAL: &str = "torrential_play_log_rows_total";
pub const LIVE_STREAMS: &str = "torrential_live_streams";
pub const WRONG_PASSWORDS_TOTAL: &str = "torrential_wrong_passwords_total";

// Media, streaming, player reports and cast.
pub const HLS_PLAY_OPEN_TOTAL: &str = "torrential_hls_play_open_total";
pub const HLS_PLAY_FAILURES_TOTAL: &str = "torrential_hls_play_failures_total";
pub const MEDIA_PROBE_DURATION_SECONDS: &str = "torrential_media_probe_duration_seconds";
pub const HLS_PICTURE_TOTAL: &str = "torrential_hls_picture_total";
pub const KEYFRAME_INDEX_WAIT_SECONDS: &str = "torrential_keyframe_index_wait_seconds";
pub const KEYFRAME_SCANS_TOTAL: &str = "torrential_keyframe_scans_total";
pub const KEYFRAME_SCAN_DURATION_SECONDS: &str = "torrential_keyframe_scan_duration_seconds";
pub const KEYFRAME_SCAN_QUEUE_SECONDS: &str = "torrential_keyframe_scan_queue_seconds";
pub const KEYFRAME_SCAN_UNTIMED_TOTAL: &str = "torrential_keyframe_scan_untimed_total";
pub const THUMBNAIL_REQUESTS_TOTAL: &str = "torrential_thumbnail_requests_total";
pub const SUBTITLE_CONVERSION_DURATION_SECONDS: &str = "torrential_subtitle_conversion_duration_seconds";
pub const PLAYER_PROBLEMS_TOTAL: &str = "torrential_player_problems_total";
pub const CAST_OPERATIONS_TOTAL: &str = "torrential_cast_operations_total";
pub const PREVIEW_REQUESTS_TOTAL: &str = "torrential_preview_requests_total";
pub const SUBTITLE_SYNC_AUDIO_DURATION_SECONDS: &str = "torrential_subtitle_sync_audio_duration_seconds";
pub const SUBTITLE_SYNC_LINES_DURATION_SECONDS: &str = "torrential_subtitle_sync_lines_duration_seconds";
pub const SUBTITLE_SYNC_LOOKS_TOTAL: &str = "torrential_subtitle_sync_looks_total";
pub const SUBTITLE_SYNC_FOUND_TOTAL: &str = "torrential_subtitle_sync_found_total";
pub const SUBTITLE_SYNC_CORRECTED_TOTAL: &str = "torrential_subtitle_sync_corrected_total";
pub const SUBTITLE_SYNC_TIMING_DURATION_SECONDS: &str = "torrential_subtitle_sync_timing_duration_seconds";
pub const SUBTITLE_SYNC_DRIFTS_TOTAL: &str = "torrential_subtitle_sync_drifts_total";
pub const SUBTITLE_SYNC_BETTER_TOTAL: &str = "torrential_subtitle_sync_better_total";
pub const FFMPEG_PROCESSES: &str = "torrential_ffmpeg_processes";

const PLAY_BUCKETS: &[f64] = &[
    0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 15.0, 20.0, 25.0, 30.0, 45.0, 60.0, 120.0, 180.0, 300.0,
    600.0, 1800.0,
];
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
const SCAN_BUCKETS: &[f64] = &[0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0];
const HLS_START_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 15.0, 20.0, 30.0, 60.0];
const HTTP_BUCKETS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
const BYTES_BUCKETS: &[f64] = &[1024.0, 4096.0, 16384.0, 65536.0, 262144.0, 524288.0, 1048576.0, 4194304.0, 8388608.0];
const PERMIT_WAIT_BUCKETS: &[f64] = &[0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0];
const PAGES_BUCKETS: &[f64] = &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 12.0, 20.0, 40.0, 60.0];
const ITEMS_BUCKETS: &[f64] = &[0.0, 1.0, 4.0, 8.0, 12.0, 16.0, 20.0, 24.0];
const SEEDING_SECONDS_BUCKETS: &[f64] =
    &[60.0, 300.0, 900.0, 1800.0, 3600.0, 7200.0, 14400.0, 28800.0, 43200.0, 86400.0, 172800.0, 345600.0, 604800.0];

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
        help: "Unpaused torrents downloading in the engine; seeds are not counted.",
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
    // HTTP server, auth, state, and search metrics.
    Metric {
        name: API_ERRORS_TOTAL,
        kind: MetricKind::Counter,
        help: "API failures by route class and error code.",
        labels: &["route_class", "code"],
        buckets: &[],
    },
    Metric {
        name: STATE_ERRORS_TOTAL,
        kind: MetricKind::Counter,
        help: "State database and persistence failures by kind.",
        labels: &["kind"],
        buckets: &[],
    },
    Metric {
        name: AUTH_EVENTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Sign-in, session, and Turnstile events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: HTTP_REFUSALS_TOTAL,
        kind: MetricKind::Counter,
        help: "HTTP requests refused before handling by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: HTTP_CONNECTIONS,
        kind: MetricKind::Gauge,
        help: "Open HTTP connections being served.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: HTTP_ACCEPT_ERRORS_TOTAL,
        kind: MetricKind::Counter,
        help: "HTTP accept loop failures by kind.",
        labels: &["kind"],
        buckets: &[],
    },
    Metric {
        name: PROCESS_OPEN_FDS,
        kind: MetricKind::Gauge,
        help: "Open file descriptors held by the process.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: SSE_CLIENTS,
        kind: MetricKind::Gauge,
        help: "Open server-sent event clients.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: HLS_PLAYS,
        kind: MetricKind::Gauge,
        help: "HLS plays the engine streams now.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: SOURCE_ROWS_TOTAL,
        kind: MetricKind::Counter,
        help: "Rows parsed from source answers by outcome.",
        labels: &["source", "outcome"],
        buckets: &[],
    },
    Metric {
        name: SEARCH_PARTIAL_TOTAL,
        kind: MetricKind::Counter,
        help: "Searches that returned partial results.",
        labels: &["source"],
        buckets: &[],
    },
    Metric {
        name: LIVE_CHECK_QUEUE_DEPTH,
        kind: MetricKind::Gauge,
        help: "Live swarm checks waiting in the queue by priority.",
        labels: &["priority"],
        buckets: &[],
    },
    Metric {
        name: LIVE_CHECK_WAIT_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time live swarm checks waited in the queue, in seconds.",
        labels: &["priority"],
        buckets: STREAM_WAIT_BUCKETS,
    },
    Metric {
        name: DHT_NODES,
        kind: MetricKind::Gauge,
        help: "Nodes in the DHT routing table.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: DHT_RESTARTS_TOTAL,
        kind: MetricKind::Counter,
        help: "DHT routing table restarts.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: ENGINE_INTERFACE_UP,
        kind: MetricKind::Gauge,
        help: "Whether the torrent engine's network interface is up, 1 or 0.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: TRACKER_SCRAPE_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Tracker scrape attempt durations in seconds.",
        labels: &["protocol", "outcome"],
        buckets: LIVE_BUCKETS,
    },
    Metric {
        name: LOCATOR_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Locator resolution cache events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: WEB_SEED_LOOKUP_TOTAL,
        kind: MetricKind::Counter,
        help: "Web seed lookup outcomes.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: SEGMENTS_FETCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "IntroDB segments lookup durations in seconds.",
        labels: &["outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: SEGMENTS_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Segments cache events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Online subtitle requests by operation and outcome.",
        labels: &["operation", "outcome"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_FETCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Online subtitle lookup and fetch durations in seconds.",
        labels: &["operation", "outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: TITLE_SEARCH_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Title catalog search durations in seconds.",
        labels: &["outcome"],
        buckets: SEARCH_BUCKETS,
    },
    Metric {
        name: TITLE_SEARCH_PROVIDER_TOTAL,
        kind: MetricKind::Counter,
        help: "Title catalog search provider outcomes.",
        labels: &["provider", "outcome"],
        buckets: &[],
    },
    Metric {
        name: TITLE_BY_PERSON_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Title catalog by-person lookup durations in seconds.",
        labels: &["outcome"],
        buckets: SEARCH_BUCKETS,
    },
    Metric {
        name: TITLE_BY_PERSON_DROPPED_TOTAL,
        kind: MetricKind::Counter,
        help: "Series dropped from a credited person's list by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: TITLE_LANGUAGES_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Wikidata original-language lookup durations in seconds.",
        labels: &["outcome"],
        buckets: SEARCH_BUCKETS,
    },
    Metric {
        name: TITLE_LANGUAGES_CACHE_TOTAL,
        kind: MetricKind::Counter,
        help: "Original-language cache lookups by event.",
        labels: &["event"],
        buckets: &[],
    },
    // Engine, downloads, storage, owner queues.
    Metric {
        name: JOB_FAILURES_TOTAL,
        kind: MetricKind::Counter,
        help: "Download failures by error code.",
        labels: &["code"],
        buckets: &[],
    },
    Metric {
        name: ENGINE_ERRORS_TOTAL,
        kind: MetricKind::Counter,
        help: "Torrent engine errors by kind.",
        labels: &["kind"],
        buckets: &[],
    },
    Metric {
        name: TORRENTS_ADDED_TOTAL,
        kind: MetricKind::Counter,
        help: "Torrents added to the engine, except seeds, by what they start from and whether they have a tracker.",
        labels: &["source", "trackers"],
        buckets: &[],
    },
    Metric {
        name: DISK_AVAILABLE_BYTES,
        kind: MetricKind::Gauge,
        help: "Free bytes on a disk torrential uses.",
        labels: &["disk"],
        buckets: &[],
    },
    Metric {
        name: PLAYS_USED_BYTES,
        kind: MetricKind::Gauge,
        help: "Bytes the plays folder holds.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PLAYS_MAX_BYTES,
        kind: MetricKind::Gauge,
        help: "Configured maximum bytes in the plays folder.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: PLAYS_EVICTIONS_TOTAL,
        kind: MetricKind::Counter,
        help: "Plays evicted from the plays folder or kept instead, by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: PLAYS_REFUSALS_TOTAL,
        kind: MetricKind::Counter,
        help: "Plays refused for want of storage or for their size, by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: DELETIONS_TOTAL,
        kind: MetricKind::Counter,
        help: "Deletion attempts by outcome.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: OWNER_COMMANDS_PENDING,
        kind: MetricKind::Gauge,
        help: "Commands waiting for the owner loop.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: OWNER_EVENTS_PENDING,
        kind: MetricKind::Gauge,
        help: "Engine events waiting for the owner loop.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: METADATA_WAITERS,
        kind: MetricKind::Gauge,
        help: "Callers waiting for a download's file list.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: DOWNLOADS_QUEUED,
        kind: MetricKind::Gauge,
        help: "Running downloads waiting for an engine slot.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: DISK_REACH_UNREACHABLE,
        kind: MetricKind::Gauge,
        help: "Folders failing to answer disk looks.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: DISK_REACH_EVENTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Folders starting to wait or answering again.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: WATCH_TIME_FLUSH_TOTAL,
        kind: MetricKind::Counter,
        help: "Watch time flush and clean outcomes.",
        labels: &["operation", "outcome"],
        buckets: &[],
    },
    Metric {
        name: PREFETCH_TOTAL,
        kind: MetricKind::Counter,
        help: "Next episode prefetch outcomes.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: TITLE_PLAY_RACES_TOTAL,
        kind: MetricKind::Counter,
        help: "Title plays that started while two sources were tested at once, by which played.",
        labels: &["winner"],
        buckets: &[],
    },
    Metric {
        name: SEASON_SOURCE_TOTAL,
        kind: MetricKind::Counter,
        help: "Episodes watched, by how the quality compares to the one their season should play in.",
        labels: &["quality"],
        buckets: &[],
    },
    Metric {
        name: SOURCE_FAILURES_TOTAL,
        kind: MetricKind::Counter,
        help: "What was noted of title sources that did not play a video.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: SOURCE_CHANGES_TOTAL,
        kind: MetricKind::Counter,
        help: "Sources people changed to by hand and watched, by how the quality compares to the source before.",
        labels: &["quality"],
        buckets: &[],
    },
    Metric {
        name: UPDATE_EVENTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Update check, install and switch events.",
        labels: &["event"],
        buckets: &[],
    },
    Metric {
        name: INDEXER_PROBE_TOTAL,
        kind: MetricKind::Counter,
        help: "Indexer probe and Prowlarr privacy lookup outcomes.",
        labels: &["operation", "outcome"],
        buckets: &[],
    },
    Metric {
        name: SEEDING_TORRENTS,
        kind: MetricKind::Gauge,
        help: "Torrents seeding, waiting to seed or paused, by state.",
        labels: &["state"],
        buckets: &[],
    },
    Metric {
        name: SEEDING_ENDED_TOTAL,
        kind: MetricKind::Counter,
        help: "Seeding ended by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: UPLOADED_BYTES_TOTAL,
        kind: MetricKind::Counter,
        help: "Payload bytes uploaded to peers.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: UPLOAD_LIMIT_BYTES_PER_SECOND,
        kind: MetricKind::Gauge,
        help: "Configured upload limit in bytes per second, where 0 means no limit or seeding is off.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: SEEDING_SECONDS,
        kind: MetricKind::Histogram,
        help: "Seeding durations in seconds.",
        labels: &[],
        buckets: SEEDING_SECONDS_BUCKETS,
    },
    // Play log and admin analytics.
    Metric {
        name: PLAY_BEATS_TOTAL,
        kind: MetricKind::Counter,
        help: "Beats players sent to the play log by outcome.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: PLAY_LOG_TOTAL,
        kind: MetricKind::Counter,
        help: "Play log flush, clean, recovery and delete outcomes.",
        labels: &["operation", "outcome"],
        buckets: &[],
    },
    Metric {
        name: PLAY_LOG_ROWS_TOTAL,
        kind: MetricKind::Counter,
        help: "Play log rows written or dropped by how the play ended.",
        labels: &["end"],
        buckets: &[],
    },
    Metric {
        name: LIVE_STREAMS,
        kind: MetricKind::Gauge,
        help: "Streams playing now by state.",
        labels: &["state"],
        buckets: &[],
    },
    Metric {
        name: WRONG_PASSWORDS_TOTAL,
        kind: MetricKind::Counter,
        help: "Wrong passwords kept, unknown or failed to store.",
        labels: &["outcome"],
        buckets: &[],
    },
    // Media, streaming, player reports and cast.
    Metric {
        name: HLS_PLAY_OPEN_TOTAL,
        kind: MetricKind::Counter,
        help: "HLS play open outcomes.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: HLS_PLAY_FAILURES_TOTAL,
        kind: MetricKind::Counter,
        help: "HLS playback failures by reason.",
        labels: &["reason"],
        buckets: &[],
    },
    Metric {
        name: MEDIA_PROBE_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Media probe durations in seconds.",
        labels: &["source", "outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: HLS_PICTURE_TOTAL,
        kind: MetricKind::Counter,
        help: "HLS picture choices by picture and reason.",
        labels: &["picture", "reason"],
        buckets: &[],
    },
    Metric {
        name: KEYFRAME_INDEX_WAIT_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time each request for a stream waited for its file's keyframe index, in seconds.",
        labels: &["outcome"],
        buckets: PLAY_BUCKETS,
    },
    Metric {
        name: KEYFRAME_SCANS_TOTAL,
        kind: MetricKind::Counter,
        help: "Keyframe scans with ffprobe, and scans answered from the cache, by outcome.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: KEYFRAME_SCAN_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Keyframe scan durations in seconds.",
        labels: &["outcome"],
        buckets: SCAN_BUCKETS,
    },
    Metric {
        name: KEYFRAME_SCAN_QUEUE_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time a keyframe scan waited for the one before it, in seconds.",
        labels: &[],
        buckets: SCAN_BUCKETS,
    },
    Metric {
        name: KEYFRAME_SCAN_UNTIMED_TOTAL,
        kind: MetricKind::Counter,
        help: "Keyframes a scan dropped because they had no usable time.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: THUMBNAIL_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Thumbnail request outcomes.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_CONVERSION_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Subtitle conversion durations in seconds.",
        labels: &["operation", "outcome"],
        buckets: FETCH_BUCKETS,
    },
    Metric {
        name: PLAYER_PROBLEMS_TOTAL,
        kind: MetricKind::Counter,
        help: "Player stream problems by severity and category.",
        labels: &["severity", "category"],
        buckets: &[],
    },
    Metric {
        name: CAST_OPERATIONS_TOTAL,
        kind: MetricKind::Counter,
        help: "Cast operations by operation and outcome.",
        labels: &["operation", "outcome"],
        buckets: &[],
    },
    Metric {
        name: PREVIEW_REQUESTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Link preview request outcomes.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_SYNC_AUDIO_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time to read and hear one piece of audio that subtitles are compared with, in seconds.",
        labels: &["outcome"],
        buckets: HTTP_BUCKETS,
    },
    Metric {
        name: SUBTITLE_SYNC_LINES_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time to read some minutes of the lines of a subtitle inside a video, in seconds.",
        labels: &["outcome"],
        buckets: HTTP_BUCKETS,
    },
    Metric {
        name: SUBTITLE_SYNC_LOOKS_TOTAL,
        kind: MetricKind::Counter,
        help: "Answers about a subtitle's timing at the viewer's place, by state.",
        labels: &["state"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_SYNC_FOUND_TOTAL,
        kind: MetricKind::Counter,
        help: "First timings found for a subtitle, by how much sound on each side of the viewer it took.",
        labels: &["reach"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_SYNC_CORRECTED_TOTAL,
        kind: MetricKind::Counter,
        help: "Timings found for a subtitle that a viewer then changed, by how.",
        labels: &["how"],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_SYNC_TIMING_DURATION_SECONDS,
        kind: MetricKind::Histogram,
        help: "Time to compare the lines of one subtitle with the speech heard, by what was looked for, in seconds.",
        labels: &["step"],
        buckets: HTTP_BUCKETS,
    },
    Metric {
        name: SUBTITLE_SYNC_DRIFTS_TOTAL,
        kind: MetricKind::Counter,
        help: "Answers about a subtitle whose timing keeps changing.",
        labels: &[],
        buckets: &[],
    },
    Metric {
        name: SUBTITLE_SYNC_BETTER_TOTAL,
        kind: MetricKind::Counter,
        help: "Searches for another version of a subtitle that fits the speech, by outcome.",
        labels: &["outcome"],
        buckets: &[],
    },
    Metric {
        name: FFMPEG_PROCESSES,
        kind: MetricKind::Gauge,
        help: "Live ffmpeg and ffprobe children.",
        labels: &[],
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
    Trailer,
    Thumbnail,
}

impl TitleArtKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Background => "background",
            Self::Logo => "logo",
            Self::Trailer => "trailer",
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
    TrailerDropped,
    StatusUnknown,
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
            Self::TrailerDropped => "trailer_dropped",
            Self::StatusUnknown => "status_unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleDetailsField {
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
    Directors,
    Writers,
    Released,
    Awards,
    Status,
    CountryNames,
    Trailers,
    TmdbId,
    TvdbId,
}

impl TitleDetailsField {
    pub fn as_str(self) -> &'static str {
        match self {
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
            Self::Directors => "directors",
            Self::Writers => "writers",
            Self::Released => "released",
            Self::Awards => "awards",
            Self::Status => "status",
            Self::CountryNames => "country_names",
            Self::Trailers => "trailers",
            Self::TmdbId => "tmdb_id",
            Self::TvdbId => "tvdb_id",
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
    SubtitleSync,
    SubtitleSyncBetter,
    Subtitles,
    Ffmpeg,
    Explore,
    ExploreOptions,
    HomeTrending,
    TitleSearch,
    TitlesByPerson,
    Thumbnail,
    Media,
    Segments,
    Admin,
    AdminLive,
    AdminPlays,
    AdminPlaysDelete,
    AdminWatching,
    AdminAlerts,
    PlayBeat,
    Storage,
    Api,
    CastHello,
    Cast,
    CastApi,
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
            Self::SubtitleSync => "subtitle_sync",
            Self::SubtitleSyncBetter => "subtitle_sync_better",
            Self::Subtitles => "subtitles",
            Self::Ffmpeg => "ffmpeg",
            Self::Explore => "explore",
            Self::ExploreOptions => "explore_options",
            Self::HomeTrending => "home_trending",
            Self::TitleSearch => "title_search",
            Self::TitlesByPerson => "titles_by_person",
            Self::Thumbnail => "thumbnail",
            Self::Media => "media",
            Self::Segments => "segments",
            Self::Admin => "admin",
            Self::AdminLive => "admin_live",
            Self::AdminPlays => "admin_plays",
            Self::AdminPlaysDelete => "admin_plays_delete",
            Self::AdminWatching => "admin_watching",
            Self::AdminAlerts => "admin_alerts",
            Self::PlayBeat => "play_beat",
            Self::Storage => "storage",
            Self::Api => "api",
            Self::CastHello => "cast_hello",
            Self::Cast => "cast",
            Self::CastApi => "cast_api",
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

// HTTP server, auth, state, and search metrics.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StateErrorKind {
    Corrupt,
    DiskFull,
    Busy,
    Io,
    WriteFailed,
    MigrationFailed,
}

impl StateErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Corrupt => "corrupt",
            Self::DiskFull => "disk_full",
            Self::Busy => "busy",
            Self::Io => "io",
            Self::WriteFailed => "write_failed",
            Self::MigrationFailed => "migration_failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AuthEvent {
    LoginOk,
    BadLogin,
    TooManyTries,
    UserWait,
    Setup,
    Logout,
    PasswordChanged,
    NotSignedIn,
    SessionLookupError,
    TurnstileFailed,
    TurnstileUnreachable,
}

impl AuthEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LoginOk => "login_ok",
            Self::BadLogin => "bad_login",
            Self::TooManyTries => "too_many_tries",
            Self::UserWait => "user_wait",
            Self::Setup => "setup",
            Self::Logout => "logout",
            Self::PasswordChanged => "password_changed",
            Self::NotSignedIn => "not_signed_in",
            Self::SessionLookupError => "session_lookup_error",
            Self::TurnstileFailed => "turnstile_failed",
            Self::TurnstileUnreachable => "turnstile_unreachable",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpRefusalReason {
    Forbidden,
    Unauthorized,
    Elsewhere,
    CastEnded,
    Moved,
    TooManyRequests,
    BodyTooLarge,
    StrangerEvicted,
    BadHead,
}

impl HttpRefusalReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::Unauthorized => "unauthorized",
            Self::Elsewhere => "elsewhere",
            Self::CastEnded => "cast_ended",
            Self::Moved => "moved",
            Self::TooManyRequests => "too_many_requests",
            Self::BodyTooLarge => "body_too_large",
            Self::StrangerEvicted => "stranger_evicted",
            Self::BadHead => "bad_head",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpAcceptErrorKind {
    Accept,
    SpawnLocalAddr,
}

impl HttpAcceptErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::SpawnLocalAddr => "spawn_local_addr",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceRowOutcome {
    Kept,
    DroppedMissingHash,
    DroppedMissingName,
    DroppedBadRow,
    DroppedBadMagnet,
}

impl SourceRowOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::DroppedMissingHash => "dropped_missing_hash",
            Self::DroppedMissingName => "dropped_missing_name",
            Self::DroppedBadRow => "dropped_bad_row",
            Self::DroppedBadMagnet => "dropped_bad_magnet",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LocatorCacheEvent {
    Hit,
    Miss,
    SingleFlightJoin,
    FailureHit,
    PermitTimeout,
    Evicted,
    Expired,
}

impl LocatorCacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::SingleFlightJoin => "single_flight_join",
            Self::FailureHit => "failure_hit",
            Self::PermitTimeout => "permit_timeout",
            Self::Evicted => "evicted",
            Self::Expired => "expired",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WebSeedLookupOutcome {
    Ok,
    Empty,
    Failed,
    Timeout,
}

impl WebSeedLookupOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SegmentsFetchOutcome {
    Ok,
    Empty,
    Timeout,
    Decode,
    Connect,
    Http,
}

impl SegmentsFetchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Timeout => "timeout",
            Self::Decode => "decode",
            Self::Connect => "connect",
            Self::Http => "http",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SegmentsCacheEvent {
    Hit,
    Miss,
    Expired,
}

impl SegmentsCacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Expired => "expired",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleOperation {
    Find,
    Fetch,
    Vtt,
}

impl SubtitleOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Find => "find",
            Self::Fetch => "fetch",
            Self::Vtt => "vtt",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleOutcome {
    Ok,
    Failed,
    Empty,
    NotFound,
    Timeout,
    Decode,
    Http,
    Connect,
    CacheHit,
}

impl SubtitleOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Empty => "empty",
            Self::NotFound => "not_found",
            Self::Timeout => "timeout",
            Self::Decode => "decode",
            Self::Http => "http",
            Self::Connect => "connect",
            Self::CacheHit => "cache_hit",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleSearchOutcome {
    Ok,
    Empty,
    Partial,
    Failed,
}

impl TitleSearchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleByPersonOutcome {
    Ok,
    Empty,
    Partial,
    Failed,
}

impl TitleByPersonOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleLanguagesOutcome {
    Ok,
    Empty,
    Failed,
    Malformed,
}

impl TitleLanguagesOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Failed => "failed",
            Self::Malformed => "malformed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleLanguagesCacheEvent {
    Hit,
    Miss,
    Stale,
}

impl TitleLanguagesCacheEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Stale => "stale",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleByPersonDroppedReason {
    NotCredited,
    Short,
    SelfTitle,
    LoadFailed,
}

impl TitleByPersonDroppedReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotCredited => "not_credited",
            Self::Short => "short",
            Self::SelfTitle => "self_title",
            Self::LoadFailed => "load_failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleSearchProvider {
    Imdb,
    CinemetaMovie,
    CinemetaSeries,
}

impl TitleSearchProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Imdb => "imdb",
            Self::CinemetaMovie => "cinemeta_movie",
            Self::CinemetaSeries => "cinemeta_series",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleSearchProviderOutcome {
    Ok,
    Empty,
    Timeout,
    Http,
    Connect,
    Decode,
}

impl TitleSearchProviderOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Timeout => "timeout",
            Self::Http => "http",
            Self::Connect => "connect",
            Self::Decode => "decode",
        }
    }
}

pub fn api_error(route: HttpRouteClass, code: ErrorCode) {
    metrics::counter!(API_ERRORS_TOTAL, "route_class" => route.as_str(), "code" => code.as_str()).increment(1);
}

pub fn state_error(kind: StateErrorKind) {
    metrics::counter!(STATE_ERRORS_TOTAL, "kind" => kind.as_str()).increment(1);
}

pub fn auth_event(event: AuthEvent) {
    metrics::counter!(AUTH_EVENTS_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn http_refusal(reason: HttpRefusalReason) {
    metrics::counter!(HTTP_REFUSALS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn http_connection(delta: i64) {
    metrics::gauge!(HTTP_CONNECTIONS).increment(delta as f64);
}

pub fn http_accept_error(kind: HttpAcceptErrorKind) {
    metrics::counter!(HTTP_ACCEPT_ERRORS_TOTAL, "kind" => kind.as_str()).increment(1);
}

pub fn process_open_fds(count: u64) {
    metrics::gauge!(PROCESS_OPEN_FDS).set(count as f64);
}

pub fn sse_clients(delta: i64) {
    metrics::gauge!(SSE_CLIENTS).increment(delta as f64);
}

pub fn hls_plays(count: u64) {
    metrics::gauge!(HLS_PLAYS).set(count as f64);
}

pub fn source_row(source: &str, outcome: SourceRowOutcome) {
    let source = source.to_string();
    metrics::counter!(SOURCE_ROWS_TOTAL, "source" => source, "outcome" => outcome.as_str()).increment(1);
}

pub fn search_partial(source: &str) {
    let source = source.to_string();
    metrics::counter!(SEARCH_PARTIAL_TOTAL, "source" => source).increment(1);
}

pub fn live_check_queue_depth(priority: LivePriority, depth: usize) {
    metrics::gauge!(LIVE_CHECK_QUEUE_DEPTH, "priority" => priority.as_str()).set(depth as f64);
}

pub fn live_check_wait(priority: LivePriority, secs: f64) {
    metrics::histogram!(LIVE_CHECK_WAIT_SECONDS, "priority" => priority.as_str()).record(secs);
}

pub fn dht_nodes(nodes: u32) {
    metrics::gauge!(DHT_NODES).set(f64::from(nodes));
}

pub fn dht_restart() {
    metrics::counter!(DHT_RESTARTS_TOTAL).increment(1);
}

pub fn engine_interface_up(up: bool) {
    metrics::gauge!(ENGINE_INTERFACE_UP).set(if up { 1.0 } else { 0.0 });
}

pub fn tracker_scrape_duration(protocol: TrackerProtocol, outcome: TrackerOutcome, secs: f64) {
    metrics::histogram!(
        TRACKER_SCRAPE_DURATION_SECONDS,
        "protocol" => protocol.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn locator_cache_event(event: LocatorCacheEvent) {
    metrics::counter!(LOCATOR_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn web_seed_lookup(outcome: WebSeedLookupOutcome) {
    metrics::counter!(WEB_SEED_LOOKUP_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn segments_fetch(outcome: SegmentsFetchOutcome, secs: f64) {
    metrics::histogram!(SEGMENTS_FETCH_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn segments_cache_event(event: SegmentsCacheEvent) {
    metrics::counter!(SEGMENTS_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn subtitle_request(operation: SubtitleOperation, outcome: SubtitleOutcome) {
    metrics::counter!(
        SUBTITLE_REQUESTS_TOTAL,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn subtitle_fetch_duration(operation: SubtitleOperation, outcome: SubtitleOutcome, secs: f64) {
    metrics::histogram!(
        SUBTITLE_FETCH_DURATION_SECONDS,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn title_search_duration(outcome: TitleSearchOutcome, secs: f64) {
    metrics::histogram!(TITLE_SEARCH_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn title_search_provider(provider: TitleSearchProvider, outcome: TitleSearchProviderOutcome) {
    metrics::counter!(
        TITLE_SEARCH_PROVIDER_TOTAL,
        "provider" => provider.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn title_by_person_duration(outcome: TitleByPersonOutcome, secs: f64) {
    metrics::histogram!(TITLE_BY_PERSON_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn title_by_person_dropped(reason: TitleByPersonDroppedReason) {
    metrics::counter!(TITLE_BY_PERSON_DROPPED_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn title_languages_duration(outcome: TitleLanguagesOutcome, secs: f64) {
    metrics::histogram!(TITLE_LANGUAGES_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn title_languages_cache(event: TitleLanguagesCacheEvent) {
    metrics::counter!(TITLE_LANGUAGES_CACHE_TOTAL, "event" => event.as_str()).increment(1);
}

// Engine, downloads, storage, owner queues.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiskKind {
    Downloads,
    Plays,
}

impl DiskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Downloads => "downloads",
            Self::Plays => "plays",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TorrentAddSource {
    Magnet,
    File,
    Resume,
}

impl TorrentAddSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Magnet => "magnet",
            Self::File => "file",
            Self::Resume => "resume",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TorrentTrackers {
    Present,
    Missing,
}

impl TorrentTrackers {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EngineErrorKind {
    MetadataFailed,
    ResumeDataFailed,
    TorrentError,
    PollFailed,
    StorageError,
    DiskFull,
    AddFailed,
}

impl EngineErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MetadataFailed => "metadata_failed",
            Self::ResumeDataFailed => "resume_data_failed",
            Self::TorrentError => "torrent_error",
            Self::PollFailed => "poll_failed",
            Self::StorageError => "storage_error",
            Self::DiskFull => "disk_full",
            Self::AddFailed => "add_failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlaysEvictionReason {
    MaxQuota,
    Save,
    Streamed,
    ByHand,
}

impl PlaysEvictionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MaxQuota => "max_quota",
            Self::Save => "save",
            Self::Streamed => "streamed",
            Self::ByHand => "by_hand",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlaysRefusalReason {
    /// Larger than the plays folder may hold.
    OverCap,
    /// Larger than a download may be.
    DownloadCap,
    DiskFull,
    /// A second source beside another, for which other plays would have to leave.
    Spare,
}

impl PlaysRefusalReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OverCap => "over_cap",
            Self::DownloadCap => "download_cap",
            Self::DiskFull => "disk_full",
            Self::Spare => "spare",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeletionOutcome {
    Done,
    Refused,
    Retrying,
}

impl DeletionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Refused => "refused",
            Self::Retrying => "retrying",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiskReachEvent {
    Waiting,
    Recovered,
}

impl DiskReachEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Recovered => "recovered",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchTimeOperation {
    Flush,
    Clean,
}

impl WatchTimeOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flush => "flush",
            Self::Clean => "clean",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchTimeOutcome {
    Ok,
    Failed,
}

impl WatchTimeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayBeatOutcome {
    Ok,
    BadPosition,
    BadVideo,
    BadTab,
}

impl PlayBeatOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::BadPosition => "bad_position",
            Self::BadVideo => "bad_video",
            Self::BadTab => "bad_tab",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayLogOperation {
    Flush,
    Clean,
    Recover,
    Delete,
}

impl PlayLogOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flush => "flush",
            Self::Clean => "clean",
            Self::Recover => "recover",
            Self::Delete => "delete",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayLogOutcome {
    Ok,
    Failed,
}

impl PlayLogOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayLogEnd {
    Stopped,
    Finished,
    Failed,
    Dropped,
}

impl PlayLogEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Dropped => "dropped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveStreamState {
    Playing,
    Buffering,
    Paused,
}

impl LiveStreamState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Buffering => "buffering",
            Self::Paused => "paused",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WrongPasswordOutcome {
    Kept,
    UnknownName,
    StoreFailed,
}

impl WrongPasswordOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::UnknownName => "unknown_name",
            Self::StoreFailed => "store_failed",
        }
    }
}

/// Which of the sources a title play tested at once played.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RaceWinner {
    First,
    /// The one the season last played from, started beside it.
    LastWorking,
    /// Another, started beside it.
    Next,
}

impl RaceWinner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::LastWorking => "last_working",
            Self::Next => "next",
        }
    }
}

/// How the quality of an episode compares to the one its season should play in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeasonQuality {
    Wanted,
    OtherHdr,
    Lower,
    Higher,
    Unknown,
    /// Nothing says what the season should play in.
    NoWish,
}

impl SeasonQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wanted => "wanted",
            Self::OtherHdr => "other_hdr",
            Self::Lower => "lower",
            Self::Higher => "higher",
            Self::Unknown => "unknown",
            Self::NoWish => "no_wish",
        }
    }
}

/// How the resolution of a source someone changed to by hand compares to the one before.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceChange {
    Higher,
    Same,
    Lower,
    /// One of the two does not say.
    Unknown,
}

impl SourceChange {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Higher => "higher",
            Self::Same => "same",
            Self::Lower => "lower",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceFailure {
    Failed,
    /// Another source played where it was too slow, so it counts towards a block.
    Counted,
    Blocked,
    /// It sent a video again.
    Cleared,
}

impl SourceFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Counted => "counted",
            Self::Blocked => "blocked",
            Self::Cleared => "cleared",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrefetchOutcome {
    Ready,
    Failed,
    Cancelled,
    Skipped,
}

impl PrefetchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpdateEvent {
    CheckOk,
    CheckFailed,
    Available,
    InstallStarted,
    Installed,
    RefusedChecksum,
    RefusedTrial,
    InstallFailed,
    SwitchWaiting,
    Switched,
}

impl UpdateEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CheckOk => "check_ok",
            Self::CheckFailed => "check_failed",
            Self::Available => "available",
            Self::InstallStarted => "install_started",
            Self::Installed => "installed",
            Self::RefusedChecksum => "refused_checksum",
            Self::RefusedTrial => "refused_trial",
            Self::InstallFailed => "install_failed",
            Self::SwitchWaiting => "switch_waiting",
            Self::Switched => "switched",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IndexerOperation {
    Check,
    Find,
    PrivacyLookup,
}

impl IndexerOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Find => "find",
            Self::PrivacyLookup => "privacy_lookup",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IndexerOutcome {
    Ok,
    Fails,
    Refused,
    Timeout,
    Error,
}

impl IndexerOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Fails => "fails",
            Self::Refused => "refused",
            Self::Timeout => "timeout",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeedingEnd {
    Ratio,
    Time,
    Removed,
    FilesMissing,
    Failed,
    /// A new selection, get or failed verify reopened the job.
    Reopened,
}

impl SeedingEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ratio => "ratio",
            Self::Time => "time",
            Self::Removed => "removed",
            Self::FilesMissing => "files_missing",
            Self::Failed => "failed",
            Self::Reopened => "reopened",
        }
    }
}

pub fn job_failure(code: crate::error::ErrorCode) {
    metrics::counter!(JOB_FAILURES_TOTAL, "code" => code.as_str()).increment(1);
}

pub fn engine_error(kind: EngineErrorKind) {
    metrics::counter!(ENGINE_ERRORS_TOTAL, "kind" => kind.as_str()).increment(1);
}

pub fn torrent_added(source: TorrentAddSource, trackers: TorrentTrackers) {
    metrics::counter!(
        TORRENTS_ADDED_TOTAL,
        "source" => source.as_str(),
        "trackers" => trackers.as_str()
    )
    .increment(1);
}

pub fn disk_available(disk: DiskKind, bytes: u64) {
    metrics::gauge!(DISK_AVAILABLE_BYTES, "disk" => disk.as_str()).set(bytes as f64);
}

pub fn plays_space(used_bytes: u64, max_bytes: u64) {
    metrics::gauge!(PLAYS_USED_BYTES).set(used_bytes as f64);
    metrics::gauge!(PLAYS_MAX_BYTES).set(max_bytes as f64);
}

pub fn plays_eviction(reason: PlaysEvictionReason) {
    metrics::counter!(PLAYS_EVICTIONS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn plays_refusal(reason: PlaysRefusalReason) {
    metrics::counter!(PLAYS_REFUSALS_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn deletion(outcome: DeletionOutcome) {
    metrics::counter!(DELETIONS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn owner_queues(commands_pending: usize, events_pending: usize, metadata_waiters: usize, downloads_queued: usize) {
    metrics::gauge!(OWNER_COMMANDS_PENDING).set(commands_pending as f64);
    metrics::gauge!(OWNER_EVENTS_PENDING).set(events_pending as f64);
    metrics::gauge!(METADATA_WAITERS).set(metadata_waiters as f64);
    metrics::gauge!(DOWNLOADS_QUEUED).set(downloads_queued as f64);
}

pub fn disk_reach_unreachable(folders: usize) {
    metrics::gauge!(DISK_REACH_UNREACHABLE).set(folders as f64);
}

pub fn disk_reach_event(event: DiskReachEvent) {
    metrics::counter!(DISK_REACH_EVENTS_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn watch_time_flush(operation: WatchTimeOperation, outcome: WatchTimeOutcome) {
    metrics::counter!(
        WATCH_TIME_FLUSH_TOTAL,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn play_beat(outcome: PlayBeatOutcome) {
    metrics::counter!(PLAY_BEATS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn play_log(operation: PlayLogOperation, outcome: PlayLogOutcome) {
    metrics::counter!(
        PLAY_LOG_TOTAL,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn play_log_row(end: PlayLogEnd) {
    metrics::counter!(PLAY_LOG_ROWS_TOTAL, "end" => end.as_str()).increment(1);
}

pub fn live_streams(state: LiveStreamState, count: usize) {
    metrics::gauge!(LIVE_STREAMS, "state" => state.as_str()).set(count as f64);
}

pub fn wrong_password(outcome: WrongPasswordOutcome) {
    metrics::counter!(WRONG_PASSWORDS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn prefetch(outcome: PrefetchOutcome) {
    metrics::counter!(PREFETCH_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn title_play_race(winner: RaceWinner) {
    metrics::counter!(TITLE_PLAY_RACES_TOTAL, "winner" => winner.as_str()).increment(1);
}

pub fn season_source(quality: SeasonQuality) {
    metrics::counter!(SEASON_SOURCE_TOTAL, "quality" => quality.as_str()).increment(1);
}

pub fn source_change(quality: SourceChange) {
    metrics::counter!(SOURCE_CHANGES_TOTAL, "quality" => quality.as_str()).increment(1);
}

pub fn source_failure(event: SourceFailure) {
    metrics::counter!(SOURCE_FAILURES_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn update_event(event: UpdateEvent) {
    metrics::counter!(UPDATE_EVENTS_TOTAL, "event" => event.as_str()).increment(1);
}

pub fn indexer_probe(operation: IndexerOperation, outcome: IndexerOutcome) {
    metrics::counter!(
        INDEXER_PROBE_TOTAL,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn seeding_torrents(active: usize, waiting: usize, paused: usize) {
    metrics::gauge!(SEEDING_TORRENTS, "state" => SeedingState::Active.as_str()).set(active as f64);
    metrics::gauge!(SEEDING_TORRENTS, "state" => SeedingState::Waiting.as_str()).set(waiting as f64);
    metrics::gauge!(SEEDING_TORRENTS, "state" => SeedingState::Paused.as_str()).set(paused as f64);
}

pub fn seeding_ended(reason: SeedingEnd) {
    metrics::counter!(SEEDING_ENDED_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn uploaded_bytes(bytes: u64) {
    metrics::counter!(UPLOADED_BYTES_TOTAL).increment(bytes);
}

pub fn upload_limit(bytes_per_second: u64) {
    metrics::gauge!(UPLOAD_LIMIT_BYTES_PER_SECOND).set(bytes_per_second as f64);
}

pub fn seeding_seconds(secs: f64) {
    metrics::histogram!(SEEDING_SECONDS).record(secs);
}

// Media, streaming, player reports and cast.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsPlayOpenOutcome {
    Ok,
    ProbeFailed,
    NoVideo,
    NoDuration,
    InvalidDuration,
    TooLong,
    KeyframeError,
    KeyframesNotReady,
    CapacityBusy,
    Ended,
    Other,
}

impl HlsPlayOpenOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::ProbeFailed => "probe_failed",
            Self::NoVideo => "no_video",
            Self::NoDuration => "no_duration",
            Self::InvalidDuration => "invalid_duration",
            Self::TooLong => "too_long",
            Self::KeyframeError => "keyframe_error",
            Self::KeyframesNotReady => "keyframes_not_ready",
            Self::CapacityBusy => "capacity_busy",
            Self::Ended => "ended",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsPlayFailureReason {
    InitFailed,
    SegmentFailed,
    FfmpegStartFailed,
    FfmpegFailed,
    SplitterBroken,
}

impl HlsPlayFailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InitFailed => "init_failed",
            Self::SegmentFailed => "segment_failed",
            Self::FfmpegStartFailed => "ffmpeg_start_failed",
            Self::FfmpegFailed => "ffmpeg_failed",
            Self::SplitterBroken => "splitter_broken",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaProbeSource {
    Cache,
    Ffprobe,
    NoFfprobe,
}

impl MediaProbeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Ffprobe => "ffprobe",
            Self::NoFfprobe => "no_ffprobe",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaProbeOutcome {
    Ok,
    Failed,
}

impl MediaProbeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsPicture {
    Copy,
    H264,
    Refused,
}

impl HlsPicture {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::H264 => "h264",
            Self::Refused => "refused",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlsPictureReason {
    BrowserH264,
    IdleH264,
    KeyframesIndex,
    KeyframesScanned,
    GapWide,
    NoIndex,
    NotDownloaded,
    ScanRunning,
    KeyframeTimeout,
}

impl HlsPictureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BrowserH264 => "browser_h264",
            Self::IdleH264 => "idle_h264",
            Self::KeyframesIndex => "keyframes_index",
            Self::KeyframesScanned => "keyframes_scanned",
            Self::GapWide => "gap_wide",
            Self::NoIndex => "no_index",
            Self::NotDownloaded => "not_downloaded",
            Self::ScanRunning => "scan_running",
            Self::KeyframeTimeout => "keyframe_timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyframeIndexOutcome {
    Ok,
    /// The file has no index the engine reads.
    None,
    /// It did not arrive in time.
    Late,
    /// The player went away while it waited.
    Abandoned,
}

impl KeyframeIndexOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::None => "none",
            Self::Late => "late",
            Self::Abandoned => "abandoned",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyframeScanOutcome {
    Ok,
    CacheHit,
    NoKeyframes,
    Backwards,
    Failed,
    Timeout,
}

impl KeyframeScanOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::CacheHit => "cache_hit",
            Self::NoKeyframes => "no_keyframes",
            Self::Backwards => "backwards",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThumbnailOutcome {
    CacheHit,
    Ok,
    NotReady,
    NotDownloaded,
    QueueTimeout,
    FfmpegTimeout,
    FfmpegFailed,
}

impl ThumbnailOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CacheHit => "cache_hit",
            Self::Ok => "ok",
            Self::NotReady => "not_ready",
            Self::NotDownloaded => "not_downloaded",
            Self::QueueTimeout => "queue_timeout",
            Self::FfmpegTimeout => "ffmpeg_timeout",
            Self::FfmpegFailed => "ffmpeg_failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleConversionSource {
    Embedded,
    File,
}

impl SubtitleConversionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::File => "file",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleConversionOutcome {
    Ok,
    Failed,
}

impl SubtitleConversionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerProblemSeverity {
    Fatal,
    Retried,
    Unknown,
}

impl PlayerProblemSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fatal => "fatal",
            Self::Retried => "retried",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerProblemCategory {
    Network,
    Media,
    Manifest,
    Key,
    Segment,
    Other,
}

impl PlayerProblemCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Media => "media",
            Self::Manifest => "manifest",
            Self::Key => "key",
            Self::Segment => "segment",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CastOperation {
    Search,
    Start,
    Play,
    Poll,
    Control,
    Switch,
    Seek,
    Send,
}

impl CastOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Start => "start",
            Self::Play => "play",
            Self::Poll => "poll",
            Self::Control => "control",
            Self::Switch => "switch",
            Self::Seek => "seek",
            Self::Send => "send",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CastOutcome {
    Ok,
    Empty,
    Timeout,
    Refused,
    Lost,
    Error,
}

impl CastOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Timeout => "timeout",
            Self::Refused => "refused",
            Self::Lost => "lost",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncAudioOutcome {
    Ok,
    Failed,
    Timeout,
}

impl SubtitleSyncAudioOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncState {
    Synced,
    Nearby,
    Listening,
    Waiting,
    Unsure,
    NoMatch,
    Unreadable,
}

impl SubtitleSyncState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Synced => "synced",
            Self::Nearby => "nearby",
            Self::Listening => "listening",
            Self::Waiting => "waiting",
            Self::Unsure => "unsure",
            Self::NoMatch => "nomatch",
            Self::Unreadable => "unreadable",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncReach {
    Near,
    Middle,
    Far,
    Widest,
}

impl SubtitleSyncReach {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Near => "2m",
            Self::Middle => "5m",
            Self::Far => "10m",
            Self::Widest => "20m",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncCorrection {
    Undo,
    Reset,
    Shift,
}

impl SubtitleSyncCorrection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Reset => "reset",
            Self::Shift => "shift",
        }
    }
}

/// What the lines of a subtitle are compared with the speech for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncStep {
    Steady,
    Drift,
    Better,
}

impl SubtitleSyncStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Steady => "steady",
            Self::Drift => "drift",
            Self::Better => "better",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubtitleSyncBetter {
    Found,
    None,
    Timeout,
}

impl SubtitleSyncBetter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::None => "none",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreviewOutcome {
    Rendered,
    KeptFallback,
    LookupTimeout,
    LookupFailed,
    Offline,
    InvalidPath,
}

impl PreviewOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rendered => "rendered",
            Self::KeptFallback => "kept_fallback",
            Self::LookupTimeout => "lookup_timeout",
            Self::LookupFailed => "lookup_failed",
            Self::Offline => "offline",
            Self::InvalidPath => "invalid_path",
        }
    }
}

pub fn hls_play_open(outcome: HlsPlayOpenOutcome) {
    metrics::counter!(HLS_PLAY_OPEN_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn hls_play_failure(reason: HlsPlayFailureReason) {
    metrics::counter!(HLS_PLAY_FAILURES_TOTAL, "reason" => reason.as_str()).increment(1);
}

pub fn media_probe(source: MediaProbeSource, outcome: MediaProbeOutcome, secs: f64) {
    metrics::histogram!(
        MEDIA_PROBE_DURATION_SECONDS,
        "source" => source.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn hls_picture(picture: HlsPicture, reason: HlsPictureReason) {
    metrics::counter!(
        HLS_PICTURE_TOTAL,
        "picture" => picture.as_str(),
        "reason" => reason.as_str()
    )
    .increment(1);
}

pub fn keyframe_index_wait(outcome: KeyframeIndexOutcome, secs: f64) {
    metrics::histogram!(KEYFRAME_INDEX_WAIT_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn keyframe_scan(outcome: KeyframeScanOutcome) {
    metrics::counter!(KEYFRAME_SCANS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn keyframe_scan_duration(outcome: KeyframeScanOutcome, secs: f64) {
    metrics::histogram!(KEYFRAME_SCAN_DURATION_SECONDS, "outcome" => outcome.as_str()).record(secs);
}

pub fn keyframe_scan_queue(secs: f64) {
    metrics::histogram!(KEYFRAME_SCAN_QUEUE_SECONDS).record(secs);
}

pub fn keyframe_scan_untimed(count: u64) {
    metrics::counter!(KEYFRAME_SCAN_UNTIMED_TOTAL).increment(count);
}

pub fn thumbnail_request(outcome: ThumbnailOutcome) {
    metrics::counter!(THUMBNAIL_REQUESTS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn subtitle_conversion(source: SubtitleConversionSource, outcome: SubtitleConversionOutcome, secs: f64) {
    metrics::histogram!(
        SUBTITLE_CONVERSION_DURATION_SECONDS,
        "operation" => source.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn player_problem(severity: PlayerProblemSeverity, category: PlayerProblemCategory) {
    metrics::counter!(
        PLAYER_PROBLEMS_TOTAL,
        "severity" => severity.as_str(),
        "category" => category.as_str()
    )
    .increment(1);
}

pub fn cast_operation(operation: CastOperation, outcome: CastOutcome) {
    metrics::counter!(
        CAST_OPERATIONS_TOTAL,
        "operation" => operation.as_str(),
        "outcome" => outcome.as_str()
    )
    .increment(1);
}

pub fn preview_request(outcome: PreviewOutcome) {
    metrics::counter!(PREVIEW_REQUESTS_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn subtitle_sync_audio(outcome: SubtitleSyncAudioOutcome, secs: f64) {
    metrics::histogram!(
        SUBTITLE_SYNC_AUDIO_DURATION_SECONDS,
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn subtitle_sync_lines(outcome: SubtitleSyncAudioOutcome, secs: f64) {
    metrics::histogram!(
        SUBTITLE_SYNC_LINES_DURATION_SECONDS,
        "outcome" => outcome.as_str()
    )
    .record(secs);
}

pub fn subtitle_sync_look(state: SubtitleSyncState) {
    metrics::counter!(SUBTITLE_SYNC_LOOKS_TOTAL, "state" => state.as_str()).increment(1);
}

pub fn subtitle_sync_found(reach: SubtitleSyncReach) {
    metrics::counter!(SUBTITLE_SYNC_FOUND_TOTAL, "reach" => reach.as_str()).increment(1);
}

pub fn subtitle_sync_corrected(how: SubtitleSyncCorrection) {
    metrics::counter!(SUBTITLE_SYNC_CORRECTED_TOTAL, "how" => how.as_str()).increment(1);
}

pub fn subtitle_sync_timing(step: SubtitleSyncStep, secs: f64) {
    metrics::histogram!(SUBTITLE_SYNC_TIMING_DURATION_SECONDS, "step" => step.as_str()).record(secs);
}

pub fn subtitle_sync_drifts() {
    metrics::counter!(SUBTITLE_SYNC_DRIFTS_TOTAL).increment(1);
}

pub fn subtitle_sync_better(outcome: SubtitleSyncBetter) {
    metrics::counter!(SUBTITLE_SYNC_BETTER_TOTAL, "outcome" => outcome.as_str()).increment(1);
}

pub fn ffmpeg_processes(count: usize) {
    metrics::gauge!(FFMPEG_PROCESSES).set(count as f64);
}
