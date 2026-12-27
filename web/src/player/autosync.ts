import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EngineError, subtitleSync } from "../api";
import type { SubtitleSync, SubtitleSyncState } from "../wire";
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
  /** The last time the lines moved by themselves: where in the video, and how far they are moved since. */
  changed: { at: number } | null;
  setOn: (on: boolean) => void;
  undo: () => void;
  shiftBy: (seconds: number) => void;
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

/** A stretch of the video whose timing is confirmed, in video seconds. */
export interface Part extends Timing {
  from: number;
  to: number;
}

export function timingAt(parts: Part[], at: number): Timing {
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
  const before = line * hand.on.speed + hand.on.shift;
  if (Math.abs(before - at) <= 0.3 + TOLERANCE) return hand.shift;
  return 0;
}

function sourceQuery(source: SubtitleSource | null): { online: string } | { track: number } | null {
  if (!source || source.kind === "embedded") return null;
  return source.kind === "file" ? { track: source.index } : { online: source.id };
}

const RETRY_START_MS = 15_000;
const RETRY_MAX_MS = 120_000;

/** The engine's answers about `source` while `active`, or null before the first. */
export function useSubtitleSync(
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
    if (!key || !active || stopped.current.has(key)) return;
    const [askId, askFile, askSource, askAudio] = JSON.parse(key) as [
      string,
      number,
      { online: string } | { track: number },
      number | null,
    ];
    let timer: number | undefined;
    let stop: AbortController | null = null;
    let failures = 0;
    let pausedSynced = false;
    let gone = false;

    const clear = () => {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
    };
    const schedule = (delay: number) => {
      clear();
      if (gone || document.hidden || stopped.current.has(key)) return;
      timer = window.setTimeout(ask, delay);
    };
    const ask = () => {
      clear();
      if (gone || document.hidden || stopped.current.has(key)) return;
      if (element.paused && pausedSynced) return;
      stop?.abort();
      const request = new AbortController();
      stop = request;
      subtitleSync(askId, askFile, askSource, element.currentTime, askAudio, request.signal).then(
        (result) => {
          if (gone || request.signal.aborted) return;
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
          if (gone || request.signal.aborted) return;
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
      if (gone || stopped.current.has(key)) return;
      stop?.abort();
      stop = null;
      clear();
      if (document.hidden) return;
      pausedSynced = false;
      timer = window.setTimeout(ask, 1000);
    };
    const play = () => {
      if (gone || !pausedSynced) return;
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
      gone = true;
      clear();
      stop?.abort();
      element.removeEventListener("seeking", seeking);
      element.removeEventListener("play", play);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [key, element, active]);

  return answer?.key === key ? answer.value : null;
}

const NONE: Part[] = [];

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

/** Auto sync for `chosen`, the subtitle that shows. */
export function useAutoSync(
  element: HTMLVideoElement,
  id: string,
  file: number,
  chosen: { key: string; source: SubtitleSource | null } | null,
  audio: number | null,
): { sync: AutoSync; note: SyncNote | null; dismiss: () => void } {
  const key = chosen?.key ?? null;
  const markKey = key === null ? null : JSON.stringify([id, file, key]);

  const [preference, setPreference] = useState(() => preferences().autoSync);
  const savedMarks = useMemo(() => readMarks(id, file, key), [id, file, key]);
  const [override, setOverride] = useState<{
    markKey: string;
    undone: boolean;
    hand: HandShift | null;
  } | null>(null);
  const currentMarks = override !== null && override.markKey === markKey ? override : savedMarks;
  const { undone, hand: saved } = currentMarks;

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
  if (timing.shift !== computed.shift || timing.speed !== computed.speed) {
    timing = computed === OWN ? OWN : { shift: computed.shift, speed: computed.speed };
    timingRef.current = timing;
  }

  const at = element.currentTime;
  const moved = at - written(at, timing, 0);
  const hand = handShift(saved, timing, at);

  const [changedState, setChangedState] = useState<{
    key: string;
    value: { at: number };
  } | null>(null);
  const [noteState, setNoteState] = useState<{ key: string | null; note: SyncNote | null } | null>(null);
  const changed = changedState && changedState.key === markKey ? changedState.value : null;
  const noteKey = on ? markKey : null;
  const note = noteState && noteState.key === noteKey ? noteState.note : null;

  const [, forceRender] = useState(0);
  const lastSeek = useRef(-Infinity);
  const savedRef = useRef(saved);
  savedRef.current = saved;
  const handRef = useRef(hand);
  handRef.current = hand;
  const handTrace = useRef<{ hand: number; saved: HandShift | null } | null>(null);

  const tracking = useRef<{
    key: string | null;
    on: boolean;
    timing: Timing;
    first: boolean;
  } | null>(null);

  useEffect(() => {
    const prev = tracking.current;
    const same = prev !== null && prev.key === markKey && prev.on === on;
    if (!same) {
      tracking.current = { key: markKey, on, timing, first: true };
      setNoteState(null);
      if (prev === null || prev.key !== markKey) {
        setChangedState(null);
        setOverride(null);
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
    const jumped = !prev.first && Date.now() - lastSeek.current < 2000;
    if (movedBySelf) setChangedState({ key: markKey!, value: { at: time } });
    const next = syncNote({ before, now, at: time, first: prev.first, jumped, handBefore, handNow: hand });
    if (next !== null) setNoteState({ key: markKey, note: next });
    tracking.current = { key: markKey, on, timing, first: false };
  }, [markKey, on, casting, timing, parts, element, hand, saved]);

  useEffect(() => {
    const stop = new AbortController();
    const follow = () => {
      const time = element.currentTime;
      const next = parts.length === 0 ? OWN : timingAt(parts, time);
      const current = timingRef.current;
      if (
        next.shift !== current.shift ||
        next.speed !== current.speed ||
        handShift(savedRef.current, next, time) !== handRef.current
      ) {
        forceRender((n) => n + 1);
      }
    };
    const seeking = () => {
      lastSeek.current = Date.now();
      follow();
    };
    element.addEventListener("timeupdate", follow, { signal: stop.signal });
    element.addEventListener("seeking", seeking, { signal: stop.signal });
    element.addEventListener("seeked", follow, { signal: stop.signal });
    return () => stop.abort();
  }, [element, parts]);

  const setOn = useCallback(
    (value: boolean) => {
      savePreferences({ autoSync: value });
      setPreference(value);
      if (value && key !== null && markKey !== null) {
        saveAutoSyncUndone(id, file, key, false);
        setOverride({ markKey, undone: false, hand: currentMarks.hand });
      }
    },
    [id, file, key, markKey, currentMarks],
  );

  const undo = useCallback(() => {
    if (key === null || markKey === null) return;
    saveAutoSyncUndone(id, file, key, true);
    setOverride({ markKey, undone: true, hand: currentMarks.hand });
  }, [id, file, key, markKey, currentMarks]);

  const shiftBy = useCallback(
    (seconds: number) => {
      if (key === null || markKey === null) return;
      const time = element.currentTime;
      const base = handShift(currentMarks.hand, timing, time);
      const shift = Math.round((base + seconds) * 10) / 10;
      const next = shift === 0 ? null : { shift, on: timing };
      saveHandShift(id, file, key, next);
      setOverride({ markKey, undone: currentMarks.undone, hand: next });
    },
    [id, file, key, markKey, element, timing, currentMarks],
  );

  const resetHand = useCallback(() => {
    if (key === null || markKey === null) return;
    saveHandShift(id, file, key, null);
    setOverride({ markKey, undone: currentMarks.undone, hand: null });
  }, [id, file, key, markKey, currentMarks]);

  const dismiss = useCallback(() => setNoteState(null), []);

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
      changed,
      setOn,
      undo,
      shiftBy,
      resetHand,
    }),
    [on, undone, builtIn, casting, state, known, timing, moved, hand, changed, setOn, undo, shiftBy, resetHand],
  );

  return { sync, note, dismiss };
}
