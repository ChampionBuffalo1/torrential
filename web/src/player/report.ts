import type { ErrorData } from "hls.js";
import { reportPlayer } from "../api";

/** Lines one play sends in `WINDOW_MS` at most, as many as the engine writes. A loop of errors stops here. */
const LINES = 20;
const WINDOW_MS = 60_000;

/** Why hls.js gave up on what it loaded, in its own words, with the segment it was. */
export function why(data: ErrorData): string {
  const reason = data.error?.message || data.reason || data.details;
  const sn = data.frag?.sn;
  if (sn === undefined) return reason;
  return `${reason} (${sn === "initSegment" ? "init segment" : `segment ${sn}`})`;
}

/** One line about an hls.js error: whether it ends playback, its type and details, why, and where. */
export function describe(data: ErrorData): string {
  const url = data.frag?.url ?? data.url;
  // The path names the play, the rendition and the segment. The query adds nothing to that.
  const path = url?.replace(/^[a-z]+:\/\/[^/]*/i, "").split("?")[0];
  return `${data.fatal ? "fatal" : "retried"} ${data.type} ${data.details}: ${why(data)}${path ? ` at ${path}` : ""}`;
}

/** Tells the engine's log, and the console, what happens to a play's stream. */
export class StreamLog {
  private play: string | null = null;
  private since = 0;
  private sent = 0;

  say(play: string, message: string, now = Date.now()): void {
    console.warn(`player ${play}: ${message}`);
    if (play !== this.play || now - this.since >= WINDOW_MS) {
      this.play = play;
      this.since = now;
      this.sent = 0;
    }
    this.sent += 1;
    if (this.sent <= LINES) reportPlayer(play, message);
  }
}
