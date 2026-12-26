import Hls, { ErrorDetails, ErrorTypes, Events, type ErrorData, type HlsConfig, type LoaderConfig } from "hls.js";
import { type ApiError, errorOf, hlsUrl, mediaErrorCode, STREAM_ENDED_EARLY, STREAM_FAILED } from "../api";
import type { HlsPlayer } from "./plan";
import { type Failures, NO_FAILURES, onFatal, RELOADS } from "./reload";
import { describe, StreamLog, why } from "./report";

/**
 * `play` names an HLS stream's play, which a person can quote from the stats panel in a report. `opening` is set until
 * the engine answers with the stream's playlist, for which it needs the file's keyframe index.
 */
export type SourceState =
  { kind: "streaming"; play?: string; opening?: true } | { kind: "failed"; error: ApiError; play?: string };

/** Feeds one file to a video element. The element's own events say when it plays, waits, or ends. */
export interface Source {
  /** Plays audio track `stream` of the file, or the file's own choice when undefined. */
  hear(stream: number | undefined): void;
  destroy(): void;
}

export type OnState = (state: SourceState) => void;

const MEDIA_ERRORS: Record<number, string> = {
  1: "Playback was stopped.",
  2: "The connection to the engine was lost while reading the video.",
  3: "The browser could not decode this video.",
  4: "The browser cannot play this file.",
};

function mediaError(element: HTMLVideoElement): ApiError {
  const code = element.error?.code ?? 0;
  return { code: mediaErrorCode(code), message: MEDIA_ERRORS[code] ?? "The video stopped with an unknown error." };
}

/**
 * Starts a freshly loaded element at `at` seconds. Setting the time before the element has
 * metadata shows the right position at once where the browser keeps it, and WebKit forgets it,
 * so it is set again when the metadata arrives.
 */
function beginAt(element: HTMLVideoElement, at: number, signal: AbortSignal, onDone?: () => void): void {
  if (at > 0) element.currentTime = at;
  element.addEventListener(
    "loadedmetadata",
    () => {
      if (at > 0 && Math.abs(element.currentTime - at) > 0.25) element.currentTime = at;
      onDone?.();
    },
    { once: true, signal },
  );
}

/** The browser reads the file itself. Seeking is a Range request, which the engine fetches first. */
export class DirectSource implements Source {
  private readonly stop = new AbortController();

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly url: string,
    start: number,
    private readonly onState: OnState,
  ) {
    element.addEventListener("error", () => onState({ kind: "failed", error: mediaError(element) }), {
      signal: this.stop.signal,
    });
    this.open(start);
  }

  /** The browser plays the file's own track. Another one needs HLS, which `plan` picks instead. */
  hear(): void {}

  private open(at: number): void {
    // A file the browser reads itself can go to an AirPlay screen. A Media Source cannot.
    this.element.disableRemotePlayback = false;
    this.element.src = this.url;
    beginAt(this.element, at, this.stop.signal);
    this.onState({ kind: "streaming" });
  }

  destroy(): void {
    this.stop.abort();
    this.element.removeAttribute("src");
    this.element.load();
  }
}

export interface HlsOptions {
  id: string;
  file: number;
  /** Seconds, when the file states it. */
  duration: number | null;
  video: "copy" | "h264";
  /** The audio stream to hear. Undefined means the file's own choice. */
  audio: number | undefined;
  start: number;
  player: HlsPlayer;
}

/** Seconds buffered ahead of the playhead. */
const BUFFER_AHEAD = 60;
/**
 * Seconds buffered ahead while the person is still seeking: about a segment. Filling BUFFER_AHEAD
 * after every jump fetches a burst of segments that a proxy's rate limit can take for a crawler.
 */
export const SEEK_AHEAD = 10;
/** Quiet after the last seek before the buffer fills to BUFFER_AHEAD again. */
export const SETTLE_MS = 3000;
/** Bytes buffered at most, whatever BUFFER_AHEAD allows. Firefox and Chrome refuse past 150 MB. */
const BUDGET = 80_000_000;
/** Seconds kept behind the playhead, so a short seek back needs nothing from the engine, which keeps only what is ahead. */
const BUFFER_BEHIND = 60;
/** A segment, or the playlist before the first one, can wait on pieces the torrent has not downloaded yet. */
const ENGINE_WAIT_MS = 120_000;
/** A starting point not reached by then is given up, as after a seek of the person's own. */
const TARGET_MS = 15_000;
/** The engine answered that a file is not ready after this long: it waited for the file, which its next try may get. */
const WAITED_MS = 10_000;
/** The pause before asking again for a file the engine said at once is not ready. */
export const NOT_READY_MS = 5000;
/** Longest playback stays paused for another audio track to start. */
export const AUDIO_SWITCH_MS = 5000;
/** The engine ended the stream this close to the stated duration: the file is a little shorter than it says. */
const NEAR_END = 60;

const RETRY = { maxNumRetry: 3, retryDelayMs: 1000, maxRetryDelayMs: 8000 };
const PATIENT: LoaderConfig = {
  maxTimeToFirstByteMs: ENGINE_WAIT_MS,
  maxLoadTimeMs: ENGINE_WAIT_MS,
  timeoutRetry: RETRY,
  errorRetry: RETRY,
};

export const HLS_CONFIG: Partial<HlsConfig> = {
  maxBufferLength: BUFFER_AHEAD,
  maxMaxBufferLength: BUFFER_AHEAD,
  maxBufferSize: BUDGET,
  backBufferLength: BUFFER_BEHIND,
  fragLoadPolicy: { default: PATIENT },
  manifestLoadPolicy: { default: PATIENT },
  playlistLoadPolicy: { default: PATIENT },
};

/**
 * Where hls.js lists the audio track at stream `stream` of the file, or -1. The engine names each
 * track's playlist `audio/<stream>.m3u8`.
 */
export function audioTrackOf(tracks: readonly { url: string }[], stream: number): number {
  return tracks.findIndex((track) => track.url.split("?")[0]!.endsWith(`/audio/${stream}.m3u8`));
}

/** The engine keeps one ffmpeg for each play, named by the player. */
export function playId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(8));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * Plays a file the browser cannot read itself, as HLS the engine converts: with hls.js into a Media
 * Source buffer, or where there is none, by the browser itself. The playlist starts players at the
 * keyframe at or before `start`, and this moves on to `start` once that stretch has arrived.
 *
 * Each audio track is a rendition of its own, so hls.js changes track without opening the stream
 * again. Playback pauses while the chosen track loads, so the old one never plays on.
 *
 * A fatal error first gets what a page refresh does: the stream opened again, as a new play, where
 * the playhead is (see `reload.ts`). The person sees the error only when that keeps failing.
 */
export class HlsSource implements Source {
  private readonly stop = new AbortController();
  /** Ends what belongs to the stream open now: its playlist request, and the browser's error listener. */
  private run = new AbortController();
  private hls: Hls | null = null;
  private failed = false;
  /** Where the person was, until playback is there. */
  private target: number | null;
  /** When the stream open now was opened. */
  private opened = Date.now();
  /** Why no more video will come, reported once playback has used what is buffered. */
  private shortfall: ApiError | null = null;
  /** The play of the stream open now. Each silent reload opens a new one. */
  private play = playId();
  private failures: Failures = NO_FAILURES;
  private readonly log = new StreamLog();
  /** The audio track to hear, which the stream opens with. */
  private audio: number | undefined;
  private settling?: ReturnType<typeof setTimeout>;
  /** Set while playback is paused for an audio switch, until its track is ready or the wait gives up. */
  private audioWait: { timer: ReturnType<typeof setTimeout>; token: number } | null = null;
  private audioTokens = 0;

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly options: HlsOptions,
    private readonly onState: OnState,
    private readonly onAudioTimeout?: () => void,
    private readonly onAudioSwitch?: (switching: boolean) => void,
  ) {
    this.target = options.start > 0 ? options.start : null;
    this.audio = options.audio;
    const { signal } = this.stop;
    element.addEventListener("progress", () => this.reachTarget(), { signal });
    element.addEventListener("waiting", () => this.reportShortfall(), { signal });
    element.addEventListener("seeking", () => this.holdBuffer(), { signal });
    void this.open(options.start, false);
  }

  hear(stream: number | undefined): void {
    if (stream === this.audio) return;
    const playing = !this.element.paused && !this.element.ended;
    this.audio = stream;
    // The browser's own HLS has no track switch this can drive, so it opens the stream again.
    if (!this.hls) {
      const token = this.waitForAudio(playing);
      const resume = playing || token !== null ? true : undefined;
      return this.restart(`audio to stream ${stream ?? "default"}: reopen`, resume, token ?? undefined);
    }
    this.say(`audio to stream ${stream ?? "default"}`);
    this.waitForAudio(playing);
    this.pickAudio();
  }

  /** Pauses playback for an audio switch, unless one is already waiting, and gives the wait up after AUDIO_SWITCH_MS. */
  private waitForAudio(playing: boolean): number | null {
    if (this.audioWait) {
      if (playing) this.element.pause();
      return this.audioWait.token;
    }
    if (!playing) return null;
    this.element.pause();
    this.audioTokens += 1;
    const token = this.audioTokens;
    const timer = setTimeout(() => this.audioTimedOut(token), AUDIO_SWITCH_MS);
    this.audioWait = { timer, token };
    this.onAudioSwitch?.(true);
    return token;
  }

  private clearAudioWait(): void {
    if (!this.audioWait) return;
    clearTimeout(this.audioWait.timer);
    this.audioWait = null;
    this.onAudioSwitch?.(false);
  }

  private audioTimedOut(token: number): void {
    if (this.audioWait?.token !== token) return;
    this.clearAudioWait();
    if (!this.element.paused && !this.element.ended) return;
    this.say("audio switch timed out");
    this.onAudioTimeout?.();
  }

  /** hls.js buffered the chosen track at the playhead. */
  private onAudioSwitched(id: number): void {
    const { hls, audioWait } = this;
    if (!audioWait || !hls) return;
    const wanted = audioTrackOf(hls.audioTracks, this.audio ?? -1);
    if (wanted === -1 || id !== wanted) return;
    this.clearAudioWait();
    // Seeking drops frames the element decoded from the old track before the switch.
    this.element.currentTime += 0.001;
    this.element.play().catch(() => {});
  }

  destroy(): void {
    clearTimeout(this.settling);
    this.clearAudioWait();
    this.stop.abort();
    this.run.abort();
    this.hls?.destroy();
    this.hls = null;
    this.element.removeAttribute("src");
    this.element.load();
  }

  /** Opens the stream of `this.play` at `at` seconds, and plays it when `resume`, if the audio switch wait still `audioToken`. */
  private async open(at: number, resume: boolean, audioToken?: number): Promise<void> {
    const { signal } = this.run;
    const { id, file, video, player } = this.options;
    const url = hlsUrl(id, file, { play: this.play, t: at, audio: this.audio, video });
    this.onState({ kind: "streaming", play: this.play, opening: true });
    // The engine says why it cannot stream, as for a missing audio track. A player only reports a status.
    try {
      const response = await fetch(url, { signal });
      if (!response.ok) throw await errorOf(response);
      await response.text();
    } catch (error) {
      if (signal.aborted) return;
      const failure = asApiError(error);
      // The file is not ready to play yet, as while its index downloads, so this asks again.
      return failure.code === "interrupted" ? this.askAgain(failure) : this.fail(failure);
    }
    if (signal.aborted) return;
    this.onState({ kind: "streaming", play: this.play });
    if (player === "native") {
      // The browser's own HLS can go to an AirPlay screen.
      this.element.disableRemotePlayback = false;
      this.element.addEventListener("error", () => this.onNativeError(), { signal });
      this.element.src = url;
    } else {
      // An iPhone's managed Media Source only opens with remote playback ruled out.
      this.element.disableRemotePlayback = true;
      const hls = (this.hls = new Hls(HLS_CONFIG));
      hls.on(Events.ERROR, (_, data) => this.onError(data));
      hls.on(Events.FRAG_BUFFERED, () => this.reachTarget());
      // A track picked before hls.js listed the tracks.
      hls.on(Events.AUDIO_TRACKS_UPDATED, () => this.pickAudio());
      hls.on(Events.AUDIO_TRACK_SWITCHED, (_, data) => this.onAudioSwitched(data.id));
      hls.loadSource(url);
      hls.attachMedia(this.element);
    }
    // A new source pauses the element. A browser that refuses to play without a click keeps the play button.
    if (resume) {
      if (audioToken !== undefined && this.audioWait?.token !== audioToken) return;
      this.clearAudioWait();
      this.element.play().catch(() => {});
    }
  }

  /** Moves to where the person was once it is buffered. */
  private reachTarget(): void {
    const { target, element } = this;
    if (target === null) return;
    if (Date.now() - this.opened > TARGET_MS) return void (this.target = null);
    const { buffered } = element;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= target + 0.1 && target < buffered.end(i)) {
        this.target = null;
        if (Math.abs(element.currentTime - target) > 0.3) element.currentTime = target;
        return;
      }
    }
  }

  /** Buffers only SEEK_AHEAD until seeking has stopped for SETTLE_MS, so each jump fetches about one segment. */
  private holdBuffer(): void {
    this.bufferAhead(SEEK_AHEAD);
    clearTimeout(this.settling);
    this.settling = setTimeout(() => this.bufferAhead(BUFFER_AHEAD), SETTLE_MS);
  }

  /** hls.js reads its config each time it picks what to load. The byte budget can raise the length up to the cap, so both change. */
  private bufferAhead(seconds: number): void {
    if (!this.hls) return;
    this.hls.config.maxBufferLength = seconds;
    this.hls.config.maxMaxBufferLength = seconds;
  }

  /** Has hls.js play `this.audio`, once it lists that track. */
  private pickAudio(): void {
    const { hls, audio } = this;
    if (!hls || audio === undefined) return;
    const index = audioTrackOf(hls.audioTracks, audio);
    if (index !== -1 && index !== hls.audioTrack) hls.audioTrack = index;
  }

  private onError(data: ErrorData): void {
    if (this.failed) return;
    this.say(describe(data));
    if (!data.fatal) return;
    if (data.type === ErrorTypes.NETWORK_ERROR) return void this.explain(data);
    if (data.type === ErrorTypes.MEDIA_ERROR) {
      const known = this.element.error !== null;
      const error = mediaError(this.element);
      // A segment hls.js cannot parse comes back the same from the same play. Only a new play can mend it.
      const mendable = data.details !== ErrorDetails.FRAG_PARSING_ERROR;
      return this.recover({ ...error, code: known ? error.code : mediaErrorCode(3), hint: why(data) }, mendable);
    }
    this.recover({ code: STREAM_FAILED, message: "The video stream from the engine stopped.", hint: why(data) }, false);
  }

  /** The browser's own HLS stopped. It has no lighter way back than a reload. */
  private onNativeError(): void {
    if (this.failed) return;
    const error = mediaError(this.element);
    this.say(`fatal native error ${this.element.error?.code ?? 0}: ${this.element.error?.message || error.message}`);
    this.recover(error, false);
  }

  /**
   * Opens the stream again after the engine said the file is not ready. An answer that took long waited for the file's
   * index, which may take any number of tries. A quick one says what the file lacks, and shows after a few tries.
   */
  private askAgain(error: ApiError): void {
    if (Date.now() - this.opened >= WAITED_MS) return this.restart("not ready yet: asked again");
    const { signal } = this.run;
    setTimeout(() => signal.aborted || this.recover(error, false), NOT_READY_MS);
  }

  /** The next step after a fatal error, which shows `error` only when reloading keeps failing. */
  private recover(error: ApiError, media: boolean): void {
    const [failures, step] = onFatal(this.failures, { now: Date.now(), media });
    this.failures = failures;
    switch (step.kind) {
      case "recover":
        this.say("recover media");
        return this.hls?.recoverMediaError();
      case "reload":
        return this.reload(step.n);
      case "fail":
        return this.fail(error);
    }
  }

  /** Does what a page refresh does: opens the stream again, as a new play, where the playhead is. */
  private reload(n: number): void {
    this.restart(`silent reload ${n} of ${RELOADS}`);
  }

  /** Opens the stream again, as a new play, where the playhead is, and says `why` in the log. */
  private restart(why: string, resume?: boolean, audioToken?: number): void {
    const { element } = this;
    // Before the first stream opens, a browser may say 0 whatever the start is.
    const at = element.currentTime || (this.target ?? 0);
    let playing: boolean;
    if (resume !== undefined) playing = resume;
    else if (this.audioWait) {
      // A reload during an audio switch resumes once the stream opens again.
      this.clearAudioWait();
      playing = true;
    } else playing = !element.paused && !element.ended;
    const previous = this.play;
    this.run.abort();
    this.run = new AbortController();
    this.hls?.destroy();
    this.hls = null;
    this.play = playId();
    this.say(`${why} at ${at.toFixed(1)} s, after play ${previous}`);
    this.target = at > 0 ? at : null;
    this.opened = Date.now();
    this.shortfall = null;
    void this.open(at, playing, audioToken);
  }

  /** Asks the engine again for what failed, for its reason. */
  private async explain(data: ErrorData): Promise<void> {
    const { signal } = this.run;
    const url = data.frag?.url ?? data.url;
    const status = data.response?.code ?? 0;
    let reason: ApiError | null = null;
    if (url) {
      try {
        const response = await fetch(url, { signal });
        if (!response.ok) reason = await errorOf(response);
      } catch {
        if (signal.aborted) return;
      }
    }
    if (signal.aborted) return;
    const segment = data.frag?.start;
    if (status === 404 && segment !== undefined) {
      const { duration } = this.options;
      // A file a little shorter than it says. What is buffered plays to its end.
      if (duration !== null && segment >= duration - Math.max(NEAR_END, duration * 0.02)) return;
      this.shortfall = {
        code: STREAM_ENDED_EARLY,
        message: "The video stream stopped before the end of the file.",
        hint: reason?.message ?? "The file may be damaged, or ffmpeg cannot read past this point.",
      };
      return this.reportShortfall();
    }
    this.recover(
      reason ?? {
        code: STREAM_FAILED,
        message: "The video stream from the engine stopped.",
        hint: status ? `The engine answered ${status}.` : why(data),
      },
      false,
    );
  }

  /** What is buffered still plays. The failure shows once the playhead has nothing left ahead of it. */
  private reportShortfall(): void {
    if (!this.shortfall) return;
    const { buffered, currentTime } = this.element;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= currentTime && currentTime < buffered.end(i) - 0.5) return;
    }
    this.fail(this.shortfall);
  }

  /** Writes `message` to the engine's log and the console, under the play open now. */
  private say(message: string): void {
    this.log.say(this.play, message);
  }

  private fail(error: ApiError): void {
    if (this.failed) return;
    this.failed = true;
    this.clearAudioWait();
    this.say(`gave up: ${error.message}${error.hint ? ` ${error.hint}` : ""}`);
    this.hls?.stopLoad();
    this.onState({ kind: "failed", error, play: this.play });
  }
}

/** An engine error as it is. Anything else, as a request the network dropped, is a stream that stopped. */
function asApiError(error: unknown): ApiError {
  const known =
    !(error instanceof DOMException) &&
    typeof error === "object" &&
    error !== null &&
    "code" in error &&
    "message" in error;
  return known
    ? (error as ApiError)
    : { code: STREAM_FAILED, message: "The video stream from the engine stopped.", hint: String(error) };
}
