import { type ApiError, errorOf, mediaErrorCode, STREAM_ENDED_EARLY, STREAM_FAILED, streamUrl } from "../api";
import { Fragments, Mp4Scanner } from "./fragments";
import { managedOnly, mediaSourceClass } from "./plan";

export type SourceState = { kind: "streaming" } | { kind: "failed"; error: ApiError };

/** Feeds one file to a video element. The element's own events say when it plays, waits, or ends. */
export interface Source {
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

export interface RemuxOptions {
  id: string;
  file: number;
  /** Seconds, when the file states it. */
  duration: number | null;
  /** The buffer's type, such as `video/mp4; codecs="avc1.640028, mp4a.40.2"`. */
  type: string;
  video: "copy" | "h264";
  /** The audio stream to hear. Undefined means the file's first. */
  audio: number | undefined;
  start: number;
}

/** Seconds buffered ahead of the playhead before reading the stream pauses. */
const BUFFER_AHEAD = 60;
/**
 * Bytes buffered before reading the stream pauses, whatever BUFFER_AHEAD allows. Firefox and Chrome
 * refuse past 150 MB, and Firefox frees only what its decoder has read, never while paused.
 */
const BUDGET = 80_000_000;
const LEAST_BUDGET = 8_000_000;
/**
 * The budget grows back by this share of each accepted append. A refusal can be brief, as while
 * the browser frees what was played, and a budget that only shrank would hold a few seconds for
 * the rest of the session.
 */
const REGROW = 1 / 2;
/** Seconds ahead that are read even over budget, so playback never waits on it. */
const LEAST_AHEAD = 4;
/** Seconds kept behind the playhead for short seeks back. */
const BUFFER_BEHIND = 10;
const SLICE_BYTES = 1_000_000;
/** Appends refused this long while the playhead stands still mean the buffer cannot make room. */
const FULL_STUCK_MS = 20_000;
/** A seek this close past the buffered end waits for the running stream instead of starting another. */
const NEARLY = 10;
/** Rapid seeks, as from a held arrow key, settle for this long before a stream starts. */
const SETTLE_MS = 150;
/** A gap this short before the first data is one a playing element crosses by itself. */
const TINY_GAP = 0.1;
/** A seek whose data is buffered completes well within this. */
const SEEK_STUCK_MS = 800;
const SEEK_NUDGES = 3;
/** With no stream running, a wait this long for buffered data will not end. */
const STUCK_MS = 3000;
/** A stream that ends this close to the stated duration reached the end of the file. */
const TAIL = 3;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/**
 * Plays a file the browser cannot read itself. The engine sends it as fragmented MP4 from any
 * time, with the file's own timestamps, and this appends it to a Media Source buffer. A seek
 * outside the buffer drops what is buffered and asks for a stream from the new time.
 */
export class RemuxSource implements Source {
  private readonly media: MediaSource;
  private readonly stop = new AbortController();
  private buffer: SourceBuffer | null = null;
  /** Counts streams. Work belonging to an older stream stops when it sees a newer number. */
  private generation = 0;
  private request: AbortController | null = null;
  /** The running stream: where it began, and whether the response has ended. */
  private stream = { start: 0, ended: false };
  /** Where the last stream stopped short of the end, to tell a retry that makes no progress. */
  private shortAt: number | null = null;
  private budget = BUDGET;
  private readonly fragments = new Fragments();
  private settle: ReturnType<typeof setTimeout> | undefined;
  private failed = false;
  /** Where playback begins, until the element has metadata and holds that time itself. */
  private beginning: number | null = null;
  /** The buffer is being emptied for a new stream. The element's own seeks in that moment are not the person's. */
  private clearing = false;
  /** A seek the person made while the buffer was being emptied, to go to once it is. */
  private redirect: number | null = null;
  private removing = false;
  private unstick: ReturnType<typeof setTimeout> | undefined;
  private nudges = 0;
  /** Why no more video will come, reported once playback has used what is buffered. */
  private shortfall: ApiError | null = null;
  /**
   * An iPhone's managed source: it asks for short fragments, says when to stop and start reading,
   * and evicts buffered data by itself, ahead of the playhead too.
   */
  private readonly managed = managedOnly();
  /** Where the browser evicted data ahead of the playhead, to read again when playback nears it. */
  private hole: number | null = null;

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly options: RemuxOptions,
    private readonly onState: OnState,
  ) {
    const MediaSourceClass = mediaSourceClass()!;
    this.media = new MediaSourceClass();
    // A managed source only opens when remote playback is ruled out.
    element.disableRemotePlayback = true;
    const url = URL.createObjectURL(this.media);
    element.src = url;
    const { signal } = this.stop;
    this.beginning = options.start;
    beginAt(element, options.start, signal, () => (this.beginning = null));
    this.media.addEventListener(
      "sourceopen",
      () => {
        URL.revokeObjectURL(url);
        if (options.duration) this.media.duration = options.duration;
        this.buffer = this.media.addSourceBuffer(options.type);
        if (this.managed) this.buffer.addEventListener("bufferedchange", (event) => this.onEvicted(event), { signal });
        void this.load(options.start, true);
      },
      { once: true, signal },
    );
    element.addEventListener("seeking", () => this.onSeeking(), { signal });
    element.addEventListener(
      "waiting",
      () => {
        this.refill();
        this.reportShortfall();
      },
      { signal },
    );
    if (this.managed) element.addEventListener("timeupdate", () => this.refill(), { signal });
    element.addEventListener("error", () => this.fail(mediaError(element)), { signal });
    onState({ kind: "streaming" });
  }

  destroy(): void {
    clearTimeout(this.settle);
    clearTimeout(this.unstick);
    this.generation += 1;
    this.request?.abort();
    this.stop.abort();
    this.element.removeAttribute("src");
    this.element.load();
  }

  private fail(error: ApiError): void {
    this.failed = true;
    this.generation += 1;
    this.request?.abort();
    this.onState({ kind: "failed", error });
  }

  /**
   * What is buffered still plays. The failure shows once the playhead has nothing left ahead of
   * it, or cannot use what is there: no more data will come to complete a seek that hangs.
   */
  private reportShortfall(): void {
    if (!this.shortfall) return;
    if (this.aheadNow() < 0.5) return this.fail(this.shortfall);
    clearTimeout(this.settle);
    this.settle = setTimeout(() => {
      if (this.shortfall && this.element.readyState < HTMLMediaElement.HAVE_FUTURE_DATA) this.fail(this.shortfall);
    }, STUCK_MS);
  }

  /** Notes data the browser evicted ahead of the playhead. Removals of this player's own are behind it, or a clear. */
  private onEvicted(event: Event): void {
    const removed = (event as Event & { removedRanges?: TimeRanges }).removedRanges;
    if (!removed?.length || this.removing || this.clearing) return;
    const now = this.element.currentTime;
    for (let i = 0; i < removed.length; i++) {
      const start = removed.start(i);
      const end = removed.end(i);
      this.fragments.forgetBetween(start, end);
      if (end <= now + 0.5) continue;
      const from = Math.max(start, now);
      this.hole = this.hole === null ? from : Math.min(this.hole, from);
    }
  }

  /** Reads again from an evicted stretch once the playhead comes within a few seconds of it. */
  private refill(): void {
    if (this.hole === null || this.failed || !this.buffer) return;
    const now = this.element.currentTime;
    const range = this.rangeAt(now);
    const end = range ? range.end : now;
    if (end < this.hole - 0.5 || end - now > LEAST_AHEAD * 2) return;
    // Data the running stream has not reached yet will come anyway.
    if (!this.stream.ended && end >= this.stream.start && end > this.bufferedEnd() - 0.5)
      return void (this.hole = null);
    this.hole = null;
    this.shortAt = null;
    void this.load(Math.max(0, end - 0.5), false);
  }

  private restart(at: number): void {
    if (!this.buffer) return;
    this.failed = false;
    this.shortAt = null;
    this.shortfall = null;
    this.onState({ kind: "streaming" });
    void this.load(at, true);
  }

  private onSeeking(): void {
    if (this.failed || !this.buffer) return;
    clearTimeout(this.settle);
    const target = this.element.currentTime;
    this.watchSeek();
    if (this.clearing) {
      // WebKit reports time zero while the buffer empties under a seek. Any other time is a new seek to honour.
      if (target !== 0) this.redirect = target;
      return;
    }
    if (this.beginning !== null) {
      // Before metadata, WebKit reports time zero for the place it was told to begin. That is not a seek.
      if (target === 0 || Math.abs(target - this.beginning) < 0.5) return;
      this.beginning = null;
    }
    if (this.covers(target)) return;
    this.settle = setTimeout(() => {
      if (!this.covers(this.element.currentTime)) this.restart(this.element.currentTime);
    }, SETTLE_MS);
  }

  /**
   * WebKit can leave a seek pending although the data for it has arrived. A seek still pending
   * after a moment, with its target buffered, is made again a hair later, which completes it.
   */
  private watchSeek(): void {
    clearTimeout(this.unstick);
    this.unstick = setTimeout(() => {
      const { element } = this;
      const { buffered, currentTime } = element;
      if (!element.seeking || this.nudges >= SEEK_NUDGES) return void (this.nudges = 0);
      for (let i = 0; i < buffered.length; i++) {
        if (buffered.start(i) <= currentTime && currentTime < buffered.end(i) - 0.2) {
          this.nudges += 1;
          element.currentTime = currentTime + 0.01;
          return;
        }
      }
    }, SEEK_STUCK_MS);
  }

  /** `time` is buffered, or the running stream is about to deliver it. */
  private covers(time: number): boolean {
    if (this.rangeAt(time)) return true;
    const { start, ended } = this.stream;
    const reached = this.rangeAt(start + 0.5)?.end ?? start;
    return !ended && time >= start - 0.5 && time <= reached + NEARLY;
  }

  private rangeAt(time: number): { start: number; end: number } | null {
    const { buffered } = this.element;
    for (let i = 0; i < buffered.length; i++) {
      if (time >= buffered.start(i) - 0.1 && time < buffered.end(i))
        return { start: buffered.start(i), end: buffered.end(i) };
    }
    return null;
  }

  private bufferedEnd(): number {
    const { buffered } = this.element;
    return buffered.length ? buffered.end(buffered.length - 1) : 0;
  }

  private async idle(buffer: SourceBuffer): Promise<void> {
    while (buffer.updating)
      await new Promise((resolve) => buffer.addEventListener("updateend", resolve, { once: true }));
  }

  private async remove(buffer: SourceBuffer, from: number, to: number): Promise<void> {
    await this.idle(buffer);
    if (to <= from || this.media.readyState === "closed") return;
    buffer.remove(from, to);
    this.removing = true;
    try {
      await this.idle(buffer);
    } finally {
      this.removing = false;
    }
  }

  /** Requests the file from `at` and appends it until the response ends or a newer stream replaces this one. */
  private async load(at: number, clear: boolean): Promise<void> {
    const buffer = this.buffer!;
    const generation = ++this.generation;
    const current = () => generation === this.generation;
    this.request?.abort();
    const request = (this.request = new AbortController());
    this.stream = { start: at, ended: false };
    try {
      // A removal cannot be aborted, so it is waited out.
      if (this.removing) await this.idle(buffer);
      if (!current()) return;
      // Dropping a stream mid-fragment leaves the parser inside it; abort() returns it to the start.
      if (this.media.readyState === "open") buffer.abort();
      if (clear) {
        this.clearing = true;
        this.redirect = null;
        try {
          await this.remove(buffer, 0, Infinity);
          this.fragments.clear();
        } finally {
          this.clearing = false;
        }
        if (!current()) return;
        if (this.redirect !== null) return void this.load(this.redirect, true);
        // The element can lose its place while the buffer empties. This stream is for `at`.
        if (this.beginning === null && Math.abs(this.element.currentTime - at) > 0.5) this.element.currentTime = at;
      }
      const { id, file, video, audio } = this.options;
      const fragments = this.managed ? "short" : undefined;
      const response = await fetch(streamUrl(id, file, { t: at, video, audio, fragments }), {
        signal: request.signal,
      });
      if (!response.ok || !response.body) throw await errorOf(response);
      const reader = response.body.getReader();
      const scanner = new Mp4Scanner(this.fragments, this.managed);
      for (;;) {
        const { done, value } = await reader.read();
        if (!current()) return;
        if (done) break;
        // A browser refuses an append larger than its buffer, and one read can be larger.
        for (let from = 0; from < value.length; from += SLICE_BYTES) {
          while (current() && this.saturated()) {
            await sleep(250);
            if (current()) await this.trim(buffer);
          }
          if (!current()) return;
          const slice = value.subarray(from, from + SLICE_BYTES);
          if (!(await this.append(buffer, slice, current))) return;
          scanner.feed(slice);
          this.skipGap();
          await this.trim(buffer);
          if (!current()) return;
        }
      }
      await this.finish(buffer, at, current);
    } catch (error) {
      if (!current() || request.signal.aborted) return;
      // A browser's DOMException also has a code and a message, but it is not the engine's error.
      const known =
        !(error instanceof DOMException) &&
        typeof error === "object" &&
        error !== null &&
        "code" in error &&
        "message" in error;
      this.fail(
        known
          ? (error as ApiError)
          : { code: STREAM_FAILED, message: "The video stream from the engine stopped.", hint: String(error) },
      );
    }
  }

  private aheadNow(): number {
    const range = this.rangeAt(this.element.currentTime);
    return range ? range.end - this.element.currentTime : 0;
  }

  /**
   * Enough is buffered: BUFFER_AHEAD seconds, or the byte budget with a few seconds to play, or a
   * managed source said to stop reading.
   */
  private saturated(): boolean {
    const ahead = this.aheadNow();
    if (
      ahead > LEAST_AHEAD &&
      this.managed &&
      (this.media as MediaSource & { streaming?: boolean }).streaming === false
    )
      return true;
    return ahead > BUFFER_AHEAD || (ahead > LEAST_AHEAD && this.fragments.bytes() >= this.budget);
  }

  /** False when a newer stream took over while this chunk waited. */
  private async append(buffer: SourceBuffer, chunk: Uint8Array<ArrayBuffer>, current: () => boolean): Promise<boolean> {
    let stuck = 0;
    let last = this.element.currentTime;
    for (;;) {
      await this.idle(buffer);
      if (!current()) return false;
      try {
        buffer.appendBuffer(chunk);
        await this.idle(buffer);
        this.budget = Math.min(BUDGET, this.budget + chunk.length * REGROW);
        return current();
      } catch (error) {
        if (!(error instanceof DOMException && error.name === "QuotaExceededError")) throw error;
        // The browser holds less than the budget. Keep less from now on, free what was played, and wait for playback
        // to use some of the rest. A paused video waits here until it plays.
        this.budget = Math.max(LEAST_BUDGET, Math.min(this.budget, this.fragments.bytes()) * 0.8);
        await this.trim(buffer, 1);
        await sleep(500);
        while (current() && this.element.paused) await sleep(500);
        const { currentTime } = this.element;
        stuck = currentTime === last ? stuck + 500 : 0;
        last = currentTime;
        if (stuck >= FULL_STUCK_MS) throw error;
      }
    }
  }

  /**
   * Data starts a moment after the time asked for when no frame sits exactly there, and the
   * playhead has to step onto it. A gap of a few hundredths is different: a playing element
   * crosses it by itself, and seeking then can stall WebKit, while a paused one waits at it forever.
   */
  private skipGap(): void {
    const { buffered, currentTime, paused } = this.element;
    if (this.beginning !== null) return;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= currentTime && currentTime < buffered.end(i)) return;
      const gap = buffered.start(i) - currentTime;
      if (gap > (paused ? 0 : TINY_GAP) && gap < 1.5 && buffered.end(i) - buffered.start(i) > 0.2) {
        this.element.currentTime = buffered.start(i) + 0.01;
        return;
      }
    }
  }

  /**
   * Frees what is more than `keep` seconds behind the playhead, once twice that is buffered, or a
   * second behind once the budget is spent. A removal runs on to the next keyframe, so it ends at
   * the start of a fragment, which is one. A stream whose fragments cannot be read is cut far
   * enough back that its next keyframe is behind.
   */
  private async trim(buffer: SourceBuffer, keep = BUFFER_BEHIND): Promise<void> {
    const { buffered, currentTime } = this.element;
    if (!buffered.length) return;
    const first = buffered.start(0);
    this.fragments.forgetBefore(first);
    const spent = this.fragments.bytes() >= this.budget;
    if (!spent && first >= currentTime - keep * 2) return;
    const behind = spent ? Math.min(keep, 1) : keep;
    const cut = this.fragments.keyframeAtOrBefore(currentTime - behind) ?? currentTime - 30;
    if (cut <= first + 0.1) return;
    await this.remove(buffer, 0, cut - 0.05);
    this.fragments.forgetBefore(cut);
  }

  /** The response ended: at the end of the file, or short of it when ffmpeg stopped early. */
  private async finish(buffer: SourceBuffer, at: number, current: () => boolean): Promise<void> {
    // A stream with no data, as from a seek to the last frames, still reached the time it began at.
    const end = Math.max(at, this.bufferedEnd());
    const { duration } = this.options;
    const complete = duration === null || end >= duration - TAIL;
    if (!complete && (this.shortAt === null || end > this.shortAt + 1)) {
      // Ask for the rest once. Fragments carry real timestamps, so they join what is buffered.
      this.shortAt = end;
      return this.load(Math.max(at, end - 0.5), false);
    }
    const nearEnd = duration !== null && end >= duration - Math.max(60, duration * 0.02);
    if (!complete && !nearEnd) {
      this.shortfall = {
        code: STREAM_ENDED_EARLY,
        message: "The video stream stopped before the end of the file.",
        hint: "The file may be damaged, or ffmpeg cannot read past this point.",
      };
      return this.reportShortfall();
    }
    this.stream.ended = true;
    await this.idle(buffer);
    if (current() && this.media.readyState === "open") this.media.endOfStream();
  }
}
