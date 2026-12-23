import { rate, twelveHour } from "../../lib/format";
import type { FailedWhy, LiveState, LiveStream, PlayRow, WrongPasswords } from "../../wire";
import { type AnalyticsRange, RANGES, type PlayKind } from "./ranges";

/** Every sentence the analytics page says. */

const APOSTROPHE = "’";

function plural(n: number, one: string, many: string): string {
  return `${n.toLocaleString("en")} ${n === 1 ? one : many}`;
}

export function people(n: number): string {
  return plural(n, "person", "people");
}

export function plays(n: number): string {
  return plural(n, "play", "plays");
}

export function screens(n: number): string {
  return plural(n, "screen", "screens");
}

export function streams(n: number): string {
  return plural(n, "stream", "streams");
}

export function downloads(n: number): string {
  return plural(n, "download", "downloads");
}

export function wrongPasswords(n: number): string {
  return plural(n, "wrong password", "wrong passwords");
}

export const TITLES = {
  analytics: "Analytics",
  people: "People",
  needsALook: "Needs a look",
  playingNow: "Playing now",
  watching: "Watching",
  mostWatched: "Most watched",
  whatWasPlayed: "What was played",
  signedIn: "Signed in",
  server: "Server",
} as const;

export const COLUMNS = {
  person: "Person",
  title: "Title",
  progress: "Progress",
  watched: "Watched",
  screen: "Screen",
  started: "Started",
  lastSeen: "Last seen",
  address: "Address",
  signOut: "Sign out",
  delete: "Delete",
} as const;

export const TABLES = {
  playingNow: "Playing now",
  allStreams: "All streams playing now",
  whatWasPlayed: "What was played",
  signedIn: "All signed in screens",
} as const;

export const ACTIONS = {
  seeMore: "See more",
  seeLess: "See less",
  refresh: "Refresh",
  dismiss: "Dismiss",
  delete: "Delete",
  tryAgain: "Try again",
  resetPassword: "Reset password",
  signOut: "Sign out",
  done: "Done",
} as const;

export const SEE_MORE_LIVE = "See more, everyone playing now";
export const SEE_MORE_PLAYED = "See more, everything that was played";
export const SEE_MORE_SCREENS = "See more, every signed in screen";
export const SEE_MORE_SERVER = "See more, server";
export const SEE_LESS_SERVER = "See less, server";

export const RANGE_LABEL = "Range";
export const PLAYS_RANGE_LABEL = "Range for plays";
export const PLAYS_FILTER_LABEL = "Filter plays";
export const STATE_FILTER_LABEL = "State";

export const SEARCH_LIVE = { label: "Find a person or title", placeholder: "Find a person or title" } as const;
export const SEARCH_PLAYS = { label: "Search plays", placeholder: "Search titles or people" } as const;
export const SEARCH_SCREENS = { label: "Find a person or screen", placeholder: "Find a person or screen" } as const;

/** A total duration in hours, as the Watching section writes it: `143 h 36 m`, `38 h`, `33 m`. */
export function hoursTime(hours: number): string {
  const minutes = Math.round(Math.max(0, hours) * 60);
  if (minutes < 60) return `${minutes} m`;
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return m === 0 ? `${h} h` : `${h} h ${m} m`;
}

/** A position or duration in seconds, as a player writes it: `46 min`, `1 h 42 m`, `3 h`. */
export function playTime(seconds: number): string {
  const minutes = Math.round(Math.max(0, seconds) / 60);
  if (minutes < 60) return `${minutes} min`;
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return m === 0 ? `${h} h` : `${h} h ${m} m`;
}

/** What a playing stream's Watched cell says: `19 min of 46 min`, or `24 min in` without a duration. */
export function watchedLine(position: number, duration: number | null): string {
  return duration === null ? `${playTime(position)} in` : `${playTime(position)} of ${playTime(duration)}`;
}

function sinceLine(seconds: number): string {
  const whole = Math.max(0, Math.round(seconds));
  if (whole < 60) return `${whole} s`;
  const minutes = Math.floor(whole / 60);
  const rest = whole % 60;
  if (minutes < 60) return rest === 0 ? `${minutes} min` : `${minutes} min ${rest} s`;
  return playTime(whole);
}

export function bufferingMark(since: number, now = Date.now() / 1000): string {
  return `Buffering ${sinceLine(Math.max(0, now - since))}`;
}

export const PAUSED_MARK = "Paused";

/** The label and tooltip of a stream's state mark, or null while it plays normally. */
export function stateMark(state: LiveState, since: number, now = Date.now() / 1000): string | null {
  if (state === "buffering") return bufferingMark(since, now);
  if (state === "paused") return PAUSED_MARK;
  return null;
}

export function watchingHeading(peopleWatching: number): string {
  if (peopleWatching === 0) return "No one is watching";
  if (peopleWatching === 1) return "1 person is watching";
  return `${people(peopleWatching)} are watching`;
}

export function liveLine(buffering: number, paused: number): string {
  const parts: string[] = [];
  if (buffering > 0) parts.push(`${buffering} buffering`);
  if (paused > 0) parts.push(buffering > 0 ? `${paused} more paused` : `${paused} paused`);
  return parts.length > 0 ? parts.join(" · ") : "All playing smoothly";
}

export function screensSignedIn(count: number): string {
  return `${screens(count)} signed in`;
}

export function watchedToday(hours: number): string {
  return `${hoursTime(hours)} watched today`;
}

export function screensSummary(signedIn: number, activePeople: number, totalPeople: number): string {
  return `${screens(signedIn)}, ${activePeople.toLocaleString("en")} of ${people(totalPeople)}`;
}

export function liveSummary(total: number, buffering: number, paused: number): string {
  return `${streams(total)} · ${liveLine(buffering, paused)}`;
}

export function alertTitle(count: number, person: string): string {
  return `${wrongPasswords(count)} for ${person}`;
}

function clockAt(unixSeconds: number): string {
  const date = new Date(unixSeconds * 1000);
  return twelveHour(date.getHours(), date.getMinutes());
}

function timeRange(first: number, last: number): string {
  const from = clockAt(first);
  const to = clockAt(last);
  if (from === to) return `at ${from}`;
  const [fromTime, fromHalf] = from.split(" ");
  const [toTime, toHalf] = to.split(" ");
  if (fromHalf !== undefined && fromHalf === toHalf && fromTime !== undefined && toTime !== undefined) {
    return `${fromTime} to ${toTime} ${fromHalf}`;
  }
  return `${from} to ${to}`;
}

export function alertDetail(alert: Pick<WrongPasswords, "first" | "last" | "from" | "several" | "got_in">): string {
  const source = alert.several ? "from several addresses" : alert.from ? `from ${alert.from}` : "";
  const outcome = alert.got_in ? "then signed in from there" : "none worked";
  const when = timeRange(alert.first, alert.last);
  return `${when}${source ? ` ${source}` : ""}, ${outcome}`;
}

export function resetPasswordAction(person: string): string {
  return `Reset ${person}${APOSTROPHE}s password`;
}

export function resetPasswordTitle(name: string): string {
  return `Reset ${name}${APOSTROPHE}s password?`;
}

export const RESET_PASSWORD_BODY =
  "They are signed out everywhere, and sign in again with a temporary password you hand them.";

export function handoverNote(name: string): string {
  return `Give ${name} this password. It is shown only now, and they choose their own when they sign in.`;
}

export const FAILED_WHY: Record<FailedWhy, string> = {
  no_source: "No source was found",
  no_peers: "No source had enough peers",
  disk_full: "The disk was full",
  network: "The server was offline",
  other: "It could not be played",
};

function stallsWord(stalls: number): string {
  if (stalls === 0) return "played smoothly";
  return stalls === 1 ? "buffered 1 time" : `buffered ${stalls} times`;
}

export type PlayWords = { title: string; detail: string; tone: "error" | "warn" | "ink" };

/** The outcome and detail of a logged play, in its row's order and words. */
export function playWords(play: Pick<PlayRow, "watched" | "position" | "duration" | "stalls" | "end">): PlayWords {
  if (play.end.how === "failed") {
    return { title: "Never started", detail: FAILED_WHY[play.end.why], tone: "error" };
  }
  if (play.end.how === "stopped" && (play.duration === null || play.position < play.duration / 2)) {
    const of = play.duration === null ? "" : `of ${playTime(play.duration)}`;
    return {
      title: `Stopped at ${playTime(play.position)}`,
      detail: [of, stallsWord(play.stalls)].filter(Boolean).join(", "),
      tone: "warn",
    };
  }
  const detail =
    play.end.how === "finished" ? "Finished" : play.duration === null ? "" : `of ${playTime(play.duration)}`;
  return { title: playTime(play.watched), detail, tone: "ink" };
}

export function timeOfDay(unixSeconds: number): string {
  const date = new Date(unixSeconds * 1000);
  return twelveHour(date.getHours(), date.getMinutes());
}

const WEEKDAY = new Intl.DateTimeFormat("en", { weekday: "short" });
const MONTH_DAY = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const DAY_LONG = new Intl.DateTimeFormat("en", { weekday: "long", month: "short", day: "numeric" });
const DAY_LONG_YEAR = new Intl.DateTimeFormat("en", {
  weekday: "long",
  month: "short",
  day: "numeric",
  year: "numeric",
});

function startOfDay(unixSeconds: number): number {
  const date = new Date(unixSeconds * 1000);
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime() / 1000;
}

function daysAgo(unixSeconds: number, now: number): number {
  return Math.round((startOfDay(now) - startOfDay(unixSeconds)) / 86400);
}

/** Started time in the overview's recent list: `2:14 pm`, `Yesterday, 10:14 pm`, `Sat, 7:05 pm`. */
export function startedWhen(unixSeconds: number, now = Date.now() / 1000): string {
  const days = daysAgo(unixSeconds, now);
  const time = timeOfDay(unixSeconds);
  if (days <= 0) return time;
  if (days === 1) return `Yesterday, ${time}`;
  const date = new Date(unixSeconds * 1000);
  if (days < 7) return `${WEEKDAY.format(date)}, ${time}`;
  const sameYear = new Date(now * 1000).getFullYear() === date.getFullYear();
  return `${MONTH_DAY.format(date)}${sameYear ? "" : `, ${date.getFullYear()}`}, ${time}`;
}

/** The heading of a day's plays on `/admin/played`: `Today`, `Yesterday`, `Saturday, Dec 19`. */
export function dayHeading(unixSeconds: number, now = Date.now() / 1000): string {
  const days = daysAgo(unixSeconds, now);
  if (days <= 0) return "Today";
  if (days === 1) return "Yesterday";
  const date = new Date(unixSeconds * 1000);
  return new Date(now * 1000).getFullYear() === date.getFullYear() ? DAY_LONG.format(date) : DAY_LONG_YEAR.format(date);
}

export function playsSummary(total: number, peopleCount: number): string {
  return `${plays(total)} · ${people(peopleCount)}`;
}

export function allPlaysShown(total: number): string {
  return `All ${plays(total)} shown`;
}

export const LOADING_PLAYS = "Loading plays";
export const NOTHING_PLAYED = "Nothing was played";
export const NO_PLAYS_MATCH = "No plays match";
export const NOTHING_PLAYING = "Nothing is playing";
export const NO_STREAMS_MATCH = "No streams match";
export const NO_SCREENS_MATCH = "No screens match";
export const NO_ONE_SIGNED_IN = "No one is signed in";

export function stateName(kind: PlayKind): string {
  switch (kind) {
    case "all":
      return "All";
    case "buffering":
      return "Buffering";
    case "paused":
      return "Paused";
  }
}

export function stateTab(kind: PlayKind, count: number): string {
  return `${stateName(kind)} ${count.toLocaleString("en")}`;
}

export const THIS_BROWSER = "This one";
export const UNKNOWN_BROWSER = "Unknown browser";

/** What an incognito stream says in place of the person, title and screen the engine hides. */
export const INCOGNITO = {
  someone: "Someone",
  title: "Private session",
  detail: "title hidden",
  screen: "Incognito",
} as const;

/** A live stream's person, title, detail and screen, with the placeholders for an incognito one. */
export function streamText(stream: LiveStream): {
  person: string;
  title: string;
  detail: string | null;
  screen: string;
} {
  return {
    person: stream.person ?? INCOGNITO.someone,
    title: stream.what?.name ?? INCOGNITO.title,
    detail: stream.what === null ? INCOGNITO.detail : (stream.what.detail ?? null),
    screen: stream.screen ?? INCOGNITO.screen,
  };
}

/** Last seen: `now`, `12 min ago`, then the time of day. */
export function lastSeen(seenAt: number, now = Date.now() / 1000): string {
  const elapsed = Math.max(0, now - seenAt);
  if (elapsed < 60) return "now";
  if (elapsed < 3600) return `${Math.floor(elapsed / 60)} min ago`;
  return startedWhen(seenAt, now);
}

/** A request that did not answer, keeping the engine's own lower-case words after what failed. */
export function loadFailed(what: string, message: string): string {
  return `Could not load ${what}: ${message}`;
}

/** An action that failed, keeping the engine's own lower-case words after what failed. */
export function actionFailed(what: string, message: string): string {
  return `Could not ${what}: ${message}`;
}

export function signOutLabel(person: string, screen: string | null): string {
  return `Sign out ${person} on ${screen ?? "an unknown browser"}`;
}

export function signOutTitle(person: string, screen: string | null): string {
  return `Sign out ${person} on ${screen ?? "that browser"}?`;
}

export function signOutWords(person: string, screen: string | null, here: boolean): string {
  if (here) return "This is the browser you are using, so you sign in again after.";
  return `${person} signs in again to use ${screen ?? "that browser"}. Their other sessions stay open.`;
}

type Deleted = Pick<PlayRow, "person" | "what" | "end">;

function whatPlayed({ what }: Deleted): string {
  return what.detail ? `${what.name} (${what.detail})` : what.name;
}

export function deletePlayLabel(play: Deleted): string {
  return `Delete ${whatPlayed(play)}, played by ${play.person}`;
}

export function deletePlayTitle(play: Deleted): string {
  return `Delete ${whatPlayed(play)}?`;
}

export function deletePlayWords(play: Deleted): string {
  const which = play.end.how === "failed" ? "failed play" : "play";
  return `This deletes every ${which} of it by ${play.person} from What was played, older ones too. It cannot be undone. Watch time and their place in the video stay.`;
}

export const WATCH_TIME_OFF = "Watch time is off";
export const NOTHING_WATCHED = "Nothing was watched in this range";

export function rangeLast(range: AnalyticsRange): string {
  return `In ${RANGES[range].last}`;
}

export function changeWord(change: number | null, range: AnalyticsRange): string {
  if (change === null) return "nothing to compare with";
  const percent = Math.abs(Math.round(change));
  if (percent === 0) return `no change on ${RANGES[range].before}`;
  return `${change > 0 ? "up" : "down"} ${percent}% on ${RANGES[range].before}`;
}

export function chartAria(totalHours: number, change: number | null, range: AnalyticsRange): string {
  return `Hours watched. ${hoursTime(totalHours)} in all, ${changeWord(change, range)}.`;
}

const SIZE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB"];

/** A size as the Server section writes it: `412.6 GiB`, `1 TiB`, `86.4 GiB`. */
export function storageSize(count: number): string {
  let value = Math.max(0, count);
  let unit = 0;
  while (value >= 1024 && unit < SIZE_UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || Number.isInteger(value) ? 0 : 1;
  return `${value.toFixed(digits)} ${SIZE_UNITS[unit]}`;
}

export type Phrase = { text: string; strong: boolean };

export function storageUsed(usedBytes: number, maxBytes: number): Phrase[] {
  return [
    { text: storageSize(usedBytes), strong: true },
    { text: ` of ${storageSize(maxBytes)} used`, strong: false },
  ];
}

export function downloadingNow(count: number, bytesPerSecond: number): Phrase[] {
  return [
    { text: count.toLocaleString("en"), strong: true },
    { text: ` downloading at ${rate(bytesPerSecond)}`, strong: false },
  ];
}

export function waitingNow(count: number): Phrase[] {
  return [
    { text: count.toLocaleString("en"), strong: true },
    { text: " waiting", strong: false },
  ];
}

export const SERVER_LABELS = {
  playsFolder: "Plays folder",
  downloading: "Downloading",
  waiting: "Waiting",
  notPlayed: "Not played in 90 days",
  seeDownloads: "See downloads",
} as const;

export function playsFolder(usedBytes: number, maxBytes: number): string {
  return `${storageSize(usedBytes)} of ${storageSize(maxBytes)}`;
}

export function mostSpaceUser(name: string, bytes: number): string {
  return `${name} uses the most, ${storageSize(bytes)}`;
}

export function downloadingDetail(count: number, bytesPerSecond: number): string {
  return `${count.toLocaleString("en")} at ${rate(bytesPerSecond)}`;
}

export function downloadLeft(name: string, secondsLeft: number): string {
  return `${name}, ${playTime(secondsLeft)} left`;
}

export function waitingDetail(count: number): string {
  return downloads(count);
}

export function waitingJob(name: string, reason: string): string {
  return `${name}, ${reason}`;
}

export function notPlayedDetail(bytes: number, count: number): string {
  return `${storageSize(bytes)} in ${downloads(count)}`;
}
