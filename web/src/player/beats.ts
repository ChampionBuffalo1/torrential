import { playing as sendBeat } from "../api";
import type { LiveState } from "../wire";

/** How often a web player reports where it is while a video plays. */
export const BEAT_EVERY_MS = 10_000;

/** What the video element is doing. `playing` says the video has played at all. */
export interface Signals {
  paused: boolean;
  ended: boolean;
  waiting: boolean;
  playing: boolean;
  seeking: boolean;
}

/** The state to report, or null before the video first plays, when nothing goes out. */
export function beatState({ paused, ended, waiting, playing, seeking }: Signals): LiveState | null {
  if (!playing) return null;
  if (ended || paused) return "paused";
  if (seeking) return "playing";
  if (waiting) return "buffering";
  return "playing";
}

/** What the player plays and how the site knows it. */
export interface BeatSource {
  /** A `VideoRef`, or the infohash of a link play. */
  video: string;
  /** A word this tab made up for the video it plays. */
  tab: string;
  /** Seconds, as the resume place has it. The element's own time is back at 0 once its source goes. */
  position: () => number;
  /** Seconds, or null until known. */
  duration: () => number | null;
}

const EVENTS = [
  "loadedmetadata",
  "loadeddata",
  "canplay",
  "canplaythrough",
  "emptied",
  "play",
  "playing",
  "pause",
  "waiting",
  "stalled",
  "seeking",
  "seeked",
  "timeupdate",
  "ended",
] as const;

/**
 * Reports a video's live state on every change, every 10 s while it plays, and `closed` when the
 * page hides or the player goes. Nothing goes out before the video first plays, and a failed beat
 * is ignored. Returns the function that stops it.
 */
export function watchBeats(element: HTMLVideoElement, source: BeatSource): () => void {
  let started = false;
  let last: LiveState | "closed" | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const stop = new AbortController();

  const now = (): LiveState | null =>
    beatState({
      paused: element.paused,
      ended: element.ended,
      waiting: !element.ended && element.readyState < HTMLMediaElement.HAVE_FUTURE_DATA,
      playing: started,
      seeking: element.seeking,
    });

  const send = (state: LiveState | "closed") => {
    void sendBeat({
      video: source.video,
      tab: source.tab,
      state,
      position: source.position(),
      duration: source.duration(),
    }).catch(() => {});
  };

  const next = () => {
    clearTimeout(timer);
    timer = setTimeout(tick, BEAT_EVERY_MS);
  };

  const report = (state: LiveState, force: boolean) => {
    if (!force && state === last) return;
    last = state;
    send(state);
    next();
  };

  const tick = () => {
    clearTimeout(timer);
    const state = now();
    if (state === null) return;
    report(state, true);
  };

  const changed = (event: Event) => {
    if (event.type === "playing") started = true;
    const state = now();
    if (state !== null) report(state, false);
  };

  const hide = () => {
    if (last === null || last === "closed") return;
    clearTimeout(timer);
    last = "closed";
    send("closed");
  };

  const show = () => {
    if (last !== "closed") return;
    const state = now();
    if (state !== null) report(state, false);
  };

  for (const name of EVENTS) element.addEventListener(name, changed, { signal: stop.signal });
  addEventListener("pagehide", hide, { signal: stop.signal });
  addEventListener("pageshow", show, { signal: stop.signal });
  return () => {
    hide();
    stop.abort();
    clearTimeout(timer);
  };
}
