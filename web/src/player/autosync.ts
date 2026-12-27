import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EngineError, subtitleSync, type SyncSource } from "../api";
import type { SubtitlePart, SubtitleSync, SubtitleSyncState } from "../wire";
import {
  autoSyncUndone,
  OWN,
  preferences,
  saveAutoSyncUndone,
  saveHandShift,
  savePreferences,
  savedHandShift,
  type HandShift,
  type Timing,
} from "../lib/storage";
import { useOnAirPlay } from "./system";
import type { SubtitleSource } from "./tracks";

export { OWN, type Timing } from "../lib/storage";

/** Auto sync for the subtitle that shows, as the player's menu and lines need it. */
export interface AutoSync {
  /** It follows the speech for this subtitle: the switch is on and it was not undone here. */
  on: boolean;
  /** Turned off for this subtitle only. */
  undone: boolean;
  /** The subtitle is part of the video file, which Auto sync leaves alone. */
  builtIn: boolean;
  /** The picture is on another screen, which draws the subtitle's own timing. */
  casting: boolean;
  /** What the engine said last, or null before its first answer. */
  state: SubtitleSyncState | null;
  /** The engine has confirmed some part of the video. */
  known: boolean;
  timing: Timing;
  /** Seconds the lines at the playhead move by `timing`. */
  moved: number;
  /** Seconds added by hand that count now. */
  hand: number;
  /** Where in the video the lines last moved by themselves. */
  changedAt: number | null;
  setOn: (on: boolean) => void;
  undo: () => void;
  /** Returns the new shift by hand, 0 when no subtitle shows. */
  shiftBy: (seconds: number) => number;
  resetHand: () => void;
}

/** What the player says when the lines moved by themselves. */
export interface SyncNote {
  /** More than "Subtitles synced", when there is more to say. */
  detail: string | null;
}

/** What to say when the timing goes from `before` to `now` with the playhead at `at`, or null for nothing. */
export function syncNote(change: {
  before: Timing;
  now: Timing;
  at: number;
  first: boolean;
  jumped: boolean;
  handBefore: number;
  handNow: number;
}): SyncNote | null {
  const { before, now, at, first, jumped, handBefore, handNow } = change;
  if (handBefore !== 0 && handNow === 0) return { detail: "Your shift by hand no longer applies" };
  if (first) return { detail: null };
  if (jumped) return null;
  const nowMoved = at - written(at, now, 0);
  const movedBy = nowMoved - (at - written(at, before, 0));
  if (Math.abs(movedBy) < 1) return null;
  const detail =
    Math.abs(nowMoved) < 0.05
      ? "Now as written"
      : `Now ${Math.abs(nowMoved).toFixed(1)} s ${nowMoved > 0 ? "later" : "earlier"}`;
  return { detail };
}

export function timingAt(parts: SubtitlePart[], at: number): Timing {
  const first = parts[0];
  if (!first) return OWN;
  let chosen: Timing = first;
  for (const part of parts) {
    if (part.from <= at) chosen = part;
  }
  return chosen;
}

export function written(video: number, timing: Timing, hand: number): number {
  return (video - hand - timing.shift) / timing.speed;
}

/** When a line written at `line` shows, the reverse of `written`. */
export function shownAt(line: number, timing: Timing, hand: number): number {
  return line * timing.speed + timing.shift + hand;
}

/** Rounded to 0.1 s, as shifts by hand are kept and shown. */
export const tenths = (seconds: number) => Math.round(seconds * 10) / 10;

export function sameTiming(a: Timing, b: Timing): boolean {
  return a.shift === b.shift && a.speed === b.speed;
}

const TOLERANCE = 1e-6;

/**
 * The hand shift that still counts now. After Auto sync has moved the lines, a shift the viewer made
 * before would correct the same error twice. A shift of 0.2 s or less always counts because that is
 * taste, not a correction.
 */
export function handShift(hand: HandShift | null, now: Timing, at: number): number {
  if (!hand) return 0;
  if (Math.abs(hand.shift) <= 0.2 + TOLERANCE) return hand.shift;
  const line = written(at, now, 0);
  const before = shownAt(line, hand.on, 0);
  if (Math.abs(before - at) <= 0.3 + TOLERANCE) return hand.shift;
  return 0;
}

function sourceQuery(source: SubtitleSource | null): SyncSource | null {
  if (!source || source.kind === "embedded") return null;
  return source.kind === "file" ? { track: source.index } : { online: source.id };
}

const RETRY_START_MS = 15_000;
const RETRY_MAX_MS = 120_000;

/** The engine's answers about `source` while `active`, or null before the first. */
function useSubtitleSync(
  element: HTMLVideoElement,
  id: string,
  file: number,
  source: SubtitleSource | null,
  audio: number | null,
  active: boolean,
): SubtitleSync | null {
  const query = sourceQuery(source);
  const key = query === null ? null : JSON.stringify([id, file, query, audio]);
  const [answer, setAnswer] = useState<{ key: string; value: SubtitleSync } | null>(null);
  const stopped = useRef(new Set<string>());

  useEffect(() => {
    if (query === null || key === null || !active || stopped.current.has(key)) return;
    let timer: number | undefined;
    let stop: AbortController | null = null;
    let failures = 0;
    let pausedSynced = false;

    const clear = () => {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
    };
    const schedule = (delay: number) => {
      clear();
      if (document.hidden || stopped.current.has(key)) return;
      timer = window.setTimeout(ask, delay);
    };
    const ask = () => {
      clear();
      if (document.hidden || stopped.current.has(key)) return;
      if (element.paused && pausedSynced) return;
      stop?.abort();
      const request = new AbortController();
      stop = request;
      subtitleSync(id, file, query, element.currentTime, audio, request.signal).then(
        (result) => {
          if (request.signal.aborted) return;
          stop = null;
          failures = 0;
          setAnswer({ key, value: result });
          if (result.state === "unreadable") {
            stopped.current.add(key);
            return;
          }
          if (element.paused && result.state === "synced") {
            pausedSynced = true;
            return;
          }
          schedule(result.again * 1000);
        },
        (error) => {
          if (request.signal.aborted) return;
          stop = null;
          if (error instanceof EngineError && error.error.code === "not_found") {
            stopped.current.add(key);
            return;
          }
          const delay = Math.min(RETRY_START_MS * 2 ** failures, RETRY_MAX_MS);
          failures += 1;
          schedule(delay);
        },
      );
    };
    const seeking = () => {
      if (stopped.current.has(key)) return;
      stop?.abort();
      stop = null;
      clear();
      if (document.hidden) return;
      pausedSynced = false;
      timer = window.setTimeout(ask, 1000);
    };
    const play = () => {
      if (!pausedSynced) return;
      pausedSynced = false;
      ask();
    };
    const visibility = () => {
      if (document.hidden) {
        clear();
        stop?.abort();
        stop = null;
      } else if (!stopped.current.has(key)) ask();
    };

    element.addEventListener("seeking", seeking);
    element.addEventListener("play", play);
    document.addEventListener("visibilitychange", visibility);
    ask();
    return () => {
      clear();
      stop?.abort();
      element.removeEventListener("seeking", seeking);
      element.removeEventListener("play", play);
      document.removeEventListener("visibilitychange", visibility);
    };
    // The key stands for the values, as the query is a new object on every render.
  }, [key, element, active]);

  return answer?.key === key ? answer.value : null;
}

const NONE: SubtitlePart[] = [];

interface Marks {
  undone: boolean;
  hand: HandShift | null;
}

function readMarks(id: string, file: number, key: string | null): Marks {
  if (key === null) return { undone: false, hand: null };
  return {
    undone: autoSyncUndone(id, file, key),
    hand: savedHandShift(id, file, key),
  };
}

function useMarks(id: string, file: number, key: string | null, markKey: string | null) {
  const savedMarks = useMemo(() => readMarks(id, file, key), [id, file, key]);
  const [override, setOverride] = useState<{
    markKey: string;
    undone: boolean;
    hand: HandShift | null;
  } | null>(null);
  const currentMarks = override !== null && override.markKey === markKey ? override : savedMarks;
  const { undone, hand } = currentMarks;

  const mark = useCallback(
    (change: Partial<Marks>) => {
      if (key === null || markKey === null) return;
      if (change.undone !== undefined) saveAutoSyncUndone(id, file, key, change.undone);
      if ("hand" in change) saveHandShift(id, file, key, change.hand ?? null);
      setOverride({
        markKey,
        undone: change.undone ?? currentMarks.undone,
        hand: "hand" in change ? (change.hand ?? null) : currentMarks.hand,
      });
    },
    [id, file, key, markKey, currentMarks],
  );

  return { undone, hand, mark };
}

interface NoteInput {
  element: HTMLVideoElement;
  markKey: string | null;
  on: boolean;
  casting: boolean;
  timing: Timing;
  parts: SubtitlePart[];
  hand: number;
  saved: HandShift | null;
}

/** Where the lines last moved by themselves, and the note about it. */
function useSyncNote({
  element,
  markKey,
  on,
  casting,
  timing,
  parts,
  hand,
  saved,
}: NoteInput): { changedAt: number | null; note: (SyncNote & { id: number }) | null; dismiss: () => void } {
  const [changedState, setChangedState] = useState<{
    key: string;
    value: { at: number };
  } | null>(null);
  const [noteState, setNoteState] = useState<{
    key: string | null;
    note: (SyncNote & { id: number }) | null;
  } | null>(null);
  const noteId = useRef(0);
  const handTrace = useRef<{ hand: number; saved: HandShift | null } | null>(null);
  const tracking = useRef<{
    key: string | null;
    on: boolean;
    timing: Timing;
    first: boolean;
  } | null>(null);
  const lastSeek = useRef(-Infinity);

  useEffect(() => {
    const stop = new AbortController();
    const seeking = () => {
      lastSeek.current = Date.now();
    };
    element.addEventListener("seeking", seeking, { signal: stop.signal });
    return () => stop.abort();
  }, [element]);

  useEffect(() => {
    const prev = tracking.current;
    const same = prev !== null && prev.key === markKey && prev.on === on;
    if (!same) {
      tracking.current = { key: markKey, on, timing, first: true };
      setNoteState(null);
      if (prev === null || prev.key !== markKey) {
        setChangedState(null);
      }
      return;
    }
    const active = on && !casting && parts.length > 0;
    if (!active) {
      tracking.current = { key: markKey, on, timing, first: prev.first };
      handTrace.current = { hand, saved };
      return;
    }
    const before = prev.timing;
    const now = timing;
    const time = element.currentTime;
    const movedAt = (t: Timing) => time - written(time, t, 0);
    const movedBySelf = Math.abs(movedAt(now) - movedAt(before)) >= 0.05;
    const trace = handTrace.current;
    const handBefore = trace !== null && trace.saved === saved ? trace.hand : hand;
    handTrace.current = { hand, saved };
    const jumped = Date.now() - lastSeek.current < 2000;
    if (movedBySelf) setChangedState({ key: markKey!, value: { at: time } });
    const next = syncNote({ before, now, at: time, first: prev.first, jumped, handBefore, handNow: hand });
    if (next !== null) {
      noteId.current += 1;
      setNoteState({ key: markKey, note: { ...next, id: noteId.current } });
    }
    tracking.current = { key: markKey, on, timing, first: false };
  }, [markKey, on, casting, timing, parts, element, hand, saved]);

  const changedAt = changedState !== null && changedState.key === markKey ? changedState.value.at : null;
  const noteKey = on ? markKey : null;
  const note = noteState !== null && noteState.key === noteKey ? noteState.note : null;
  const dismiss = useCallback(() => setNoteState(null), []);

  return { changedAt, note, dismiss };
}

/** Auto sync for `chosen`, the subtitle that shows. */
export function useAutoSync(
  element: HTMLVideoElement,
  id: string,
  file: number,
  chosen: { key: string; source: SubtitleSource | null } | null,
  audio: number | null,
): { sync: AutoSync; note: (SyncNote & { id: number }) | null; dismiss: () => void } {
  const key = chosen?.key ?? null;
  const markKey = key === null ? null : JSON.stringify([id, file, key]);

  const [preference, setPreference] = useState(() => preferences().autoSync);
  const { undone, hand: saved, mark } = useMarks(id, file, key, markKey);

  const builtIn = chosen?.source?.kind === "embedded";
  const casting = useOnAirPlay(element);
  const on = preference && !undone && !builtIn && chosen !== null;

  const answer = useSubtitleSync(element, id, file, chosen?.source ?? null, audio, on && !casting);
  const parts = on && !casting ? (answer?.parts ?? NONE) : NONE;
  const known = parts.length > 0;
  const state = answer?.state ?? null;

  const timingRef = useRef<Timing>(OWN);
  const computed = timingAt(parts, element.currentTime);
  let timing = timingRef.current;
  if (!sameTiming(timing, computed)) {
    timing = computed === OWN ? OWN : { shift: computed.shift, speed: computed.speed };
    timingRef.current = timing;
  }

  const at = element.currentTime;
  const moved = at - written(at, timing, 0);
  const hand = handShift(saved, timing, at);

  const [, forceRender] = useState(0);
  const savedRef = useRef(saved);
  savedRef.current = saved;
  const handRef = useRef(hand);
  handRef.current = hand;

  const { changedAt, note, dismiss } = useSyncNote({
    element,
    markKey,
    on,
    casting,
    timing,
    parts,
    hand,
    saved,
  });

  useEffect(() => {
    const stop = new AbortController();
    const follow = () => {
      const time = element.currentTime;
      const next = parts.length === 0 ? OWN : timingAt(parts, time);
      const current = timingRef.current;
      if (!sameTiming(next, current) || handShift(savedRef.current, next, time) !== handRef.current) {
        forceRender((n) => n + 1);
      }
    };
    const seeking = () => follow();
    element.addEventListener("timeupdate", follow, { signal: stop.signal });
    element.addEventListener("seeking", seeking, { signal: stop.signal });
    element.addEventListener("seeked", follow, { signal: stop.signal });
    return () => stop.abort();
  }, [element, parts]);

  const setOn = useCallback(
    (value: boolean) => {
      savePreferences({ autoSync: value });
      setPreference(value);
      if (value) mark({ undone: false });
    },
    [mark],
  );

  const undo = useCallback(() => {
    if (key === null || markKey === null) return;
    mark({ undone: true });
  }, [key, markKey, mark]);

  const shiftBy = useCallback(
    (seconds: number) => {
      if (key === null || markKey === null) return 0;
      const time = element.currentTime;
      const base = handShift(saved, timing, time);
      const shift = tenths(base + seconds);
      const next = shift === 0 ? null : { shift, on: timing };
      mark({ hand: next });
      return shift;
    },
    [key, markKey, element, timing, saved, mark],
  );

  const resetHand = useCallback(() => {
    if (key === null || markKey === null) return;
    mark({ hand: null });
  }, [key, markKey, mark]);

  const sync = useMemo<AutoSync>(
    () => ({
      on,
      undone,
      builtIn,
      casting,
      state,
      known,
      timing,
      moved,
      hand,
      changedAt,
      setOn,
      undo,
      shiftBy,
      resetHand,
    }),
    [on, undone, builtIn, casting, state, known, timing, moved, hand, changedAt, setOn, undo, shiftBy, resetHand],
  );

  return { sync, note, dismiss };
}
