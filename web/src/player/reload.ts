/**
 * What a stream does after a fatal error, before the person sees one. A page refresh plays on
 * after almost every such error, since it opens a new play where the video was, so this does the
 * same by itself, and shows the error only when reloading does not help.
 */
export interface Failures {
  /** hls.js recovered from a media error since the last clean stretch. It gets one try per stretch. */
  recovered: boolean;
  /** When each recent silent reload happened, in milliseconds, oldest first. */
  reloads: number[];
  /** When the latest fatal error happened, in milliseconds. Null before the first. */
  last: number | null;
}

/** A fatal error, as `onFatal` takes it. */
export interface Fatal {
  /** Milliseconds, from any steady clock. */
  now: number;
  /** A media error, which hls.js can try to recover from without a new play. */
  media: boolean;
}

export type Step =
  /** Ask hls.js to recover from the media error. */
  | { kind: "recover" }
  /** Open the stream again as a new play at the playhead, without a word. `n` counts from 1 to `RELOADS`. */
  | { kind: "reload"; n: number }
  /** Reloading did not help: show the error. */
  | { kind: "fail" };

/** Silent reloads within `RELOAD_WINDOW_MS` before the error shows. A stream that fails this often is not coming back. */
export const RELOADS = 3;
/** The stretch `RELOADS` counts over. */
export const RELOAD_WINDOW_MS = 120_000;
/** Playback without a fatal error this long starts over, so a rare error an hour later recovers like the first. */
export const CLEAN_MS = 120_000;

export const NO_FAILURES: Failures = { recovered: false, reloads: [], last: null };

/** The step to take after a fatal error, and the failures with it counted. */
export function onFatal(state: Failures, { now, media }: Fatal): [Failures, Step] {
  const clean = state.last !== null && now - state.last >= CLEAN_MS;
  const { recovered, reloads: before } = clean ? NO_FAILURES : state;
  const reloads = before.filter((at) => now - at < RELOAD_WINDOW_MS);
  if (media && !recovered) return [{ recovered: true, reloads, last: now }, { kind: "recover" }];
  if (reloads.length >= RELOADS) return [{ recovered, reloads, last: now }, { kind: "fail" }];
  return [
    { recovered, reloads: [...reloads, now], last: now },
    { kind: "reload", n: reloads.length + 1 },
  ];
}
