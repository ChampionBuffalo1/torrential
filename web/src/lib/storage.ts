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
}

const POSITIONS = "torrential:positions";
const PREFERENCES = "torrential:preferences";
const OFFSETS = "torrential:subtitle-offsets";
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
  [POSITIONS, OFFSETS].map(mine).forEach(remove);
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

/**
 * How many seconds later than written a subtitle track shows, for one video file. Negative is
 * earlier. `track` is the track's key in the subtitle menu.
 */
export function subtitleOffset(id: string, file: number, track: string): number {
  return read<Record<string, number>>(mine(OFFSETS), {})[`${id}:${file}:${track}`] ?? 0;
}

export function saveSubtitleOffset(id: string, file: number, track: string, seconds: number): void {
  const all = read<Record<string, number>>(mine(OFFSETS), {});
  const name = `${id}:${file}:${track}`;
  // Insertion order is age order, so re-adding keeps the newest KEPT.
  delete all[name];
  if (seconds !== 0) all[name] = seconds;
  write(mine(OFFSETS), Object.fromEntries(Object.entries(all).slice(-KEPT)));
}
