import { type ComponentProps, type MouseEvent, useSyncExternalStore } from "react";
import {
  type AnalyticsRange,
  DEFAULT_PLAYS,
  DEFAULT_RANGE,
  type PlayKind,
  parsePlayKind,
  parseRange,
} from "./admin/analytics/ranges";
import { type ExploreFilter, parseExploreSearch } from "./explore/query";
import { TITLE_ID, VIDEO_REF } from "./lib/video";

export type Route =
  /** Continue watching and the library, or with a query, the films and shows named like it. */
  | { page: "home"; query: string; openSearch: boolean }
  /** Browsing the catalog with the filters its address names. */
  | { page: "explore"; filter: ExploreFilter }
  /** `season` is the season shown, and `sources` the film or episode whose sources are listed. */
  | { page: "title"; id: string; season: number | null; sources: string | null }
  /** A film or an episode, or a series for its next episode. `source` pins one release. */
  | { page: "play"; video: string; source: string | null }
  | { page: "torrents"; query: string; everything: boolean }
  /** `choose` asks which video to play even when the torrent has one. */
  | { page: "watch"; ref: string; file: number | null; choose: boolean }
  /** `user` names the person whose downloads are shown, or everyone's. */
  | { page: "downloads"; user: string | null }
  /** The analytics overview, with each range its addresses name. */
  | { page: "admin"; range: AnalyticsRange; plays: AnalyticsRange }
  /** Every live stream, filtered by search and state. */
  | { page: "playing"; query: string; kind: PlayKind }
  /** Every play, filtered by range and search. */
  | { page: "played"; range: AnalyticsRange; query: string }
  /** Every signed in screen, filtered by search. */
  | { page: "screens"; query: string }
  /** Adding, resetting and removing people. */
  | { page: "people" }
  | { page: "missing" };

const CHANGED = "torrential:navigate";

/** A path segment as typed. A malformed escape stays as it is, and names no page. */
function decoded(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

function number(text: string | null): number | null {
  return text === null || !/^\d+$/.test(text) ? null : Number(text);
}

export function parseRoute(href: string): Route {
  const url = new URL(href, "http://torrential.test");
  const parts = url.pathname.split("/").filter(Boolean).map(decoded);
  const query = url.searchParams;
  if (parts.length === 0) {
    return { page: "home", query: query.get("q") ?? "", openSearch: query.get("search") === "1" };
  }
  if (parts[0] === "explore" && parts.length === 1) {
    return { page: "explore", filter: parseExploreSearch(query) };
  }
  if (parts[0] === "title" && parts.length === 2 && TITLE_ID.test(parts[1]!)) {
    const sources = query.get("sources");
    return {
      page: "title",
      id: parts[1]!,
      season: number(query.get("season")),
      sources: sources && VIDEO_REF.test(sources) ? sources : null,
    };
  }
  if (parts[0] === "play" && parts.length === 2 && VIDEO_REF.test(parts[1]!)) {
    return { page: "play", video: parts[1]!, source: query.get("source") };
  }
  if (parts[0] === "torrents" && parts.length === 1) {
    return { page: "torrents", query: query.get("q") ?? "", everything: query.has("all") };
  }
  if (parts[0] === "watch" && parts.length === 2) {
    const file = query.get("file");
    return { page: "watch", ref: parts[1]!, file: file === null ? null : Number(file), choose: query.has("choose") };
  }
  if (parts[0] === "downloads" && parts.length === 1) return { page: "downloads", user: query.get("user") };
  if (parts[0] === "admin" && parts.length === 1) return { page: "admin", ...analyticsView(query) };
  if (parts[0] === "admin" && parts.length === 2) {
    if (parts[1] === "playing") return { page: "playing", ...playingView(query) };
    if (parts[1] === "played") return { page: "played", ...playedView(query) };
    if (parts[1] === "screens") return { page: "screens", ...screensView(query) };
    if (parts[1] === "people") return { page: "people" };
  }
  return { page: "missing" };
}

/** The two ranges on the overview's address: Watching's and What was played's. */
export function analyticsView(query: URLSearchParams): { range: AnalyticsRange; plays: AnalyticsRange } {
  return {
    range: parseRange(query.get("range"), DEFAULT_RANGE),
    plays: parseRange(query.get("plays"), DEFAULT_PLAYS),
  };
}

/** The search and state on the Playing now list's address. */
export function playingView(query: URLSearchParams): { query: string; kind: PlayKind } {
  return { query: query.get("q") ?? "", kind: parsePlayKind(query.get("kind")) };
}

/** The range and search on the What was played list's address. */
export function playedView(query: URLSearchParams): { range: AnalyticsRange; query: string } {
  return { range: parseRange(query.get("range"), DEFAULT_PLAYS), query: query.get("q") ?? "" };
}

/** The search on the Signed in list's address. */
export function screensView(query: URLSearchParams): { query: string } {
  return { query: query.get("q") ?? "" };
}

function withQuery(path: string, params: URLSearchParams): string {
  const text = params.toString();
  return text ? `${path}?${text}` : path;
}

export function homePath(query = "", options: { openSearch?: boolean } = {}): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (options.openSearch) params.set("search", "1");
  return withQuery("/", params);
}

export function titlePath(id: string, options: { season?: number; sources?: string } = {}): string {
  const params = new URLSearchParams();
  if (options.season !== undefined) params.set("season", String(options.season));
  if (options.sources) params.set("sources", options.sources);
  return withQuery(`/title/${id}`, params);
}

/** `video` keeps its colons, so an episode reads as `/play/tt0903747:3:5`. */
export function playPath(video: string, source?: string): string {
  return withQuery(`/play/${video}`, new URLSearchParams(source ? { source } : {}));
}

export function torrentsPath(query: string, everything: boolean): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (everything) params.set("all", "1");
  return withQuery("/torrents", params);
}

export function downloadsPath(user?: string): string {
  return withQuery("/downloads", new URLSearchParams(user ? { user } : {}));
}

/** The analytics overview's address, leaving defaults out. */
export function analyticsPath({ range, plays }: { range: AnalyticsRange; plays: AnalyticsRange }): string {
  const params = new URLSearchParams();
  if (range !== DEFAULT_RANGE) params.set("range", range);
  if (plays !== DEFAULT_PLAYS) params.set("plays", plays);
  return withQuery("/admin", params);
}

/** The Playing now list's address. */
export function playingPath({ query = "", kind = "all" }: { query?: string; kind?: PlayKind } = {}): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (kind !== "all") params.set("kind", kind);
  return withQuery("/admin/playing", params);
}

/** The What was played list's address, leaving its default range out. */
export function playedPath({
  range = DEFAULT_PLAYS,
  query = "",
}: { range?: AnalyticsRange; query?: string } = {}): string {
  const params = new URLSearchParams();
  if (range !== DEFAULT_PLAYS) params.set("range", range);
  if (query) params.set("q", query);
  return withQuery("/admin/played", params);
}

/** The Signed in list's address. */
export function screensPath(query = ""): string {
  return withQuery("/admin/screens", new URLSearchParams(query ? { q: query } : {}));
}

export function watchPath(ref: string, file?: number): string {
  return `/watch/${encodeURIComponent(ref)}${file === undefined ? "" : `?file=${file}`}`;
}

export function choosePath(ref: string): string {
  return `${watchPath(ref)}?choose=1`;
}

/** Pages reached through `navigate` carry this state, so "back" knows the previous entry is ours. */
const IN_APP = { inApp: true };

export function navigate(to: string, options: { replace?: boolean } = {}): void {
  if (options.replace) history.replaceState(history.state, "", to);
  else history.pushState(IN_APP, "", to);
  dispatchEvent(new Event(CHANGED));
}

/**
 * Puts another address on the page that shows, which stays as it is. It is what a reload opens, such
 * as the source the person switched to.
 */
export function rename(to: string): void {
  const route = current();
  history.replaceState(history.state, "", to);
  cached = { href: location.href, route };
}

/** Returns to the page that led here, or to `fallback` when this page was opened directly. */
export function goBack(fallback: string): void {
  if (history.state?.inApp) history.back();
  else navigate(fallback, { replace: true });
}

function subscribe(onChange: () => void): () => void {
  addEventListener("popstate", onChange);
  addEventListener(CHANGED, onChange);
  return () => {
    removeEventListener("popstate", onChange);
    removeEventListener(CHANGED, onChange);
  };
}

/** The address the tab last loaded, rather than went to in the app. */
const loaded = globalThis.location?.href;

/** Whether the tab was opened or reloaded at `path`. */
export function openedAt(path: string): boolean {
  return loaded === new URL(path, location.href).href;
}

let cached: { href: string; route: Route } | null = null;

function current(): Route {
  if (cached?.href !== location.href) cached = { href: location.href, route: parseRoute(location.href) };
  return cached.route;
}

export function useRoute(): Route {
  return useSyncExternalStore(subscribe, current);
}

interface LinkProps extends ComponentProps<"a"> {
  href: string;
  /** Takes the place of the current history entry, so "back" skips it. */
  replace?: boolean;
}

/** A same-origin link that changes the route without loading the page. Modified clicks keep their browser meaning. */
export function Link({ href, replace, onClick, ...rest }: LinkProps) {
  const follow = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    navigate(href, { replace });
  };
  return <a href={href} onClick={follow} {...rest} />;
}
