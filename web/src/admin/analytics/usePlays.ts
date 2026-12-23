import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { type ApiError, asApiError, type PlayPage, type PlayRow, plays } from "../../api";
import type { AnalyticsRange } from "./ranges";

/** Plays on the overview, and on each page of `/admin/played`. */
export const OVERVIEW_PLAYS = 4;
export const PLAY_PAGE_SIZE = 25;
/** Typing in the search box waits this long before asking again. */
export const PLAYS_DEBOUNCE_MS = 250;

export type PlayTotals = NonNullable<PlayPage["totals"]>;

export interface PlaysState {
  key: string;
  status: "loading" | "ready" | "failed";
  plays: PlayRow[];
  next: string | null;
  totals: PlayTotals | null;
  error: ApiError | null;
  loadingMore: boolean;
  moreError: ApiError | null;
}

export function initialPlaysState(key: string): PlaysState {
  return {
    key,
    status: "loading",
    plays: [],
    next: null,
    totals: null,
    error: null,
    loadingMore: false,
    moreError: null,
  };
}

export type PlaysAction =
  | { type: "start"; key: string }
  | { type: "ready"; key: string; page: PlayPage }
  | { type: "failed"; key: string; error: ApiError }
  | { type: "more"; key: string }
  | { type: "moreReady"; key: string; page: PlayPage }
  | { type: "moreFailed"; key: string; error: ApiError }
  | { type: "deleted"; key: string; id: string };

export function playsReducer(state: PlaysState, action: PlaysAction): PlaysState {
  if (action.type === "start") {
    // Asking again for the plays on screen keeps them there until the answer comes.
    if (action.key === state.key && state.status === "ready") return { ...state, loadingMore: false, moreError: null };
    return initialPlaysState(action.key);
  }
  if (action.key !== state.key) return state;
  switch (action.type) {
    case "ready":
      return {
        key: action.key,
        status: "ready",
        plays: action.page.plays,
        next: action.page.next,
        totals: action.page.totals,
        error: null,
        loadingMore: false,
        moreError: null,
      };
    case "failed":
      return { ...initialPlaysState(action.key), status: "failed", error: action.error };
    case "more":
      if (state.status !== "ready" || state.next === null || state.loadingMore) return state;
      return { ...state, loadingMore: true, moreError: null };
    case "moreReady":
      if (state.status !== "ready") return state;
      return {
        ...state,
        plays: [...state.plays, ...action.page.plays],
        next: action.page.next,
        totals: action.page.totals ?? state.totals,
        loadingMore: false,
        moreError: null,
      };
    case "moreFailed":
      if (state.status !== "ready") return state;
      return { ...state, loadingMore: false, moreError: action.error };
    case "deleted":
      return without(state, action.id);
  }
}

const DAY = 86_400;

/** Takes a deleted play off the list, and out of the totals above it. */
function without(state: PlaysState, id: string): PlaysState {
  const gone = state.plays.find((play) => play.id === id);
  if (!gone) return state;
  const plays = state.plays.filter((play) => play !== gone);
  const { totals } = state;
  if (totals === null) return { ...state, plays };
  // Until every play is loaded, the person may have others further down.
  const lastOfTheirs = state.next === null && !plays.some((play) => play.person === gone.person);
  return {
    ...state,
    plays,
    totals: {
      plays: totals.plays - 1,
      people: totals.people - (lastOfTheirs ? 1 : 0),
      days: totals.days.map((day) =>
        gone.started_at >= day.start && gone.started_at < day.start + DAY ? { ...day, plays: day.plays - 1 } : day,
      ),
    },
  };
}

function keyOf(range: AnalyticsRange, query: string, limit: number): string {
  return JSON.stringify([range, query, limit]);
}

export interface UsePlaysOptions {
  range: AnalyticsRange;
  query?: string;
  limit?: number;
  /** False until the section is within reach, as on the overview. */
  enabled?: boolean;
  /** Asks again when it changes. */
  refresh?: number;
}

export interface PlaysController {
  state: PlaysState;
  loadMore: () => void;
  retry: () => void;
  retryMore: () => void;
  /** Takes a play that was deleted off the list. */
  deleted: (id: string) => void;
}

/**
 * Loads a page of plays at a time. A new range or query cancels the request before it, and the
 * answer to an older ask never replaces a newer one.
 */
export function usePlays({
  range,
  query = "",
  limit = PLAY_PAGE_SIZE,
  enabled = true,
  refresh = 0,
}: UsePlaysOptions): PlaysController {
  const key = keyOf(range, query, limit);
  const [attempt, setAttempt] = useState(0);
  const [state, dispatch] = useReducer(playsReducer, key, initialPlaysState);
  const sequence = useRef(0);
  const requestAbort = useRef<AbortController | null>(null);
  const moreBusy = useRef(false);
  const latest = useRef({ range, query, limit });
  latest.current = { range, query, limit };
  const latestKey = useRef(key);
  latestKey.current = key;
  const latestEnabled = useRef(enabled);
  latestEnabled.current = enabled;

  const shown = state.key === key ? state : initialPlaysState(key);
  const shownRef = useRef(shown);
  shownRef.current = shown;

  useEffect(() => {
    if (!enabled) return;
    const activeKey = key;
    const { range: activeRange, query: activeQuery, limit: activeLimit } = latest.current;
    sequence.current += 1;
    const seq = sequence.current;
    const controller = new AbortController();
    requestAbort.current?.abort();
    requestAbort.current = controller;
    moreBusy.current = false;
    dispatch({ type: "start", key: activeKey });
    void (async () => {
      try {
        const page = await plays({ range: activeRange, q: activeQuery, limit: activeLimit }, controller.signal);
        if (controller.signal.aborted || seq !== sequence.current) return;
        dispatch({ type: "ready", key: activeKey, page });
      } catch (thrown) {
        if (controller.signal.aborted || seq !== sequence.current) return;
        dispatch({ type: "failed", key: activeKey, error: asApiError(thrown) });
      } finally {
        if (requestAbort.current === controller) requestAbort.current = null;
      }
    })();
    return () => {
      requestAbort.current?.abort();
      requestAbort.current = null;
      moreBusy.current = false;
      sequence.current += 1;
    };
  }, [key, attempt, enabled, refresh]);

  const askMore = useCallback((force: boolean) => {
    const current = shownRef.current;
    const activeKey = latestKey.current;
    if (!latestEnabled.current) return;
    if (current.key !== activeKey || current.status !== "ready") return;
    if (current.next === null || current.loadingMore || moreBusy.current) return;
    if (current.moreError !== null && !force) return;
    moreBusy.current = true;
    sequence.current += 1;
    const seq = sequence.current;
    const controller = new AbortController();
    requestAbort.current?.abort();
    requestAbort.current = controller;
    const cursor = current.next;
    const { range: activeRange, query: activeQuery, limit: activeLimit } = latest.current;
    dispatch({ type: "more", key: activeKey });
    void (async () => {
      try {
        const page = await plays({ range: activeRange, q: activeQuery, limit: activeLimit, cursor }, controller.signal);
        if (controller.signal.aborted || seq !== sequence.current) return;
        dispatch({ type: "moreReady", key: activeKey, page });
      } catch (thrown) {
        if (controller.signal.aborted || seq !== sequence.current) return;
        dispatch({ type: "moreFailed", key: activeKey, error: asApiError(thrown) });
      } finally {
        if (requestAbort.current === controller) {
          requestAbort.current = null;
          moreBusy.current = false;
        }
      }
    })();
  }, []);

  const loadMore = useCallback(() => askMore(false), [askMore]);
  const retryMore = useCallback(() => askMore(true), [askMore]);
  const retry = useCallback(() => setAttempt((count) => count + 1), []);
  const deleted = useCallback((id: string) => dispatch({ type: "deleted", key: latestKey.current, id }), []);
  return { state: shown, loadMore, retry, retryMore, deleted };
}
