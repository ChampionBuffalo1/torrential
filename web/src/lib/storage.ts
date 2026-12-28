// What the app remembers in this browser: where each video stopped for the person signed in, and
// how the player was set.

import { FINISHED_SHARE, FINISHED_WITHIN } from "../wire";
import { isIncognito } from "./incognito";

export interface Position {
  id: string;
  file: number;
  /** The release name and the file's path, to list it without asking the engine. */
  name: string;
  path: string;
  /** Seconds. */
  time: number;
  duration: number;
  finished: boolean;
  /** Unix milliseconds of the last update. */
  at: number;
}

/** How subtitle text is set off from the picture behind it. */
export type SubtitleBacking = "shadow" | "outline" | "box";

export interface SubtitleStyle {
  /** A multiple of the normal size. */
  scale: number;
  backing: SubtitleBacking;
  /** How far the lines sit above the bottom edge, as a percentage of the picture's height. */
  lift: number;
}

/** What the player does in a title's recap, intro and credits: offer a Skip button, skip by itself with Undo, or nothing. */
export type SkipMode = "button" | "auto" | "off";

export interface Preferences {
  volume: number;
  muted: boolean;
  speed: number;
  /** An ISO 639-1 code such as `en`, or null for subtitles off. */
  subtitles: string | null;
  subtitleStyle: SubtitleStyle;
  /** The time readout counts down to the end instead of showing the length. */
  showRemaining: boolean;
  skip: SkipMode;
  /** Move subtitle lines onto the speech. */
  autoSync: boolean;
}

const POSITIONS = "torrential:positions";
const PREFERENCES = "torrential:preferences";
const OFFSETS = "torrential:subtitle-offsets";
const UNDONE = "torrential:auto-sync-undone";
/** What `forgetHistory` sends. */
export const HISTORY_FORGOTTEN = "torrential:history-forgotten";
const KEPT = 200;
export const SUBTITLE_STYLE: SubtitleStyle = { scale: 1, backing: "shadow", lift: 7 };
const DEFAULTS: Preferences = {
  volume: 1,
  muted: false,
  speed: 1,
  subtitles: null,
  subtitleStyle: SUBTITLE_STYLE,
  showRemaining: false,
  skip: "auto",
  autoSync: false,
};

function read<T>(key: string, fallback: T): T {
  try {
    const text = localStorage.getItem(key);
    return text ? (JSON.parse(text) as T) : fallback;
  } catch {
    return fallback;
  }
}

function write(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Private windows and full storage refuse writes. Playback goes on without memory.
  }
}

function remove(key: string): void {
  try {
    localStorage.removeItem(key);
  } catch {
    // Storage that refuses this kept nothing.
  }
}

/** The person signed in, whose history the keys below hold. */
let person = "";
const mine = (key: string) => `${key}:${person}`;

/** Keeps history for the person with `id`, and drops what this browser kept before accounts, which was no one's. */
export function keepHistoryFor(id: string): void {
  person = id;
  [POSITIONS, OFFSETS].forEach(remove);
}

/** Forgets the history this browser keeps for the person signed in. */
export function forgetHistory(): void {
  [POSITIONS, OFFSETS, UNDONE].map(mine).forEach(remove);
  dispatchEvent(new Event(HISTORY_FORGOTTEN));
}

const key = (id: string, file: number) => `${id}:${file}`;

export function position(id: string, file: number): Position | null {
  return read<Record<string, Position>>(mine(POSITIONS), {})[key(id, file)] ?? null;
}

/** Newest first. */
export function positions(): Position[] {
  return Object.values(read<Record<string, Position>>(mine(POSITIONS), {})).sort((a, b) => b.at - a.at);
}

/** The last seconds of a video are credits, so stopping there counts as finishing it. */
export function isFinished(time: number, duration: number): boolean {
  return duration > 0 && duration - time <= Math.max(FINISHED_WITHIN, duration * FINISHED_SHARE);
}

export function savePosition(entry: Omit<Position, "finished" | "at">): void {
  if (isIncognito()) return;
  const all = read<Record<string, Position>>(mine(POSITIONS), {});
  all[key(entry.id, entry.file)] = { ...entry, finished: isFinished(entry.time, entry.duration), at: Date.now() };
  const newest = Object.entries(all)
    .sort(([, a], [, b]) => b.at - a.at)
    .slice(0, KEPT);
  write(mine(POSITIONS), Object.fromEntries(newest));
}

export function forgetPosition(id: string, file: number): void {
  const all = read<Record<string, Position>>(mine(POSITIONS), {});
  delete all[key(id, file)];
  write(mine(POSITIONS), all);
}

export function preferences(): Preferences {
  const stored = read<Partial<Preferences>>(PREFERENCES, {});
  return { ...DEFAULTS, ...stored, subtitleStyle: { ...SUBTITLE_STYLE, ...stored.subtitleStyle } };
}

export function savePreferences(change: Partial<Preferences>): void {
  write(PREFERENCES, { ...preferences(), ...change });
}

/** How a subtitle's written times map to the video: a line written at `t` shows at `t * speed + shift`. */
export interface Timing {
  shift: number;
  speed: number;
}
/** The subtitle's own timing. */
export const OWN: Timing = { shift: 0, speed: 1 };
export function sameTiming(a: Timing, b: Timing): boolean {
  return a.shift === b.shift && a.speed === b.speed;
}
/**
 * The timing Auto sync found for a subtitle (`on`, its own when it found none)
 * and the seconds the viewer added by hand (`shift`).
 */
export interface HandShift {
  shift: number;
  on: Timing;
  /** The engine was not sure of `on` when this was stored. */
  unsure?: true;
}

function saveEntry<T>(storageKey: string, name: string, value: T | null): void {
  const all = read<Record<string, T>>(mine(storageKey), {});
  // Insertion order is age order, so re-adding keeps the newest KEPT.
  delete all[name];
  if (value !== null) all[name] = value;
  write(mine(storageKey), Object.fromEntries(Object.entries(all).slice(-KEPT)));
}

export function savedHandShift(id: string, file: number, track: string): HandShift | null {
  const entry = read<Record<string, HandShift | number>>(mine(OFFSETS), {})[`${id}:${file}:${track}`];
  if (entry === undefined) return null;
  return typeof entry === "number" ? { shift: entry, on: OWN } : entry;
}

export function saveHandShift(id: string, file: number, track: string, hand: HandShift | null): void {
  const keep = hand !== null && (hand.shift !== 0 || !sameTiming(hand.on, OWN));
  saveEntry(OFFSETS, `${id}:${file}:${track}`, keep ? hand : null);
}

export function autoSyncUndone(id: string, file: number, track: string): boolean {
  return read<Record<string, true>>(mine(UNDONE), {})[`${id}:${file}:${track}`] === true;
}

export function saveAutoSyncUndone(id: string, file: number, track: string, undone: boolean): void {
  saveEntry(UNDONE, `${id}:${file}:${track}`, undone ? true : null);
}
