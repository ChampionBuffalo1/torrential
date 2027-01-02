// The engine's JSON, as the Rust types that write it describe it. `cargo test` writes this file
// from crates/core and crates/daemon/src/daemon/web, and fails when it was out of date.

export type ErrorCode = "usage" | "confirmation_required" | "invalid_ref" | "invalid_torrent" | "not_found" | "ambiguous_ref" | "job_conflict" | "path_conflict" | "providers_unavailable" | "metadata_timeout" | "network_unavailable" | "fetch_failed" | "sandbox_network_blocked" | "sandbox_write_blocked" | "daemon_unavailable" | "daemon_version" | "state_corrupt" | "disk_full" | "too_large" | "no_selection" | "storage_error" | "verification_failed" | "no_source" | "interrupted" | "not_signed_in" | "bad_login" | "local_only" | "admin_only" | "captcha_failed" | "internal";

export type Details = { "candidates": Array<Candidate> } | { "sources": Array<SourceReport> } | { "space": { required: number, available: number, } } | { "sandbox": { signal: string, harness: string | null, } } | { "versions": { client: string, daemon: string, } } | { "paths": Array<string> } | { "tried": Array<Tried> };

export type Candidate = { id: string, name: string, kind: CandidateKind, };

export type CandidateKind = "download" | "search result";

export type Error = { code: ErrorCode, message: string, hint?: string | null, details?: Details | null, next?: string | null, };

export type Category = "video" | "audio" | "software" | "book" | "game" | "dataset" | "other";

export type Flag = "official" | "trusted" | "public_domain" | "creative_commons" | "cam" | "adult";

export type Resolution = "sd" | "720p" | "1080p" | "2160p";

export type Codec = "h264" | "hevc" | "av1";

export type Quality = {
/**
 * `None` when the name carries no resolution tag.
 */
resolution: Resolution | null, codec: Codec | null,
/**
 * HDR10, HDR10+, or Dolby Vision. False when the name does not say, which
 * usually means SDR.
 */
hdr: boolean, };

export type Swarm = "strong" | "fair" | "weak" | "unknown";

export type SeedCount = {
/**
 * The indexer, or for a meta-index such as Knaben, the index it read the count from.
 */
indexer: string, seeders: number, };

export type Live = { "from": "trackers", seeders: number, leechers: number, } | { "from": "dht", peers: number, } | { "from": "unreachable" };

export type Demoted = {
/**
 * Such as `archive.org: 42 min, expected 181`.
 */
why: string,
/**
 * It is likely not the title at all, so a play tries it only when asked for it by name.
 */
rejected?: boolean, };

export type Spoken = {
/**
 * The languages it marks. Empty when it marks none, which says nothing of what it is in.
 */
languages: Array<string>,
/**
 * It says it has audio in several languages, as `Dual Audio` and `MULTi` do, which may be more
 * than it marks.
 */
several: boolean, };

export type Release = { id: string, name: string, size: number | null, seeders: number | null, leechers: number | null, published: number | null, category: Category | null, quality: Quality, flags: Array<Flag>, sources: Array<string>, magnet: string | null, torrent_url: string | null, info_url: string | null, span?: string, swarm?: Swarm, spoken?: Spoken, failed?: Skip, seeds?: Array<SeedCount>, live?: Live, mismatch?: string, demoted?: Demoted, };

export type SourceOutcome = { "outcome": "ok", results: number, } | { "outcome": "cached", results: number, } | { "outcome": "timeout" } | { "outcome": "http", status: number, } | { "outcome": "connect", reason: string, } | { "outcome": "bad_response", reason: string, } | { "outcome": "irrelevant" };

export type SourceReport = { source: string, elapsed_ms: number, } & ({ "outcome": "ok", results: number, } | { "outcome": "cached", results: number, } | { "outcome": "timeout" } | { "outcome": "http", status: number, } | { "outcome": "connect", reason: string, } | { "outcome": "bad_response", reason: string, } | { "outcome": "irrelevant" });

export type SearchResult = {
/**
 * The web app does not read it, so its TypeScript does not describe it.
 */
query: unknown,
/**
 * Ranked, filtered, and cut to `query.limit`.
 */
releases: Array<Release>,
/**
 * Matching releases before the limit.
 */
total: number,
/**
 * Hidden by the adult filter.
 */
hidden_adult: number, sources: Array<SourceReport>, elapsed_ms: number, };

export type Place = "folder" | "plays";

export type Selection = { "kind": "all" } | { "kind": "patterns", "value": Array<string> };

export type JobStatus = { "state": "queued" } | { "state": "metadata" } | { "state": "checking" } | { "state": "downloading" } | { "state": "paused" } | { "state": "done", finished_at: number, } | { "state": "error", error: Error, };

export type Progress = {
/**
 * Bytes selected for download. `None` until metadata arrives.
 */
size: number | null,
/**
 * Selected bytes in pieces that passed their hash check.
 */
verified: number, piece_map?: string | null,
/**
 * Payload bytes per second.
 */
down_rate: number, up_rate: number, peers: number, seeds: number,
/**
 * Seconds to completion at the current rate. `None` until the rate has stayed
 * above zero for ten seconds.
 */
eta: number | null, };

export type SeedingState = "active" | "waiting" | "paused";

export type JobSeeding = { state: SeedingState,
/**
 * Payload bytes uploaded over the life of the job, once the engine has reported them.
 */
uploaded?: number | null,
/**
 * Uploaded divided by downloaded, but never less than the selected size, once the engine
 * has reported both.
 */
ratio?: number | null, };

export type TitleLink = { title: string, span: string,
/**
 * The search result the download came from.
 */
release: string | null, };

export type Job = { id: string, info_hash: string,
/**
 * Unknown until metadata arrives for a bare infohash.
 */
name: string | null, dir: string,
/**
 * `dir` joined with the torrent's name, once the name is known.
 */
path: string | null, progress: Progress, selection: Selection,
/**
 * Unix seconds.
 */
added_at: number,
/**
 * The title the download was made for, when playing a title made it.
 */
title?: TitleLink | null, place: Place,
/**
 * The network interface this download reaches peers through, named while it is missing or
 * down. Nothing arrives until it is back.
 */
waiting_for?: string | null,
/**
 * Started from incognito or link mode in the web app, which leaves it off the Downloads page.
 */
unlisted?: boolean,
/**
 * Present while a finished download is seeded or waits to seed.
 */
seeding?: JobSeeding | null, } & ({ "state": "queued" } | { "state": "metadata" } | { "state": "checking" } | { "state": "downloading" } | { "state": "paused" } | { "state": "done", finished_at: number, } | { "state": "error", error: Error, });

export type Event = { "event": "snapshot", jobs: Array<Job>, } | { "event": "job", job: Job, } | { "event": "removed", id: string, } | { "event": "heartbeat", at: number, } | { "event": "search_update", result: SearchResult, pending: Array<string>, };

export type FileRisk = "executable";

export type TorrentFile = { index: number,
/**
 * Relative to the torrent's folder, sanitized.
 */
path: string, size: number, selected: boolean, verified: number, risk?: FileRisk | null, };

export type MetadataSource = "download" | "cache" | "torrent_file" | "torrent_url" | "peers";

export type FilesReply = { id: string, name: string | null, total_size: number, files: Array<TorrentFile>, metadata_source: MetadataSource, elapsed_ms: number, };

export type ChangeResult = "paused" | "already_paused" | "already_done" | "already_stopped" | "resumed" | "already_running" | "removed" | "already_removed" | "checking";

export type Kept = { path: string, reason: string, };

export type Change = { id: string, name: string | null, result: ChangeResult, path?: string | null,
/**
 * What `rm` deleted from disk: a play's folder.
 */
deleted?: Array<string>,
/**
 * What `rm --delete` moved to the Trash: the files of a download in a folder the person chose.
 */
trashed?: Array<string>,
/**
 * What `rm` was to delete and left.
 */
kept?: Array<Kept>, };

export type Kind = "film" | "series";

export type CatalogType = "all" | "movies" | "shows";

export type CatalogSort = "popular" | "featured" | "new";

export type Country = "US" | "UK" | "AU" | "CA" | "NZ" | "IE";

export type TitleCard = { id: string, kind: Kind, name: string,
/**
 * A film's year, or the year a series began.
 */
year: number | null,
/**
 * IMDb's rating, 0 to 10, written with the one decimal IMDb shows.
 */
rating: number | null, };

export type Art = { poster: boolean, background: boolean, logo: boolean, };

export type EpisodeInfo = { name: string | null,
/**
 * Unix seconds. `None` when no date is announced.
 */
aired: number | null,
/**
 * The air date has passed, so the episode plays.
 */
has_aired: boolean, overview: string | null, thumbnail: boolean, season: number, episode: number, };

export type Season = { number: number, episodes: Array<EpisodeInfo>, };

export type ShowStatus = "continuing" | "ended";

export type TitleDetails = { synopsis: string | null, genres: Array<string>, runtime_min: number | null, cast: Array<string>,
/**
 * The countries the title is from, of those whose codes release names carry. Empty when it
 * is from none of them or the catalog does not say.
 */
countries: Array<Country>, art: Art,
/**
 * Empty for a film. Season 0 holds specials.
 */
seasons: Array<Season>, directors: Array<string>, writers: Array<string>, released: number | null, awards: string | null, status: ShowStatus | null, country_names: Array<string>,
/**
 * YouTube video IDs, in Cinemeta's order.
 */
trailers: Array<string>, tmdb_id: number | null, tvdb_id: number | null, id: string, kind: Kind, name: string,
/**
 * A film's year, or the year a series began.
 */
year: number | null,
/**
 * IMDb's rating, 0 to 10, written with the one decimal IMDb shows.
 */
rating: number | null, };

export type CatalogItem = { genres: Array<string>, id: string, kind: Kind, name: string,
/**
 * A film's year, or the year a series began.
 */
year: number | null,
/**
 * IMDb's rating, 0 to 10, written with the one decimal IMDb shows.
 */
rating: number | null, };

export type CatalogPage = { items: Array<CatalogItem>,
/**
 * Opaque. `None` when there is no next page.
 */
next_cursor: string | null,
/**
 * The catalog is unavailable, so items come from cache.
 */
offline: boolean,
/**
 * Served from a stale cache after a failed fetch.
 */
stale: boolean,
/**
 * The scan cap was reached, so more titles may exist.
 */
truncated: boolean, };

export type ExploreOptions = { online: boolean,
/**
 * Ordered genres accepted by browse.
 */
genres: Array<string>,
/**
 * Current year descending to the oldest year the catalogs cover.
 */
years: Array<number>, current_year: number, };

export type HomeRail = {
/**
 * Such as `Action movies` or `Top rated TV shows`.
 */
title: string, kind: CatalogType, sort: CatalogSort,
/**
 * The rail's genre filter, when it is for one genre.
 */
genre: string | null, cards: Array<TitleCard>, };

export type HomeTrending = { rails: Array<HomeRail>, offline: boolean, stale: boolean, };

export type Watched = { video: string, position: number, duration: number | null, finished: boolean, at: number, };

export type Next = { video: string,
/**
 * Seconds to resume at, or `None` to start from the beginning.
 */
resume_at: number | null, };

export type TitlePage = { saved: boolean,
/**
 * Every film or episode of the title with a position, the most recently watched last.
 */
watched: Array<Watched>,
/**
 * `None` when the film is finished or the series is caught up.
 */
next: Next | null,
/**
 * What Play plays: `next`, or else the film or the first aired episode from the start. `None`
 * while no episode of a series has aired.
 */
play_target: Next | null,
/**
 * The downloads made by playing this title.
 */
downloads: Array<Job>, synopsis: string | null, genres: Array<string>, runtime_min: number | null, cast: Array<string>,
/**
 * The countries the title is from, of those whose codes release names carry. Empty when it
 * is from none of them or the catalog does not say.
 */
countries: Array<Country>, art: Art,
/**
 * Empty for a film. Season 0 holds specials.
 */
seasons: Array<Season>, directors: Array<string>, writers: Array<string>, released: number | null, awards: string | null, status: ShowStatus | null, country_names: Array<string>,
/**
 * YouTube video IDs, in Cinemeta's order.
 */
trailers: Array<string>, tmdb_id: number | null, tvdb_id: number | null, id: string, kind: Kind, name: string,
/**
 * A film's year, or the year a series began.
 */
year: number | null,
/**
 * IMDb's rating, 0 to 10, written with the one decimal IMDb shows.
 */
rating: number | null, };

export type Continue = { title: TitleCard, video: string, episode: EpisodeInfo | null,
/**
 * `None` when the video has not been started, as the episode after a finished one.
 */
resume_at: number | null, duration: number | null, };

export type Home = {
/**
 * The most recently watched first.
 */
continue: Array<Continue>, saved: Array<TitleCard>, };

export type Check = "file_list" | "start" | "first_bytes";

export type Skip = { "reason": "no_file_list", waited_s: number, text: string, } | { "reason": "no_video", text: string, } | { "reason": "unplayable", container: string, text: string, } | { "reason": "not_on_tv", container: string, text: string, } | { "reason": "too_large", error: Error, text: string, } | { "reason": "no_data", waited_s: number, text: string, } | { "reason": "stalled", text: string, } | { "reason": "failed", error: Error, text: string, };

export type Tried = { release: string, reason: Skip, };

export type AttemptEvent = { "type": "resolved", video: string, title: TitleCard, episode: EpisodeInfo | null, } | { "type": "searched", found: number, sources: Array<SourceReport>, } | { "type": "trying", rank: number, of: number, release: Release, } | { "type": "check", check: Check, } | { "type": "skipped", release: string, reason: Skip, } | { "type": "playing", video: string, release: Release, job: string, file: number, resume_at: number | null, } | { "type": "failed", error: Error, tried: Array<Tried>, };

export type Playback = "hevc-hdr" | "hevc" | "h264";

export type Decoding = "hardware" | "software" | "no";

export type Decoders = { h264: Decoding, hevc: Decoding, av1: Decoding, };

export type Container = "mkv" | "mp4" | "webm" | "avi" | "ts" | "mov" | "mpeg" | "wmv";

export type Tv = {
/**
 * The renderer's UDN and its address, such as `uuid:6a3e…@192.168.1.40`. A device that
 * copies a TV's UDN from another address is another TV, and so is the TV at a new address.
 */
id: string,
/**
 * The name the TV gives itself, such as `[LG] webOS TV OLED55C1`.
 */
name: string,
/**
 * Its IP address on the home network.
 */
address: string,
/**
 * The containers a cast sends it as they are.
 */
plays: Array<Container>,
/**
 * The newest video codec it says it decodes, which picks the sources a title cast tries.
 */
decodes: Playback,
/**
 * Whether torrential can set its volume.
 */
volume: boolean, };

export type CastState = { "state": "finding" } | { "state": "loading" } | { "state": "playing" } | { "state": "paused" } | { "state": "ended", error: Error | null, };

export type Cast = {
/**
 * The TV's ID.
 */
tv: string, tv_name: string,
/**
 * The film's name and year, the series' name and the episode, or the file's name.
 */
name: string,
/**
 * The film or episode, whose position the watch history keeps.
 */
video: string | null,
/**
 * The download it plays from, once a source starts.
 */
download: string | null, file: number | null,
/**
 * The subtitle file sent with the video, relative to the torrent's folder.
 */
subtitle: string | null,
/**
 * Seconds, as the TV last said.
 */
position: number | null, duration: number | null,
/**
 * From 0 to 100, for a TV whose volume torrential can set.
 */
volume: number | null,
/**
 * Unix seconds.
 */
started_at: number,
/**
 * The source the person is switching to, from when they choose it until the TV plays it. The
 * TV plays the source before it until the new one is found.
 */
switching: string | null,
/**
 * Why the last switch did not happen, until the next one. The TV plays the source before it.
 */
switch_error: Error | null, } & ({ "state": "finding" } | { "state": "loading" } | { "state": "playing" } | { "state": "paused" } | { "state": "ended", error: Error | null, });

export type TvList = { tvs: Array<Tv>, casts: Array<Cast>, };

export type CastAction = { "action": "pause" } | { "action": "resume" } | { "action": "seek", position: number, } | { "action": "stop" } | { "action": "volume", level: number, };

export type StreamedFile = { index: number, path: string, size: number,
/**
 * The path of `http::url`, for a page on the engine's own origin.
 */
url: string,
/**
 * Where the file starts in the torrent, in bytes.
 */
offset: number, };

export type PlayInfo = { id: string, name: string, job: Job, files: Array<TorrentFile>, total_size: number, video: StreamedFile, subtitles: Array<StreamedFile>, };

export type Readiness = "ready" | "fetch" | "missing";

export type VideoTrack = { stream: number, codec: string,
/**
 * The RFC 6381 codec string. `None` when MP4 cannot carry the codec.
 */
mime: string | null, width: number, height: number, bit_depth: number, hdr: boolean, fps: number | null, };

export type AudioTrack = { stream: number, codec: string, channels: number, language: string | null, title: string | null, default: boolean, };

export type SubtitleTrack = { stream: number, codec: string, language: string | null, title: string | null, default: boolean, forced: boolean,
/**
 * False for picture subtitles, which cannot become WebVTT.
 */
text: boolean,
/**
 * How many lines it has, when the file says. Matroska says at its end.
 */
lines: number | null, };

export type Chapter = {
/**
 * Seconds.
 */
start: number, end: number, title: string | null, };

export type MediaInfo = {
/**
 * Seconds.
 */
duration: number | null, container: string, video: VideoTrack | null, audio: Array<AudioTrack>, subtitles: Array<SubtitleTrack>,
/**
 * A type for `canPlayType`, when browsers read the file's container.
 */
direct: string | null,
/**
 * Whether the engine can convert the file as it plays.
 */
ffmpeg: Readiness,
/**
 * The file's own chapters, in order.
 */
chapters: Array<Chapter>, };

export type OnlineTitle = { name: string, year: number | null, season: number | null, episode: number | null, };

export type OnlineSubtitle = { id: string, language: string, name: string | null, exact: boolean, source: string, };

export type OnlineSubtitles = {
/**
 * What the names in the torrent say the video is.
 */
title: OnlineTitle | null, subtitles: Array<OnlineSubtitle>,
/**
 * The search had the file's hash. Until it does, asking again once both ends of the file have
 * downloaded can find subtitles timed for this exact file.
 */
hashed: boolean, };

export type Segment = { start: number, end: number, };

export type Segments = { recap: Segment | null, intro: Segment | null, credits: Segment | null, };

export type SubtitleSyncState = "synced" | "nearby" | "listening" | "waiting" | "unsure" | "nomatch" | "unreadable";

export type SubtitlePart = { from: number, to: number, shift: number, speed: number, };

export type SubtitleSync = {
/**
 * What is happening at the viewer's place. `parts` apply in every state.
 */
state: SubtitleSyncState,
/**
 * Stretches around the viewer whose timing is sure, in order. When nearby, the closest comes once more at
 * the end, stretched to the viewer's place.
 */
parts: Array<SubtitlePart>,
/**
 * The unbroken stretch heard around the viewer, in video seconds. Both are the viewer's place when nothing was
 * heard there.
 */
heard_from: number, heard_to: number,
/**
 * Asking again at once can tell more.
 */
more: boolean,
/**
 * Whether the timing keeps changing, so that `parts` hold only inside their own range. Null when too little was
 * heard to tell.
 */
drifts: boolean | null, };

export type BetterSubtitle = {
/**
 * Its ID, or null when none of them is known to fit.
 */
subtitle: string | null, };

export type SubtitleSyncCorrection = "undo" | "reset" | "shift";

export type SubtitleSyncCorrected = { how: SubtitleSyncCorrection, };

export type FilePieces = { pieces: string,
/**
 * Bytes of the file in pieces that passed their hash check.
 */
verified: number, };

export type Version = { version: string,
/**
 * What the update board says, if anything.
 */
notice: string | null, };

export type SearchMessage = { "type": "update", result: SearchResult, pending: Array<string>, } | { "type": "done", result: SearchResult, } | { "type": "error", error: Error, };

export type FfmpegMessage = { "type": "progress", done: number, size: number, } | { "type": "ready" } | { "type": "error", error: Error, };

export type TitleSearch = { titles: Array<TitleCard>,
/**
 * Title lookups are off in config.yaml.
 */
offline?: boolean, };

export type Viewer = {
/**
 * The screen in device pixels.
 */
width: number, height: number,
/**
 * Device pixels to a CSS pixel.
 */
scale: number, playback: Playback,
/**
 * How the browser decodes each codec, from its `mediaCapabilities`.
 */
decoders?: Decoders, };

export type Why = "picked" | "stalled";

export type PlayTitle = {
/**
 * `tt0063350`, `tt0903747:3:5`, or a series for its next episode.
 */
video: string,
/**
 * The screen that pressed play and what its browser decodes.
 */
viewer?: Viewer,
/**
 * What the browser decodes, from a tab opened before browsers reported their screen.
 */
playback?: Playback,
/**
 * Play only this release.
 */
source?: string,
/**
 * The download that stalled.
 */
replace?: string,
/**
 * The download the person switches away from to `source`, which stops once the new one plays.
 */
leaving?: string,
/**
 * What made the web app ask, when the rest does not say it.
 */
why?: Why,
/**
 * The incognito session that plays it, whose end deletes a download this starts.
 */
incognito?: string, };

export type PlayingLine = { "type": "playing", video: string, release: Release, play: PlayInfo, resume_at: number | null,
/**
 * The languages its audio should be in, best first. Empty when they are not known.
 */
hears: Array<string>, };

export type Position = { video: string,
/**
 * Seconds.
 */
position: number, duration: number | null, release: string | null,
/**
 * A word the tab made up for the video it plays. A tab that sends none is one tab.
 */
tab: string,
/**
 * The tab started or resumed the video since its last save, so it keeps the place.
 */
starts: boolean, playing: boolean, };

export type NextState = "fetching" | "ready" | "none";

export type UpNext = { video: string, state: NextState,
/**
 * Bytes a second, while fetching.
 */
rate: number, };

export type Saved = { watched: Watched,
/**
 * False while another screen keeps the place.
 */
kept: boolean,
/**
 * The episode that plays next, once this one nears its end.
 */
next: UpNext | null, };

export type Beat = { ref: string,
/**
 * Seconds.
 */
position: number, playing: boolean,
/**
 * A word the tab made up for the video it plays.
 */
tab: string,
/**
 * The incognito session that plays it, whose time counts with no title.
 */
incognito?: string, };

export type Forget = { video: string,
/**
 * Forget every episode of the video's series.
 */
series?: boolean, };

export type Role = "admin" | "viewer";

export type User = { id: string, name: string, role: Role,
/**
 * An admin set the password, so the person chooses their own before anything else.
 */
must_change: boolean,
/**
 * Their place in the order people were added, from 0, which picks their colour.
 */
color: number, };

export type Features = { cast: boolean,
/**
 * Seconds a play goes on trying sources.
 */
play_wait: number,
/**
 * Seconds a video may freeze in all before the player looks for another source.
 */
freeze_wait: number, };

export type Me = { user: User, features: Features, };

export type SignIn = { username: string, password: string,
/**
 * "Keep me signed in on this device": the cookie lasts 400 days, and the session does not
 * end after 12 hours idle.
 */
remember: boolean,
/**
 * The Cloudflare Turnstile token, which a sign-in from the network needs when the engine has
 * Turnstile keys.
 */
turnstile?: string, };

export type NewPassword = { current: string, new: string, };

export type Person = { id: string, name: string, role: Role, added_at: number,
/**
 * The last request from any of their sessions.
 */
seen_at: number | null,
/**
 * Sessions still open.
 */
sessions: number,
/**
 * The IP addresses their open sessions last came from.
 */
ips: number,
/**
 * Films and episodes they have a place in.
 */
in_history: number,
/**
 * The bytes of the plays they started.
 */
space: number, };

export type Reach = { address: string,
/**
 * A QR code of `address`, as an SVG document.
 */
qr_svg: string, };

export type People = { users: Array<Person>,
/**
 * `plays.max` in config.yaml, which everyone's plays share, or `None` for none.
 */
max: number | null,
/**
 * Where another phone or computer signs in, unless this machine has no address to give.
 */
reach: Reach | null, };

export type AddPerson = { name: string,
/**
 * A temporary password, which the person replaces at their first sign-in, unless this is the
 * first account.
 */
password: string, role: Role, };

export type RemovePerson = { name: string, };

export type ResetPassword = { name: string, password: string, };

export type SetRole = { name: string, role: Role, };

export type Rename = { name: string, to: string, };

export type OpenSession = { id: string,
/**
 * Whose it is.
 */
person: string,
/**
 * The address of its last request.
 */
ip: string | null,
/**
 * Where `ip` is.
 */
network: Network | null,
/**
 * The screen it signed in on, such as `Firefox on Linux`, from its User-Agent.
 */
browser: string | null,
/**
 * When it signed in.
 */
added_at: number,
/**
 * Its last request, to the minute.
 */
seen_at: number,
/**
 * It is the session of the browser that asks.
 */
this_browser: boolean, };

export type Network = "Home" | "Tailscale" | "Outside";

export type OpenSessions = { sessions: Array<OpenSession>, };

export type EndSession = { session: string, };

export type SignOut = { name: string, };

export type Ended = {
/**
 * The browser that asked was signed out with them, so it goes to the sign-in page.
 */
this_browser: boolean, };

export type Kinds = { title: number, link: number, incognito: number, };

export type Bucket = {
/**
 * Unix seconds at its first local midnight.
 */
start: number, hours: Kinds,
/**
 * With `person`: everyone's hours, theirs included.
 */
everyone?: number, };

export type Busiest = {
/**
 * 0 is Monday.
 */
weekday: number,
/**
 * The first of the 2 hours, from 0 at midnight. At 23 the second is the next day's first.
 */
hour: number, };

export type TopKind = "film" | "series" | "link";

export type TopTitle = {
/**
 * From the catalog, with the year, or its IMDb ID when the catalog has none. A link play's
 * download's name, or its infohash once the download is gone.
 */
name: string, kind: TopKind,
/**
 * The series' episodes watched.
 */
episodes: number, people: number, hours: number, };

export type WatchTime = { "tracking": "off" } | { "tracking": "on",
/**
 * Each day of 7 or 30 days, week of 13 weeks, or month of 12 months, oldest first.
 */
buckets: Array<Bucket>,
/**
 * The whole range's.
 */
kinds: Kinds,
/**
 * Percent more or less than in as long a time before the range, unless that has no watch
 * time.
 */
change?: number,
/**
 * Hours a day, over the days of the range so far.
 */
per_day: number,
/**
 * Hours in each hour of each weekday from midnight, Monday first.
 */
heat: Array<Array<number>>,
/**
 * The 2 hours in a row with the most watch time, unless there is none.
 */
busiest?: Busiest,
/**
 * The films, series and link plays watched most, most first.
 */
titles: Array<TopTitle>,
/**
 * Films, episodes and link plays watched in the range, each counted once a person.
 */
started: number,
/**
 * Films and episodes last left in the credits in the range, each counted once a person.
 */
finished: number,
/**
 * Everyone who watched in the range, whoever `person` is.
 */
watching: number,
/**
 * With `person`: their percent of everyone's time.
 */
share?: number, };

export type Share = { user: string, name: string, bytes: number, };

export type Storage = {
/**
 * Bytes the plays in the plays folder take up.
 */
used: number,
/**
 * `plays.max` in config.yaml, or `None` for none.
 */
max: number | null,
/**
 * What more plays fit: the room left under `max` and on the disk past its reserve, unless
 * there is no `max` and the disk does not answer.
 */
free: number | null, folder: string,
/**
 * Everyone in the order they were added, each with the bytes of the plays they started.
 */
by_user: Array<Share>,
/**
 * The bytes of plays started in incognito, which count for no one.
 */
incognito: number,
/**
 * The plays no one has started, streamed or resumed in `UNPLAYED_AFTER`.
 */
unplayed: { bytes: number, count: number, },
/**
 * Who played each download no one plays in incognito, by user ID, the one who started it first.
 */
played_by: Record<string, Array<string>>, };

export type ActivityKind = "play" | "download" | "library" | "sign_in" | "account";

export type ActivityRow = {
/**
 * Unix seconds.
 */
at: number,
/**
 * Whose.
 */
name: string, kind: ActivityKind, what: string,
/**
 * The screen, where the row records one.
 */
where: string | null, };

export type ActivityPerson = { name: string,
/**
 * Hours watched in the range.
 */
hours: number,
/**
 * Films and episodes last left in their credits in the range.
 */
finished: number,
/**
 * Hours watched each of the last 14 days, oldest first, today last.
 */
days: Array<number>,
/**
 * Hours watched yesterday up to this time of day.
 */
yesterday_so_far: number,
/**
 * The screens their open sessions are on, A to Z.
 */
screens: Array<string>,
/**
 * Unix seconds of their newest row.
 */
last: number, };

export type Activity = {
/**
 * False with `telemetry.watch_time: false` in config.yaml, which leaves every `hours` at 0.
 */
watch_time: boolean,
/**
 * Everyone, in the order they were added.
 */
people: Array<ActivityPerson>,
/**
 * With no `person`, each person's latest, newest first. With one, what they did in the range,
 * newest first, from `before`.
 */
rows: Array<ActivityRow>,
/**
 * One person did more before the last row: ask again with `before` its `at`.
 */
more: boolean, };

export type CastStart = {
/**
 * A TV's ID. Without it, the only TV on the network.
 */
tv?: string,
/**
 * A film or an episode to play, or with `ref`, the one the torrent holds.
 */
video?: string,
/**
 * For a film or an episode, the one release to try.
 */
source?: string,
/**
 * A download or search result ID, an infohash, a magnet link, or the URL of a .torrent file.
 */
ref?: string, file?: number, subtitle?: number, start_at?: number, };

export type Branding = { name: string | null, favicon: string | null, icon: string | null, };

export type LiveState = "playing" | "buffering" | "paused";

export type PlayedTitle = { title: string | null, name: string, detail: string | null, };

export type LiveStream = { id: string,
/**
 * Null in incognito, and so are `what` and `screen`.
 */
person: string | null, what: PlayedTitle | null, state: LiveState,
/**
 * When it entered `state`.
 */
since: number, position: number,
/**
 * Null until the player knows.
 */
duration: number | null, screen: string | null, };

export type LiveStreams = { streams: Array<LiveStream>, };

export type WrongPasswords = { id: string, person: string, count: number, first: number, last: number,
/**
 * The address most of them came from.
 */
from: string | null,
/**
 * They came from more than one address.
 */
several: boolean,
/**
 * One of these addresses signed in as this person afterwards.
 */
got_in: boolean, };

export type Alerts = { wrong_passwords: Array<WrongPasswords>, };

export type DismissAlert = { id: string, };

export type WatchReport = { "tracking": "off" } | { "tracking": "on",
/**
 * Hours for 24h, days for 7d and 30d, weeks for 90d. Oldest first, zeros included.
 */
buckets: Array<{ start: number, hours: number, }>, hours: number,
/**
 * Percent against the same span before it, or null when that span has none.
 */
change: number | null,
/**
 * Hours since local midnight, whatever the range.
 */
today: number, top: Array<{ title: string | null, kind: "film" | "series", name: string, hours: number, people: number, }>, };

export type FailedWhy = "no_source" | "no_peers" | "disk_full" | "network" | "other";

export type PlayEnd = { "how": "finished" } | { "how": "stopped" } | { "how": "failed", why: FailedWhy, };

export type PlayRow = { id: string, person: string, what: PlayedTitle, screen: string | null, started_at: number, watched: number, position: number, duration: number | null,
/**
 * How many times it stopped to buffer after it started.
 */
stalls: number, end: PlayEnd, };

export type PlayPage = { plays: Array<PlayRow>,
/**
 * Pass back as `cursor` for the next page. Null at the end. Opaque.
 */
next: string | null, totals: { plays: number, people: number, days: Array<{ start: number, plays: number, }>, } | null, };

export type DeletePlay = {
/**
 * The `id` of a `PlayRow`.
 */
id: string, };

export type PlayBeat = {
/**
 * A `VideoRef` such as `tt11280740:2:5`, or the infohash of a link play.
 */
video: string,
/**
 * A word the tab made up for the video it plays.
 */
tab: string, state: LiveState | "closed", position: number, duration: number | null,
/**
 * The incognito session that plays it.
 */
incognito: string | null, };

export type CastSwitch = {
/**
 * A TV's ID. Without it, the only cast playing.
 */
tv?: string,
/**
 * The source of the film or episode to play in place of the one that plays. Without it, a
 * switch under way is given up.
 */
source?: string, };

/** Hex digits every screen shows of an ID. */
export const SHORT_ID = 6;

/** Equal runs of a torrent's pieces in `Progress.piece_map`. */
export const SLICES = 64;

/** Equal runs of a file's bytes in `GET /api/pieces`. */
export const PIECE_RUNS = 200;

/** Results `POST /api/search` answers when it names no limit. */
export const SEARCH_LIMIT = 50;

/** Seconds of video one thumbnail stands for. */
export const THUMBNAIL_EVERY = 10;

/** Bytes a thumbnail needs on disk each side of its frame. */
export const THUMBNAIL_MARGIN_BYTES = 8388608;

/** The share of a large file a thumbnail needs on disk each side of its frame. */
export const THUMBNAIL_MARGIN_SHARE = 0.02;

/** The share of a video at its end that counts as credits. */
export const FINISHED_SHARE = 0.03;

/** Seconds at the end of a video that count as credits. */
export const FINISHED_WITHIN = 20;

/** Seconds at the start of a video too few to keep a place at. */
export const WORTH_SAVING = 5;

/** How often a player saves where it is. */
export const SAVE_EVERY_MS = 5000;

