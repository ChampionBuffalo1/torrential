import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import { type ApiError, asApiError, type CatalogItem, type CatalogPage, explore } from "../api";
import { type ExploreFilter, exploreKey } from "./query";

export interface ExplorePageData {
  items: CatalogItem[];
  nextCursor: string | null;
  truncated: boolean;
  offline: boolean;
  stale: boolean;
}

export interface ExploreState extends ExplorePageData {
  key: string;
  status: "loading" | "ready" | "failed";
  error: ApiError | null;
  loadingMore: boolean;
  moreError: ApiError | null;
}

/** How many empty pages in a row the catalog may answer before Explore gives up waiting for titles. */
export const MAX_EMPTY_PAGES = 5;
export const EXPLORE_CACHE_LIMIT = 24;

export function emptyData(): ExplorePageData {
  return { items: [], nextCursor: null, truncated: false, offline: false, stale: false };
}

/**
 * A page added to what is already shown. Titles already on screen, and duplicates inside the page,
 * are left out. A page whose cursor does not advance or that reached the scan cap ends the list.
 */
export function appendPage(data: ExplorePageData, page: CatalogPage, previousCursor: string | null): ExplorePageData {
  const seen = new Set(data.items.map((item) => item.id));
  const added: CatalogItem[] = [];
  for (const item of page.items) {
    if (seen.has(item.id)) continue;
    seen.add(item.id);
    added.push(item);
  }
  const advanced = page.next_cursor !== null && page.next_cursor !== previousCursor && !page.truncated;
  return {
    items: added.length > 0 ? [...data.items, ...added] : data.items,
    nextCursor: advanced ? page.next_cursor : null,
    truncated: data.truncated || page.truncated || (page.next_cursor !== null && !advanced),
    offline: data.offline || page.offline,
    stale: data.stale || page.stale,
  };
}

/** An empty page with a cursor is asked again, unless the cursor stalled, the scan capped, or empty pages piled up. */
export function shouldContinueEmpty(page: CatalogPage, askedCursor: string | null, emptySeen: number): boolean {
  return (
    page.items.length === 0 &&
    page.next_cursor !== null &&
    page.next_cursor !== askedCursor &&
    !page.truncated &&
    emptySeen + 1 < MAX_EMPTY_PAGES
  );
}

export function initialExploreState(key: string, cached: ExplorePageData | null = null): ExploreState {
  if (cached) {
    return { ...cached, key, status: "ready", error: null, loadingMore: false, moreError: null };
  }
  return { ...emptyData(), key, status: "loading", error: null, loadingMore: false, moreError: null };
}

export type ExploreAction =
  | { type: "start"; key: string }
  | { type: "ready"; key: string; data: ExplorePageData }
  | { type: "more"; key: string }
  | { type: "failed"; key: string; error: ApiError; more: boolean };

export function exploreReducer(state: ExploreState, action: ExploreAction): ExploreState {
  if (action.type === "start") return initialExploreState(action.key);
  if (action.key !== state.key) return state;
  switch (action.type) {
    case "more":
      if (state.status !== "ready" || state.nextCursor === null || state.loadingMore) return state;
      return { ...state, loadingMore: true, moreError: null };
    case "ready":
      return { ...action.data, key: action.key, status: "ready", error: null, loadingMore: false, moreError: null };
    case "failed":
      if (action.more) {
        if (state.status !== "ready") return state;
        return { ...state, loadingMore: false, moreError: action.error };
      }
      return { ...initialExploreState(action.key), status: "failed", error: action.error };
  }
}

/** The loaded Explore lists kept for the rest of this visit, oldest dropped past the limit. */
const cache = new Map<string, ExplorePageData>();
const scrollByKey = new Map<string, number>();

export function cachedExplore(key: string): ExplorePageData | null {
  return cache.get(key) ?? null;
}

export function rememberExplore(key: string, data: ExplorePageData): void {
  cache.delete(key);
  cache.set(key, data);
  while (cache.size > EXPLORE_CACHE_LIMIT) {
    const oldest = cache.keys().next();
    if (oldest.done) break;
    cache.delete(oldest.value);
  }
}

export function forgetExplore(key: string): void {
  cache.delete(key);
}

interface InflightFirstPage {
  controller: AbortController;
  promise: Promise<CatalogPage>;
  waiting: number;
}

const firstPages = new Map<string, InflightFirstPage>();

/** Fetches a first page, sharing the request between callers waiting on the same filter. */
export function firstExplorePage(filter: ExploreFilter, signal: AbortSignal): Promise<CatalogPage> {
  const key = exploreKey(filter);
  let entry = firstPages.get(key);
  if (!entry) {
    const controller = new AbortController();
    const promise = explore(filter, null, controller.signal);
    const started: InflightFirstPage = { controller, promise, waiting: 0 };
    firstPages.set(key, started);
    entry = started;
    const clear = () => {
      if (firstPages.get(key) === started) firstPages.delete(key);
    };
    void promise.then(clear, clear);
  }
  const shared = entry;
  shared.waiting += 1;
  return new Promise<CatalogPage>((resolve, reject) => {
    let settled = false;
    const leave = () => {
      if (settled) return;
      settled = true;
      signal.removeEventListener("abort", onAbort);
      shared.waiting -= 1;
      if (shared.waiting === 0) {
        shared.controller.abort();
        if (firstPages.get(key) === shared) firstPages.delete(key);
      }
    };
    const onAbort = () => {
      leave();
      reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
    };
    if (signal.aborted) {
      onAbort();
      return;
    }
    signal.addEventListener("abort", onAbort, { once: true });
    shared.promise.then(
      (page) => {
        if (settled) return;
        leave();
        resolve(page);
      },
      (error) => {
        if (settled) return;
        leave();
        reject(error);
      },
    );
  });
}

/** Keeps a genre's first page so opening that filter shows it at once. */
export function warmExplore(filter: ExploreFilter, page: CatalogPage): void {
  if (page.items.length === 0 && page.next_cursor !== null) return;
  rememberExplore(exploreKey(filter), appendPage(emptyData(), page, null));
}

export interface UseExploreOptions {
  /** False when the catalog is known to be offline, so no request is sent. */
  enabled?: boolean;
}

export interface ExploreController {
  state: ExploreState;
  loadMore: () => void;
  retry: () => void;
  retryMore: () => void;
}

export function useExplore(filter: ExploreFilter, { enabled = true }: UseExploreOptions = {}): ExploreController {
  const key = exploreKey(filter);
  const [attempt, setAttempt] = useState(0);
  const [state, dispatch] = useReducer(exploreReducer, key, (startKey) =>
    initialExploreState(startKey, cachedExplore(startKey)),
  );
  const sequence = useRef(0);
  const requestAbort = useRef<AbortController | null>(null);
  const moreBusy = useRef(false);
  const latestFilter = useRef(filter);
  latestFilter.current = filter;
  const latestKey = useRef(key);
  latestKey.current = key;

  const shown = state.key === key ? state : initialExploreState(key, cachedExplore(key));
  const shownRef = useRef(shown);
  shownRef.current = shown;

  useEffect(() => {
    if (!enabled) return;
    const activeKey = key;
    const activeFilter = latestFilter.current;
    const cached = cachedExplore(activeKey);
    if (cached) {
      dispatch({ type: "ready", key: activeKey, data: cached });
    } else {
      sequence.current += 1;
      const seq = sequence.current;
      const controller = new AbortController();
      requestAbort.current = controller;
      moreBusy.current = false;
      dispatch({ type: "start", key: activeKey });
      void (async () => {
        try {
          let data = emptyData();
          let cursor: string | null = null;
          let emptySeen = 0;
          for (;;) {
            const page: CatalogPage =
              cursor === null
                ? await firstExplorePage(activeFilter, controller.signal)
                : await explore(activeFilter, cursor, controller.signal);
            if (controller.signal.aborted || seq !== sequence.current) return;
            data = appendPage(data, page, cursor);
            if (shouldContinueEmpty(page, cursor, emptySeen)) {
              emptySeen += 1;
              cursor = page.next_cursor;
              continue;
            }
            if (page.items.length === 0 && page.next_cursor !== null) {
              data = { ...data, nextCursor: null, truncated: true };
            }
            break;
          }
          if (controller.signal.aborted || seq !== sequence.current) return;
          rememberExplore(activeKey, data);
          dispatch({ type: "ready", key: activeKey, data });
        } catch (thrown) {
          if (controller.signal.aborted || seq !== sequence.current) return;
          dispatch({ type: "failed", key: activeKey, error: asApiError(thrown), more: false });
        } finally {
          if (requestAbort.current === controller) requestAbort.current = null;
        }
      })();
    }
    return () => {
      requestAbort.current?.abort();
      requestAbort.current = null;
      moreBusy.current = false;
      sequence.current += 1;
    };
  }, [key, attempt, enabled]);

  const previousKey = useRef(key);
  useLayoutEffect(() => {
    const saved = scrollByKey.get(key);
    if (saved !== undefined) window.scrollTo(0, saved);
    else if (previousKey.current !== key) window.scrollTo(0, 0);
    previousKey.current = key;
  }, [key]);

  useEffect(() => {
    const remember = () => scrollByKey.set(key, window.scrollY);
    addEventListener("scroll", remember, { passive: true });
    return () => removeEventListener("scroll", remember);
  }, [key]);

  const loadMore = useCallback(
    (force: boolean) => {
      const current = shownRef.current;
      const activeKey = latestKey.current;
      const activeFilter = latestFilter.current;
      if (!enabled) return;
      if (current.key !== activeKey || current.status !== "ready") return;
      if (current.nextCursor === null || current.loadingMore || moreBusy.current) return;
      if (current.moreError !== null && !force) return;
      moreBusy.current = true;
      sequence.current += 1;
      const seq = sequence.current;
      const controller = new AbortController();
      requestAbort.current?.abort();
      requestAbort.current = controller;
      const startCursor = current.nextCursor;
      const base: ExplorePageData = {
        items: current.items,
        nextCursor: current.nextCursor,
        truncated: current.truncated,
        offline: current.offline,
        stale: current.stale,
      };
      dispatch({ type: "more", key: activeKey });
      void (async () => {
        try {
          let data = base;
          let cursor: string | null = startCursor;
          let emptySeen = 0;
          for (;;) {
            const page = await explore(activeFilter, cursor, controller.signal);
            if (controller.signal.aborted || seq !== sequence.current) return;
            data = appendPage(data, page, cursor);
            if (shouldContinueEmpty(page, cursor, emptySeen)) {
              emptySeen += 1;
              cursor = page.next_cursor;
              continue;
            }
            if (page.items.length === 0 && page.next_cursor !== null) {
              data = { ...data, nextCursor: null, truncated: true };
            }
            break;
          }
          if (controller.signal.aborted || seq !== sequence.current) return;
          rememberExplore(activeKey, data);
          dispatch({ type: "ready", key: activeKey, data });
        } catch (thrown) {
          if (controller.signal.aborted || seq !== sequence.current) return;
          const error = asApiError(thrown);
          if (error.code === "usage") {
            forgetExplore(activeKey);
            dispatch({ type: "start", key: activeKey });
            setAttempt((times) => times + 1);
            return;
          }
          dispatch({ type: "failed", key: activeKey, error, more: true });
        } finally {
          if (requestAbort.current === controller) {
            requestAbort.current = null;
            moreBusy.current = false;
          }
        }
      })();
    },
    [enabled],
  );

  const nextPage = useCallback(() => loadMore(false), [loadMore]);
  const retryMore = useCallback(() => loadMore(true), [loadMore]);
  const retry = useCallback(() => setAttempt((times) => times + 1), []);

  return { state: shown, loadMore: nextPage, retry, retryMore };
}
