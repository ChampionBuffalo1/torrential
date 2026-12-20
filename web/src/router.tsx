import { type ComponentProps, type MouseEvent, useSyncExternalStore } from "react";
import { isRange } from "./admin/activity/ranges";
import type { Range } from "./api";
import { type ExploreFilter, parseExploreSearch } from "./explore/query";
import { TITLE_ID, VIDEO_REF } from "./lib/video";

export type Route =
  /** Continue watching and the library, or with a query, the films and shows named like it. */
  | { page: "home"; query: string }
  /** Browsing the catalog with the filters its address names. */
  | { page: "explore"; filter: ExploreFilter }
  /** `season` is the season shown, `sources` the film or episode whose sources are listed, and `entry` the page that led here. */
  | { page: "title"; id: string; season: number | null; sources: string | null; entry: "default" | "explore" }
  /** A film or an episode, or a series for its next episode. `source` pins one release. */
  | { page: "play"; video: string; source: string | null }
  | { page: "torrents"; query: string; everything: boolean }
  /** `choose` asks which video to play even when the torrent has one. */
  | { page: "watch"; ref: string; file: number | null; choose: boolean }
  /** `user` names the person whose downloads are shown, or everyone's. */
  | { page: "downloads"; user: string | null }
  /** The Activity page, filtered to one person by name or to everyone. */
  | { page: "admin"; person: string | null; range: Range }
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
  if (parts.length === 0) return { page: "home", query: query.get("q") ?? "" };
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
      entry: query.get("from") === "explore" ? "explore" : "default",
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
  if (parts[0] === "admin" && parts.length === 1) return { page: "admin", ...adminView(query) };
  if (parts[0] === "admin" && parts[1] === "people" && parts.length === 2) return { page: "people" };
  return { page: "missing" };
}

/** Ranges an older address names: 4 weeks opens 30 days, and 12 weeks 90. */
const OLD_RANGES: Partial<Record<string, Range>> = { "4w": "30d", "12w": "90d" };

/** The person and range an Activity address names. No range, or one it does not know, is 30 days. */
export function adminView(query: URLSearchParams): { person: string | null; range: Range } {
  const range = query.get("range") ?? "";
  return {
    person: query.get("person") || null,
    range: isRange(range) ? range : (OLD_RANGES[range] ?? "30d"),
  };
}

function withQuery(path: string, params: URLSearchParams): string {
  const text = params.toString();
  return text ? `${path}?${text}` : path;
}

export function homePath(query = ""): string {
  return withQuery("/", new URLSearchParams(query ? { q: query } : {}));
}

export function titlePath(id: string, options: { season?: number; sources?: string; from?: "explore" } = {}): string {
  const params = new URLSearchParams();
  if (options.season !== undefined) params.set("season", String(options.season));
  if (options.sources) params.set("sources", options.sources);
  if (options.from === "explore") params.set("from", "explore");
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

export function adminPath({ person, range }: { person: string | null; range: Range }): string {
  const params = new URLSearchParams();
  if (person) params.set("person", person);
  if (range !== "30d") params.set("range", range);
  return withQuery("/admin", params);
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
