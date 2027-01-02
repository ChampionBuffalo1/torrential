import { OWN, sameTiming, type HandShift, type Timing } from "../lib/storage";
import type { SubtitlePart } from "../wire";
import type { Downloaded } from "./downloaded";

export function written(video: number, timing: Timing, hand: number): number {
  return (video - hand - timing.shift) / timing.speed;
}

/** When a line written at `line` shows, the reverse of `written`. */
export function shownAt(line: number, timing: Timing, hand: number): number {
  return line * timing.speed + timing.shift + hand;
}

/** Rounded to 0.1 s, as shifts by hand are kept and shown. */
export const tenths = (seconds: number) => Math.round(seconds * 10) / 10;

/** `0.3 s later`, `2.5 s earlier`, or `Original timing`. Rounded to one decimal first. */
export function offsetText(seconds: number): string {
  const rounded = tenths(seconds);
  if (rounded === 0) return "Original timing";
  return `${Math.abs(rounded).toFixed(1)} s ${rounded > 0 ? "later" : "earlier"}`;
}

const TOLERANCE = 1e-6;
/** A built-in subtitle this close to the speech, in seconds, is right and stays as written. */
const RIGHT = 0.5;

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

/** Seconds the lines at `at` move by `timing`. */
export function movedAt(timing: Timing, at: number): number {
  return at - written(at, timing, 0);
}

/** The part that says how the lines at `at` are timed, or null. With `within`, one counts only inside its range. */
export function partAt(parts: SubtitlePart[], at: number, within = false): Timing | null {
  const near = (part: SubtitlePart | undefined) => (within ? undefined : part);
  const part =
    parts.find((part) => part.from <= at && at <= part.to) ??
    near(parts.find((part) => part.from > at && part.from <= at + 60)) ??
    near(parts.findLast((part) => part.to < at && part.to >= at - 30));
  return part ? { shift: part.shift, speed: part.speed } : null;
}

/** How to follow a subtitle that drifts. */
export interface Drift {
  /** The parts hold only inside their own range. */
  within: boolean;
  /** The timing in use already follows the drift, so a shift by hand stays on top of it. */
  going: boolean;
}

/** The timing after an answer or as the viewer moves on. Returns `saved` itself when nothing changes. */
export function follow(
  saved: HandShift | null,
  parts: SubtitlePart[],
  at: number,
  synced: boolean,
  keepWritten = false,
  drift: Drift | null = null,
): HandShift | null {
  const now = partAt(parts, at, drift?.within);
  if (now === null) return saved;
  const asWritten = saved === null || (synced && sameTiming(saved.on, OWN));
  if (keepWritten && !drift && asWritten && Math.abs(movedAt(now, at)) <= RIGHT + TOLERANCE) return saved;
  if (!synced || saved === null) {
    // A small shift by hand is taste, not a correction.
    const small = saved !== null && Math.abs(saved.shift) <= 0.2 + TOLERANCE ? saved.shift : 0;
    return { shift: small, on: now };
  }
  // Less than this is not worth moving the lines.
  const least = drift ? 0.15 : 0.3;
  if (Math.abs(movedAt(now, at) - movedAt(saved.on, at)) <= least + TOLERANCE) return saved;
  return { shift: drift?.going ? saved.shift : handShift(saved, now, at), on: now };
}

/** Seconds the lines at `at` move in all, by the timing found and by hand. */
export function shiftedAt(saved: HandShift | null, at: number): number {
  return saved === null ? 0 : movedAt(saved.on, at) + saved.shift;
}

/** What the engine was asked last, and what there was to hear. Times in video seconds. */
export interface Asked {
  at: number;
  near: number;
  /** All the sound the engine listens to here was on disk. */
  full: boolean;
  ahead: number;
  synced: boolean;
  more: boolean;
  heardTo: number;
  /** Enough sound ahead was on disk to tell whether the subtitle drifts. */
  tells: boolean;
  /** The engine could tell whether it drifts. */
  told: boolean;
}

/** The player now. */
export interface Place {
  at: number;
  near: number;
  full: boolean;
  ahead: number;
  duration: number;
  synced: boolean;
  paused: boolean;
  tells: boolean;
}

/** Whether asking the engine again can tell something new. */
export function worthAsking(last: Asked | null, now: Place): boolean {
  if (last === null) return true;
  // Sound on disk is still unheard.
  if (last.more) return true;
  // Not sure yet: one more 30 s piece the engine can hear, or the last one. They arrive while paused too.
  if (!now.synced && (now.near - last.near >= 30 || (now.full && !last.full))) return true;
  // Enough sound has arrived to tell whether the subtitle drifts.
  if (!last.told && !last.tells && now.tells) return true;
  // Paused: nothing else changes.
  if (now.paused) return false;
  // The first sure look was a narrow one.
  if (!last.synced && now.synced) return true;
  // Not sure yet: a minute further on.
  if (!now.synced) return Math.abs(now.at - last.at) >= 60;
  // Synced: 2 minutes further on.
  if (Math.abs(now.at - last.at) >= 120) return true;
  // Sound runs out within 2 minutes, 30 s more arrived, not near the end.
  return last.heardTo - now.at < 120 && now.ahead - last.ahead >= 30 && last.heardTo < now.duration - 30;
}

/** Seconds of the video on disk from `from` up to `to`. */
export function onDisk(downloaded: Downloaded, duration: number, from: number, to: number): number {
  if (duration <= 0 || downloaded.length === 0) return 0;
  const start = Math.max(0, Math.min(duration, from));
  const end = Math.max(0, Math.min(duration, to));
  const run = duration / downloaded.length;
  let seconds = 0;
  for (let i = 0; i < downloaded.length; i++) {
    const runStart = i * run;
    const runEnd = runStart + run;
    const overlap = Math.min(end, runEnd) - Math.max(start, runStart);
    if (overlap > 0) seconds += overlap * (downloaded[i] ?? 0);
  }
  return seconds;
}
