// The engine's HTTP API, served on the same origin as this app (http://127.0.0.1:47919 by default,
// or the address of the computer running it on the home network for a phone or TV).
//
// Every JSON type comes from wire.ts, which `cargo test` writes from the Rust types that make the JSON.
// A failed request answers with a 4xx or 5xx status and `{ "error": ApiError }`. A viewer gets 403
// `admin_only` from each route marked admin only.
//
//   POST /api/search      { q, category?, limit?, fresh? }   NDJSON stream of SearchMessage
//   POST /api/play        { ref, file?, unlisted?, incognito? }  PlayInfo
//   GET  /api/media?id=&file=&ends=                     MediaInfo
//   GET  /api/stream/{id}/{file}/{video}/{play}/index.m3u8?t=&audio=  HLS playlist, see hlsUrl
//   GET  /api/stream/{id}/{file}/{audio}-{video}/{play}/init.mp4 | {n}.m4s  its segments
//   POST /api/player/report  { play, message }          204, a line in the engine's log, 20 a minute per play, see reportPlayer
//   GET  /api/subtitles?id=&file=[&stream=&t=]          WebVTT, see subtitleUrl
//   GET  /api/subtitles/online?id=&file=                 OnlineSubtitles
//   GET  /api/subtitles/online/fetch?id=&file=&subtitle= WebVTT, see onlineSubtitleUrl
//   GET  /api/thumbnail?id=&file=&t=                    JPEG, see thumbnailUrl
//   POST /api/ffmpeg      {}                            NDJSON stream of FfmpegMessage
//   GET  /api/pieces?id=&file=                          FilePieces
//   GET  /api/events                                    server-sent events, each `data:` a JobEvent, a viewer's of only the downloads they played, and no one's of another person's incognito downloads
//   GET  /api/jobs                                      { jobs: Job[] }, as /api/events names them
//   POST /api/files       { ref }                       FilesReply
//   POST /api/get         { ref, unlisted?, incognito? }  { job: Job }, a play no one watches yet, admin only
//   POST /api/incognito/end  { session }                { changes: Change[] }, deletes what the session downloaded
//   POST /api/pause | /api/resume  { refs }               { changes: Change[] }, admin only
//   POST /api/remove      { refs, delete? }              { changes: Change[] }, admin only
//   GET  /api/storage                                   Storage, the plays folder and who played each download, admin only
//   GET  /{id}/{file index}/{name}                      the file's bytes, with Range support
//
// Films and series, by IMDb ID. Where each person stopped and what they saved are theirs alone:
//
//   GET  /api/titles?q=                                    TitleSearch
//   GET  /api/titles/by?name=&not=                         TitleSearch
//   GET  /api/title?id=                                    TitlePage
//   GET  /api/title/art?id=&kind=[&season=&episode=]       an image, see artUrl
//   GET  /api/segments?video=                              Segments, from IntroDB, each null where it knows none
//   GET  /api/title/sources?video=[&width=&height=&scale=&playback=]   NDJSON stream of SearchMessage
//   POST /api/title/play     PlayTitle                     NDJSON stream of PlayMessage
//   POST /api/watched        Position                      Saved
//   POST /api/played         Beat                          {}, counts the watch time of a link play or of any play in incognito, and keeps no position
//   POST /api/playing        PlayBeat                      {}, a web player's live state, position and close, for the admin's live view
//   POST /api/watched/forget Forget                        {}
//   POST /api/library        { title, saved }              { saved: boolean }
//   GET  /api/home                                         Home
//   POST /api/history/clear  {}                            {}, forgets what the person watched and the downloads they joined
//
// Accounts. A browser that is not signed in gets 401 from every route, and the engine's own
// /login?next= page for every page:
//
//   GET  /api/me                                           Me
//   POST /api/login            SignIn                      { user: User }, or 403 `captcha_failed` from the network when the engine has Turnstile keys and Cloudflare does not pass `turnstile`
//   POST /api/setup            SignIn                      { user: User }, only from the computer running torrential while it has no account
//   POST /api/logout           {}                          {}
//   POST /api/password         NewPassword                 {}, and ends the person's other sessions
//
// The people with an account, for the admin page and `torrential users`, admin only. Usernames match in any case:
//
//   GET  /api/admin/users                                  People, with where another device signs in
//   POST /api/admin/users/add       AddPerson              People, the first an admin's, the rest with a password to change at sign-in
//   POST /api/admin/users/password  ResetPassword          People, with a password to change at sign-in and their sessions ended
//   POST /api/admin/users/remove    RemovePerson           People, unless it is the only admin; their downloads become the oldest admin's
//   POST /api/admin/users/role      SetRole                People, unless it leaves no admin, and their sessions ended
//   POST /api/admin/users/rename    Rename                 People
//   POST /api/admin/users/sign-out  SignOut                Ended, with every session of theirs ended
//   GET  /api/admin/sessions?person=                       OpenSessions, the open sessions, last seen first, everyone's or one person's
//   POST /api/admin/sessions/end    EndSession             Ended, with that session ended
//   GET  /api/admin/live                                  LiveStreams, every live stream, troubled first and then latest started
//   GET  /api/admin/alerts                                Alerts, the wrong-password alerts that need a look
//   POST /api/admin/alerts/dismiss  DismissAlert           Alerts, with that alert hidden
//   GET  /api/admin/watching?range=24h|7d|30d|90d&offset=  WatchReport, hours, days or weeks `offset` minutes east of UTC
//   GET  /api/admin/plays?range=&offset=&q=&limit=&cursor= PlayPage, newest first
//   POST /api/admin/plays/delete    DeletePlay             {}, with that entry of the play log deleted
//
// The engine:
//
//   GET  /api/version                                      Version
//   GET  /api/branding                                     Branding
//
// Play on TV. A phone may cast and work the remote too:
//
//   GET  /api/tvs                                          TvList, as known now
//   POST /api/tvs              { fresh? }                  TvList, after a search of the home network
//   POST /api/cast             CastStart                   { cast: Cast }, at once
//   POST /api/cast/switch      { tv?, source? }             { cast: Cast }, at once
//   POST /api/cast/control     { tv?, ...CastAction }       { cast: Cast }

import type {
  AddPerson,
  Alerts,
  AttemptEvent,
  AudioTrack,
  Beat,
  BetterSubtitle,
  Branding,
  Cast,
  CastAction,
  CastStart,
  CastState,
  CatalogItem,
  CatalogPage,
  CatalogSort,
  CatalogType,
  Category,
  Change,
  Chapter,
  Check,
  Codec,
  Container,
  Continue,
  Country,
  DeletePlay,
  DismissAlert,
  EpisodeInfo,
  Error,
  Ended,
  EndSession,
  ErrorCode,
  Event,
  ExploreOptions,
  FailedWhy,
  FfmpegMessage,
  Features,
  FilePieces,
  FilesReply,
  Flag,
  Forget,
  Home,
  HomeRail,
  HomeTrending,
  Job,
  Kind,
  LiveState,
  LiveStream,
  LiveStreams,
  MediaInfo,
  Me,
  NewPassword,
  Next,
  NextState,
  OnlineSubtitle,
  OnlineSubtitles,
  OnlineTitle,
  OpenSessions,
  Decoders,
  Decoding,
  People,
  Person,
  PlayBeat,
  PlayEnd,
  PlayInfo,
  PlayPage,
  PlayRow,
  Playback,
  PlayedTitle,
  PlayingLine,
  PlayTitle,
  Position,
  Progress,
  Quality,
  Release,
  RemovePerson,
  Rename,
  ResetPassword,
  Resolution,
  Role,
  Saved,
  SearchMessage as EngineSearchMessage,
  SearchResult,
  Season,
  Segment,
  Segments,
  SetRole,
  SignIn,
  SignOut,
  Skip,
  SourceReport,
  Storage,
  StreamedFile,
  SubtitleSync,
  SubtitleSyncCorrected,
  SubtitleSyncCorrection,
  SubtitleTrack,
  Swarm,
  TitleCard,
  TitlePage,
  TitleSearch,
  TorrentFile,
  Tv,
  TvList,
  UpNext,
  User,
  Version,
  VideoTrack,
  Viewer,
  Watched,
  WatchReport,
  WrongPasswords,
} from "./wire";
import { THUMBNAIL_EVERY } from "./wire";
import type { ExploreFilter } from "./explore/query";
import { exploreSearch } from "./explore/query";
import type { AnalyticsRange } from "./admin/analytics/ranges";
import { incognitoSession } from "./lib/incognito";
import { isLinkMode } from "./lib/linkMode";

export type {
  Alerts,
  AudioTrack,
  Cast,
  CastAction,
  CastStart,
  CastState,
  CatalogItem,
  CatalogPage,
  CatalogSort,
  CatalogType,
  Category,
  Change,
  Chapter,
  Check,
  Codec,
  Container,
  Continue,
  Country,
  DismissAlert,
  EpisodeInfo,
  ErrorCode,
  ExploreOptions,
  FailedWhy,
  FfmpegMessage,
  Features,
  FilePieces,
  FilesReply,
  Flag,
  Home,
  HomeRail,
  HomeTrending,
  Job,
  Kind,
  LiveState,
  LiveStream,
  LiveStreams,
  MediaInfo,
  Me,
  NewPassword,
  Next,
  NextState,
  OnlineSubtitle,
  OnlineSubtitles,
  OnlineTitle,
  Decoders,
  Decoding,
  People,
  Person,
  PlayBeat,
  PlayEnd,
  PlayInfo,
  PlayPage,
  PlayRow,
  Playback,
  PlayedTitle,
  PlayTitle,
  Progress,
  Quality,
  Release,
  Resolution,
  Role,
  SearchResult,
  Season,
  Segment,
  Segments,
  SignIn,
  Skip,
  SourceReport,
  Storage,
  StreamedFile,
  SubtitleSync,
  SubtitleTrack,
  Swarm,
  TitleCard,
  TitlePage,
  TitleSearch,
  TorrentFile,
  Tv,
  TvList,
  UpNext,
  User,
  Version,
  VideoTrack,
  Viewer,
  Watched,
  WatchReport,
  WrongPasswords,
};

/** A failed request's error: the engine's, or one this app names when the engine cannot answer. */
export type ApiError = Omit<Error, "code"> & { code: ErrorCode | AppErrorCode };

/** The engine did not answer, or a proxy in front of it answered for it. */
export const ENGINE_UNREACHABLE = "engine_unreachable";
/** The video stream from the engine broke off. */
export const STREAM_FAILED = "stream_failed";
/** The video stream ended before the end of the file. */
export const STREAM_ENDED_EARLY = "stream_ended_early";

/** The code of a media element's error: 3 is a decode failure, 4 a file the browser cannot play. */
export function mediaErrorCode(code: number): `media_error_${number}` {
  return `media_error_${code}`;
}

/** The codes this app gives what fails in the browser, beside the engine's. */
type AppErrorCode =
  typeof ENGINE_UNREACHABLE | typeof STREAM_FAILED | typeof STREAM_ENDED_EARLY | `media_error_${number}`;

/** One line of the /api/search stream. `update` repeats with the results so far as each source answers. */
export type SearchMessage = Exclude<EngineSearchMessage, { type: "error" }> | { type: "error"; error: ApiError };

export type JobState = Job["state"];

/** The events of GET /api/events. */
export type JobEvent = Exclude<Event, { event: "search_update" }>;

/** One line of the /api/title/play stream. The last is `playing` or `failed`. */
export type PlayMessage = Exclude<AttemptEvent, { type: "playing" }> | PlayingLine;

/** What of a title a release holds: `film`, `s3e5`, `s3`, `s1-5`, or `complete`. */
export type Span = string;

export class EngineError extends Error {
  constructor(
    readonly error: ApiError,
    readonly status: number,
  ) {
    super(error.message);
  }
}

const UNREACHABLE: ApiError = {
  code: ENGINE_UNREACHABLE,
  message: "Cannot reach the torrential engine.",
  hint: "Run torrential web in a terminal to start it, then try again.",
};

/** The engine's error for anything a request threw, including a network failure when the engine is not running. */
export function asApiError(thrown: unknown): ApiError {
  return thrown instanceof EngineError ? thrown.error : UNREACHABLE;
}

/** The engine's sign-in page, which comes back to `next`, a same-origin path, afterwards. */
export function signInPath(next: string): string {
  return `/login?next=${encodeURIComponent(next)}`;
}

/** A browser whose session ended, or that never signed in, goes to sign in and then comes back here. */
function leaveIfSignedOut(response: Response): void {
  if (response.status === 401) location.assign(signInPath(location.pathname + location.search));
}

/**
 * The error a failed response carries. The engine names every failure, so a server error without a
 * name is a proxy in front of an engine that is not running.
 */
export async function errorOf(response: Response): Promise<ApiError> {
  leaveIfSignedOut(response);
  const body = (await response.json().catch(() => null)) as { error?: ApiError } | null;
  const unnamed: ApiError =
    response.status >= 500 ? UNREACHABLE : { code: "internal", message: `the engine answered ${response.status}` };
  return body?.error ?? unnamed;
}

/** Fetches a response with a body, or throws the error the engine answered with. */
async function answered(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, init);
  if (!response.ok || !response.body) throw new EngineError(await errorOf(response), response.status);
  return response;
}

/** The JSON a request answers. A body that stops arriving, as when its request is aborted, rejects instead of answering null. */
export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  return (await answered(path, init)).json() as Promise<T>;
}

/** The JSON values of an NDJSON body, one per line, as they arrive. */
async function* lines<T>(response: Response): AsyncGenerator<T> {
  const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader();
  let rest = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      rest += value;
      for (let end = rest.indexOf("\n"); end !== -1; end = rest.indexOf("\n")) {
        const line = rest.slice(0, end).trim();
        rest = rest.slice(end + 1);
        if (line) yield JSON.parse(line) as T;
      }
    }
  } finally {
    // A reader that stops early hangs up, so the engine stops what the stream was for.
    void reader.cancel().catch(() => {});
  }
}

/** A search stream. A failed request becomes its `error` message. */
async function* searchMessages(path: string, init: RequestInit): AsyncGenerator<SearchMessage> {
  const response = await fetch(path, init);
  if (!response.ok || !response.body) {
    yield { type: "error", error: await errorOf(response) };
    return;
  }
  yield* lines<SearchMessage>(response);
}

function post<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
  return request<T>(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
}

/** Yields the results so far each time a source answers. The last message is `done` or `error`. */
export async function* search(
  query: string,
  options: { category?: Category; limit?: number; fresh?: boolean; signal?: AbortSignal } = {},
): AsyncGenerator<SearchMessage> {
  const { signal, ...rest } = options;
  const body = JSON.stringify({ q: query, ...rest });
  yield* searchMessages("/api/search", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body,
    signal,
  });
}

/** What keeps a download started now from the Downloads page: link mode, or this browser's incognito session, whose end deletes it. */
function hidden(): { unlisted: boolean; incognito?: string } {
  return { unlisted: isLinkMode(), incognito: incognitoSession() ?? undefined };
}

/**
 * Starts or joins the download of `ref` (a Release or Job ID, magnet link, infohash, or .torrent URL)
 * and fetches one video first. Without `file`, the engine picks the main video. Waits for the file
 * list, up to a minute for a magnet.
 */
export function play(ref: string, file?: number, signal?: AbortSignal): Promise<PlayInfo> {
  return post("/api/play", { ref, file, ...hidden() }, signal);
}

export function media(id: string, file: number, signal?: AbortSignal): Promise<MediaInfo> {
  return request<MediaInfo>(`/api/media?id=${id}&file=${file}`, { signal });
}

/** `media`, with what the end of the file adds once that is on disk. */
export function mediaWithEnds(id: string, file: number, signal?: AbortSignal): Promise<MediaInfo> {
  return request<MediaInfo>(`/api/media?id=${id}&file=${file}&ends=1`, { signal });
}

/** Has the engine fetch ffmpeg, saying how far the download is. The fetch carries on when this stops. */
export async function* fetchFfmpeg(signal?: AbortSignal): AsyncGenerator<FfmpegMessage> {
  const init = { method: "POST", headers: { "content-type": "application/json" }, body: "{}", signal };
  const response = await answered("/api/ffmpeg", init);
  yield* lines<FfmpegMessage>(response);
}

/**
 * The HLS multivariant playlist of `file`, which starts players at `t` seconds. It lists the picture
 * and every audio track as renditions; `audio`, a stream index, is the one a player picks, or the
 * file's own choice when undefined. `play` names this play, so the engine keeps its segments for it.
 * `video` copies the picture or encodes it as H.264.
 */
export function hlsUrl(
  id: string,
  file: number,
  options: { play: string; t: number; audio?: number; video: "copy" | "h264" },
): string {
  const params = new URLSearchParams({ t: options.t.toFixed(3) });
  if (options.audio !== undefined) params.set("audio", String(options.audio));
  return `/api/stream/${id}/${file}/${options.video}/${options.play}/index.m3u8?${params}`;
}

/**
 * WebVTT, sent as cues are read. With `stream`, the subtitle track with that stream index inside video
 * `file`, from `t` seconds on. Without it, `file` is a subtitle file of the torrent, converted whole.
 */
export function subtitleUrl(id: string, file: number, embedded?: { stream: number; t: number }): string {
  const params = new URLSearchParams({ id, file: String(file) });
  if (embedded) {
    params.set("stream", String(embedded.stream));
    params.set("t", embedded.t.toFixed(3));
  }
  return `/api/subtitles?${params}`;
}

export function onlineSubtitles(id: string, file: number, signal?: AbortSignal): Promise<OnlineSubtitles> {
  return request<OnlineSubtitles>(`/api/subtitles/online?id=${id}&file=${file}`, { signal });
}

export type SyncSource = { online: string } | { track: number } | { stream: number };

/**
 * Where the lines of a subtitle belong near second `at` of video `file`,
 * by the speech in audio stream `audio`. `synced` says that a timing
 * was found for this subtitle before.
 */
export function subtitleSync(
  id: string,
  file: number,
  source: SyncSource,
  at: number,
  audio: number | null,
  synced: boolean,
  signal?: AbortSignal,
): Promise<SubtitleSync> {
  const params = new URLSearchParams({ id, file: String(file), at: at.toFixed(1) });
  if (audio !== null) params.set("audio", String(audio));
  if (synced) params.set("synced", "1");
  if ("online" in source) params.set("online", source.online);
  else if ("track" in source) params.set("track", String(source.track));
  else params.set("stream", String(source.stream));
  return request<SubtitleSync>(`/api/subtitles/sync?${params}`, { signal });
}

/** The first of the online subtitles `among` that fits the speech around second `at` with one steady timing, or null. */
export async function betterSubtitle(
  id: string,
  file: number,
  among: string[],
  at: number,
  audio: number | null,
  signal?: AbortSignal,
): Promise<string | null> {
  const params = new URLSearchParams({ id, file: String(file), at: at.toFixed(1), among: among.join(",") });
  if (audio !== null) params.set("audio", String(audio));
  return (await request<BetterSubtitle>(`/api/subtitles/sync/better?${params}`, { signal })).subtitle;
}

/** Counts a timing Auto sync found that the viewer did not keep. */
export function subtitleSyncCorrected(how: SubtitleSyncCorrection): Promise<void> {
  const init = {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ how } satisfies SubtitleSyncCorrected),
    keepalive: true,
  };
  return request<object>("/api/subtitles/sync/corrected", init).then(() => {});
}

/** Where a film's or an episode's recap, intro and credits are. */
export function segments(video: string, signal?: AbortSignal): Promise<Segments> {
  return request<Segments>(`/api/segments?${new URLSearchParams({ video })}`, { signal });
}

/** WebVTT of one OnlineSubtitle of video `file`, whole. */
export function onlineSubtitleUrl(id: string, file: number, subtitle: string): string {
  return `/api/subtitles/online/fetch?${new URLSearchParams({ id, file: String(file), subtitle })}`;
}

/**
 * A JPEG of the frame at the start of the `THUMBNAIL_EVERY` seconds that hold `t`, 240 pixels wide.
 * Ask only where the file has downloaded: the engine answers 404 rather than fetch pieces for a picture.
 */
export function thumbnailUrl(id: string, file: number, t: number): string {
  const at = Math.floor(t / THUMBNAIL_EVERY) * THUMBNAIL_EVERY;
  return `/api/thumbnail?${new URLSearchParams({ id, file: String(file), t: String(at) })}`;
}

export function pieces(id: string, file: number, signal?: AbortSignal): Promise<FilePieces> {
  return request<FilePieces>(`/api/pieces?id=${id}&file=${file}`, { signal });
}

export function jobs(signal?: AbortSignal): Promise<Job[]> {
  return request<{ jobs: Job[] }>("/api/jobs", { signal }).then((body) => body.jobs);
}

export function files(ref: string, signal?: AbortSignal): Promise<FilesReply> {
  return post("/api/files", { ref }, signal);
}

/**
 * Starts the download of every video in `ref` and their subtitles without playing them. It goes into the plays folder
 * as a play does, so it pauses once no one has watched it for a while and leaves when the folder is full.
 */
export function download(ref: string): Promise<Job> {
  return post<{ job: Job }>("/api/get", { ref, ...hidden() }).then((body) => body.job);
}

export function storage(signal?: AbortSignal): Promise<Storage> {
  return request<Storage>("/api/storage", { signal });
}

/** `remove` deletes the files too, wherever they are. */
export function change(action: "pause" | "resume" | "remove", refs: string[]): Promise<Change[]> {
  return post<{ changes: Change[] }>(`/api/${action}`, { refs, delete: action === "remove" }).then(
    (body) => body.changes,
  );
}

/**
 * Follows every download. The first event is a snapshot. `onConnection` hears when the stream to the
 * engine opens and when it is lost; the browser reconnects by itself. Returns a function that stops following.
 */
export function watchJobs(onEvent: (event: JobEvent) => void, onConnection?: (connected: boolean) => void): () => void {
  let source: EventSource | null = null;
  const open = () => {
    if (source) return;
    const stream = new EventSource("/api/events");
    source = stream;
    stream.onmessage = (message) => onEvent(JSON.parse(message.data) as JobEvent);
    stream.onopen = () => onConnection?.(true);
    stream.onerror = () => {
      onConnection?.(false);
      // The browser gives up on a stream the engine refused, which it does once the session ends.
      if (stream.readyState === EventSource.CLOSED) {
        if (source === stream) source = null;
        void fetch("/api/me").then(leaveIfSignedOut, () => {});
      }
    };
  };
  const close = () => {
    source?.close();
    source = null;
  };
  // A page kept for Back leaves the stream open unless it is closed as the page goes, holding a
  // connection of the engine's limit; open it again if the browser restores the page.
  const left = () => close();
  const returned = (event: PageTransitionEvent) => {
    if (event.persisted) open();
  };
  addEventListener("pagehide", left);
  addEventListener("pageshow", returned);
  open();
  return () => {
    removeEventListener("pagehide", left);
    removeEventListener("pageshow", returned);
    close();
  };
}

export function titles(query: string, signal?: AbortSignal): Promise<TitleSearch> {
  return request<TitleSearch>(`/api/titles?${new URLSearchParams({ q: query })}`, { signal });
}

/** The series credited to a person as creator or director, without the series whose ID is `not`. */
export function titlesBy(name: string, not: string, signal?: AbortSignal): Promise<TitleSearch> {
  return request<TitleSearch>(`/api/titles/by?${new URLSearchParams({ name, not })}`, { signal });
}

export function title(id: string, signal?: AbortSignal): Promise<TitlePage> {
  return request<TitlePage>(`/api/title?${new URLSearchParams({ id })}`, { signal });
}

/** A same-origin image URL. Answers 204, which fails to load, when the catalog has no such picture. */
export function artUrl(
  id: string,
  kind: "poster" | "background" | "logo" | "trailer" | { season: number; episode: number },
): string {
  const params =
    typeof kind === "string"
      ? new URLSearchParams({ id, kind })
      : new URLSearchParams({ id, kind: "thumbnail", season: String(kind.season), episode: String(kind.episode) });
  return `/api/title/art?${params}`;
}

/** The releases of one film or episode, ranked for playing in this browser, as each source answers. The last message is `done` or `error`. */
export async function* sources(
  video: string,
  viewer?: Promise<Viewer>,
  signal?: AbortSignal,
  tv?: string,
): AsyncGenerator<SearchMessage> {
  const params = new URLSearchParams({ video });
  if (tv) params.set("tv", tv);
  const measured = await viewer;
  if (measured) {
    const { decoders, ...screen } = measured;
    for (const [name, value] of Object.entries(screen)) params.set(name, String(value));
    if (decoders) for (const [codec, decoding] of Object.entries(decoders)) params.set(codec, decoding);
  }
  yield* searchMessages(`/api/title/sources?${params}`, { signal });
}

/**
 * Plays a film or an episode: the engine finds its sources and tries them in order, saying what it
 * does at each step. Throws an EngineError when the engine refuses the request before it starts.
 */
export async function* playTitle(request: PlayTitle, signal?: AbortSignal): AsyncGenerator<PlayMessage> {
  const body = JSON.stringify({ ...request, incognito: incognitoSession() ?? undefined });
  const init = { method: "POST", headers: { "content-type": "application/json" }, body, signal };
  const response = await answered("/api/title/play", init);
  yield* lines<PlayMessage>(response);
}

/**
 * Saves where a tab is. `kept` is false while another screen that started or resumed the video since keeps the place.
 * Kept alive past the page, since the player saves when the page hides.
 */
export function saveWatched(entry: Position): Promise<Saved> {
  const init = {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(entry),
    keepalive: true,
  };
  return request<Saved>("/api/watched", init);
}

/** A beat of a link play, or of any play in incognito, which counts watch time. */
export function played(beat: Omit<Beat, "incognito">): Promise<void> {
  const init = {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ ...beat, incognito: incognitoSession() ?? undefined }),
    keepalive: true,
  };
  return request<object>("/api/played", init).then(() => {});
}

/** A web player's live state, position and close, for the admin's live view. Kept alive past the page. */
export function playing(beat: Omit<PlayBeat, "incognito">): Promise<void> {
  const init = {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ ...beat, incognito: incognitoSession() }),
    keepalive: true,
  };
  return request<object>("/api/playing", init).then(() => {});
}

/**
 * Writes a line to the engine's log about the stream of `play`, as an error hls.js met. Sent even as
 * the page closes, never throws, and nothing waits on it: the log is for a person reading it later.
 */
export function reportPlayer(play: string, message: string): void {
  try {
    void fetch("/api/player/report", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ play, message }),
      keepalive: true,
    }).catch(() => {});
  } catch {
    // A browser that refuses the request, as with too many kept alive, loses the line.
  }
}

/** Forgets where a film or an episode stopped, so it plays from the beginning. With `series`, every episode of it. */
export function forgetWatched(video: string, series = false): Promise<void> {
  const forget: Forget = series ? { video, series } : { video };
  return post<object>("/api/watched/forget", forget).then(() => {});
}

export function setSaved(title: string, saved: boolean): Promise<boolean> {
  return post<{ saved: boolean }>("/api/library", { title, saved }).then((body) => body.saved);
}

export function home(signal?: AbortSignal): Promise<Home> {
  return request<Home>("/api/home", { signal });
}

export function trending(signal?: AbortSignal): Promise<HomeTrending> {
  return request<HomeTrending>("/api/home/trending", { signal });
}

export function exploreOptions(signal?: AbortSignal): Promise<ExploreOptions> {
  return request<ExploreOptions>("/api/explore/options", { signal });
}

export function explore(filter: ExploreFilter, cursor?: string | null, signal?: AbortSignal): Promise<CatalogPage> {
  const params = new URLSearchParams(exploreSearch(filter));
  if (cursor) params.set("cursor", cursor);
  const query = params.toString();
  return request<CatalogPage>(query ? `/api/explore?${query}` : "/api/explore", { signal });
}

export function clearHistory(): Promise<void> {
  return post<object>("/api/history/clear", {}).then(() => {});
}

export function me(): Promise<Me> {
  return request<Me>("/api/me");
}

/** Ends this person's other sessions. A wrong current password, or a new one that is too short or too common, is refused with a message to show. */
export function changePassword(current: string, chosen: string): Promise<void> {
  const body: NewPassword = { current, new: chosen };
  return post<object>("/api/password", body).then(() => {});
}

/** Keeps the password the admin set, so the web app stops asking for a new one. */
export function keepPassword(): Promise<void> {
  return post<object>("/api/password/keep", {}).then(() => {});
}

export function signOut(): Promise<void> {
  return post<object>("/api/logout", {}).then(() => {});
}

export function people(signal?: AbortSignal): Promise<People> {
  return request<People>("/api/admin/users", { signal });
}

/** The live streams of everyone, troubled first and then latest started. */
export function live(signal?: AbortSignal): Promise<LiveStreams> {
  return request<LiveStreams>("/api/admin/live", { signal });
}

/** The wrong-password alerts that need an admin's look. */
export function alerts(signal?: AbortSignal): Promise<Alerts> {
  return request<Alerts>("/api/admin/alerts", { signal });
}

/** Hides one alert, answering with what still needs a look. */
export function dismissAlert(id: string): Promise<Alerts> {
  const body: DismissAlert = { id };
  return post<Alerts>("/api/admin/alerts/dismiss", body);
}

/** Watch time in `range`, by this browser's hours, days or weeks. */
export function watching(range: AnalyticsRange, signal?: AbortSignal): Promise<WatchReport> {
  const query = new URLSearchParams({ range, offset: String(-new Date().getTimezoneOffset()) });
  return request<WatchReport>(`/api/admin/watching?${query}`, { signal });
}

/** Plays in `range`, newest first. `q` searches titles and people; `limit` is 25 unless given. */
export function plays(
  { range, q = "", limit, cursor }: { range: AnalyticsRange; q?: string; limit?: number; cursor?: string | null },
  signal?: AbortSignal,
): Promise<PlayPage> {
  const query = new URLSearchParams({ range, offset: String(-new Date().getTimezoneOffset()) });
  if (q) query.set("q", q);
  if (limit !== undefined) query.set("limit", String(limit));
  if (cursor) query.set("cursor", cursor);
  return request<PlayPage>(`/api/admin/plays?${query}`, { signal });
}

/** Deletes an entry of the play log: every play of that video by that person. */
export async function deletePlay(id: string): Promise<void> {
  const body: DeletePlay = { id };
  await post("/api/admin/plays/delete", body);
}

export function addPerson(person: AddPerson): Promise<People> {
  return post("/api/admin/users/add", person);
}

/** `password` is temporary: the person chooses their own at their next sign-in, and is signed out everywhere until then. */
export function resetPassword(name: string, password: string): Promise<People> {
  const body: ResetPassword = { name, password };
  return post("/api/admin/users/password", body);
}

export function removePerson(name: string): Promise<People> {
  const body: RemovePerson = { name };
  return post("/api/admin/users/remove", body);
}

/** Signs the person out everywhere. */
export function setRole(name: string, role: Role): Promise<People> {
  const body: SetRole = { name, role };
  return post("/api/admin/users/role", body);
}

export function rename(name: string, to: string): Promise<People> {
  const body: Rename = { name, to };
  return post("/api/admin/users/rename", body);
}

/** The sessions still open, the last seen first: `person`'s, or everyone's. */
export function sessions(person: string | null, signal?: AbortSignal): Promise<OpenSessions> {
  const query = person === null ? "" : `?${new URLSearchParams({ person })}`;
  return request<OpenSessions>(`/api/admin/sessions${query}`, { signal });
}

export function endSession(session: string): Promise<Ended> {
  const body: EndSession = { session };
  return post("/api/admin/sessions/end", body);
}

/** Ends every session of the person named `name`. */
export function signOutPerson(name: string): Promise<Ended> {
  const body: SignOut = { name };
  return post("/api/admin/users/sign-out", body);
}

export function branding(): Promise<Branding> {
  return request<Branding>("/api/branding");
}

export function version(signal?: AbortSignal): Promise<Version> {
  return request<Version>("/api/version", { signal });
}

export function tvs(signal?: AbortSignal): Promise<TvList> {
  return request<TvList>("/api/tvs", { signal });
}

/** Searches the home network for TVs, unless a search ran in the last 30 seconds and `fresh` is not set. */
export function findTvs(fresh = false): Promise<TvList> {
  return post("/api/tvs", { fresh });
}

export function startCast(start: CastStart): Promise<Cast> {
  return post<{ cast: Cast }>("/api/cast", start).then((body) => body.cast);
}

/** Plays another source of what a TV plays, from where it is. Without one, gives up a switch under way. */
export function switchCast(tv: string, source: string | null): Promise<Cast> {
  return post<{ cast: Cast }>("/api/cast/switch", { tv, source: source ?? undefined }).then((body) => body.cast);
}

export function controlCast(tv: string, action: CastAction): Promise<Cast> {
  return post<{ cast: Cast }>("/api/cast/control", { tv, ...action }).then((body) => body.cast);
}
