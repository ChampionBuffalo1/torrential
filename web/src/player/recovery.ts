import type { ApiError } from "../api";

/** Whether the playing source still serves the playhead. Only title sessions leave `watching`. */
export type Recovery =
  | {
      kind: "watching";
      /** How long the video has frozen of late, in milliseconds, and when it last did. */
      froze?: { for: number; until: number };
    }
  /** Waiting, under 1 s buffered ahead, and no bytes arriving, since `since` (milliseconds). Freezes shortly before put it earlier. */
  | { kind: "suspect"; since: number }
  /**
   * Asked the engine for the next source, at `at` seconds into the video. The current source keeps playing. One that
   * `stalled` may still come back, so nothing of a lower resolution takes over from it, as it does from one that failed.
   * One whose `index` never came has not played at all, so any source that plays is better.
   */
  | { kind: "switching"; at: number; stalled: boolean; index?: true }
  /** No other source plays. Keep waiting on this one, and say so. */
  | { kind: "exhausted"; error: ApiError; stalled: boolean };

export type RecoveryEvent =
  /** What the player sees, about once a second. */
  | {
      type: "sample";
      /** Milliseconds, from any steady clock. */
      now: number;
      /** The playhead, in seconds. */
      time: number;
      /** The video waits for data to go on. */
      waiting: boolean;
      /** Seconds buffered ahead of the playhead. */
      ahead: number;
      /** The download receives bytes, or has them all. */
      receiving: boolean;
      /** The download stopped with an error. */
      failed: boolean;
      /** How long the video has waited for only its keyframe index, in milliseconds. */
      indexLate?: number;
    }
  /** Another source plays, from the playhead. */
  | { type: "playing" }
  /** The engine found no other source that plays. */
  | { type: "failed"; error: ApiError }
  /** The person chose another source themselves. */
  | { type: "chosen" }
  /** The person asks to look for another source again. */
  | { type: "retry"; now: number };

/** A source that kept the video waiting this long in all, with nothing buffered and no bytes arriving, has stalled. */
const STALLED_MS = 60_000;
/** A source whose keyframe index has not come in this long gives way to another. Longer than the engine's `INDEX_WAIT`. */
export const INDEX_LIMIT_MS = 28_000;
/** A freeze adds to those before it when the video played for less than this in between. */
const RECENT_MS = 180_000;
/** Less than this many seconds ahead of the playhead is nothing to play. */
const STARVED_S = 1;

export const WATCHING: Recovery = { kind: "watching" };

/** How long the video has frozen of late, in milliseconds. */
function frozen({ froze }: Extract<Recovery, { kind: "watching" }>, now: number): number {
  return froze && now - froze.until < RECENT_MS ? froze.for : 0;
}

/** The next state. An event that changes nothing returns `state` itself. */
export function recover(state: Recovery, event: RecoveryEvent): Recovery {
  switch (event.type) {
    case "sample": {
      const starved = event.waiting && event.ahead < STARVED_S && !event.receiving;
      const noIndex = (event.indexLate ?? 0) >= INDEX_LIMIT_MS;
      switch (state.kind) {
        case "watching":
          if (event.failed) return { kind: "switching", at: event.time, stalled: false };
          if (noIndex) return { kind: "switching", at: event.time, stalled: false, index: true };
          return starved ? { kind: "suspect", since: event.now - frozen(state, event.now) } : state;
        case "suspect":
          if (event.failed) return { kind: "switching", at: event.time, stalled: false };
          if (noIndex) return { kind: "switching", at: event.time, stalled: false, index: true };
          if (!starved) return { kind: "watching", froze: { for: event.now - state.since, until: event.now } };
          return event.now - state.since >= STALLED_MS ? { kind: "switching", at: event.time, stalled: true } : state;
        case "switching":
          if (event.failed && state.stalled) return { ...state, stalled: false };
          // This source plays on again, so the search for another ends.
          return event.failed || event.waiting || event.ahead < STARVED_S ? state : WATCHING;
        case "exhausted":
          if (event.failed && state.stalled) return { kind: "switching", at: event.time, stalled: false };
          // Bytes arriving again mean this source came back by itself.
          // Without its index it still cannot play, and every other source was just tried.
          return event.receiving && !noIndex ? WATCHING : state;
      }
    }
    case "playing":
      return state.kind === "switching" ? WATCHING : state;
    case "failed":
      return state.kind === "switching" ? { kind: "exhausted", error: event.error, stalled: state.stalled } : state;
    case "chosen":
      return WATCHING;
    case "retry":
      return state.kind === "exhausted" ? { kind: "suspect", since: event.now - STALLED_MS } : state;
  }
}
