import { afterEach, beforeEach, expect, test } from "bun:test";
import type { SourceState } from "./source";

/**
 * A browser's Media Source, one second of media per appended chunk, with a keyframe every `GOP`
 * seconds. Like a browser it holds `QUOTA` seconds, evicts whole groups of pictures behind the
 * playhead before it refuses an append, and removes up to the next keyframe.
 */
const GOP = 20;
const QUOTA = 40;
const LENGTH = 240;

let now = 0;
let timers: { at: number; run: () => void; id: number }[] = [];
let nextTimer = 0;
const realSetTimeout = globalThis.setTimeout;
const replaced = ["document", "MediaSource", "HTMLMediaElement", "fetch", "setTimeout", "clearTimeout"];
const realGlobals = Object.fromEntries(replaced.map((name) => [name, Reflect.get(globalThis, name)]));
const realUrl = { createObjectURL: URL.createObjectURL, revokeObjectURL: URL.revokeObjectURL };
const flush = () => new Promise((resolve) => setImmediate(resolve));

class FakeBuffer extends EventTarget {
  seconds = new Set<number>();
  updating = false;
  constructor(private readonly element: FakeVideo) {
    super();
  }
  private done(): void {
    this.updating = true;
    queueMicrotask(() => {
      this.updating = false;
      this.dispatchEvent(new Event("updateend"));
    });
  }
  appendBuffer(chunk: Uint8Array): void {
    if (this.seconds.size >= QUOTA) {
      const playing = Math.floor(this.element.currentTime / GOP) * GOP;
      for (const second of this.seconds) if (second < playing) this.seconds.delete(second);
    }
    if (this.seconds.size >= QUOTA) throw new DOMException("The SourceBuffer is full", "QuotaExceededError");
    this.seconds.add(chunk[0]!);
    this.done();
  }
  remove(from: number, to: number): void {
    const keyframe = [...this.seconds].filter((second) => second % GOP === 0 && second >= to).sort((a, b) => a - b)[0];
    const end = keyframe ?? Infinity;
    for (const second of this.seconds) if (second >= from && second < end) this.seconds.delete(second);
    this.done();
  }
  abort(): void {}
  get buffered(): TimeRanges {
    const sorted = [...this.seconds].sort((a, b) => a - b);
    const ranges: [number, number][] = [];
    for (const second of sorted) {
      const last = ranges.at(-1);
      if (last && last[1] === second) last[1] = second + 1;
      else ranges.push([second, second + 1]);
    }
    return { length: ranges.length, start: (i) => ranges[i]![0], end: (i) => ranges[i]![1] } as TimeRanges;
  }
}

class FakeMediaSource extends EventTarget {
  static isTypeSupported = () => true;
  static element: FakeVideo;
  readyState = "closed";
  duration = NaN;
  constructor() {
    super();
    realSetTimeout(() => {
      this.readyState = "open";
      this.dispatchEvent(new Event("sourceopen"));
    });
  }
  addSourceBuffer(): FakeBuffer {
    return (FakeMediaSource.element.buffer = new FakeBuffer(FakeMediaSource.element));
  }
  endOfStream(): void {}
}

class FakeVideo extends EventTarget {
  buffer: FakeBuffer | null = null;
  time = 0;
  paused = false;
  seeking = false;
  error = null;
  src = "";
  disableRemotePlayback = false;
  get currentTime(): number {
    return this.time;
  }
  set currentTime(time: number) {
    this.time = time;
    this.dispatchEvent(new Event("seeking"));
  }
  get buffered(): TimeRanges {
    return this.buffer?.buffered ?? ({ length: 0 } as TimeRanges);
  }
  get readyState(): number {
    return this.buffer?.seconds.has(Math.floor(this.time)) ? 4 : 1;
  }
  removeAttribute(): void {}
  load(): void {}
  /** Plays `seconds` on where the next frame is buffered. */
  play(seconds: number): void {
    if (this.buffer?.seconds.has(Math.floor(this.time))) this.time = Math.min(LENGTH, this.time + seconds);
  }
}

/** The engine's stream from the keyframe at or before `t`, read as the page asks for it. */
function stream(url: string): { ok: true; body: ReadableStream<Uint8Array> } {
  const t = Number(new URL(url, "http://engine").searchParams.get("t"));
  let second = Math.floor(t / GOP) * GOP;
  const body = new ReadableStream<Uint8Array>(
    {
      pull(controller) {
        if (second >= LENGTH) controller.close();
        else controller.enqueue(new Uint8Array([second++]));
      },
    },
    { highWaterMark: 0 },
  );
  return { ok: true, body };
}

beforeEach(() => {
  now = 0;
  timers = [];
  Object.assign(globalThis, {
    document: { createElement: () => ({ canPlayType: () => "" }) },
    MediaSource: FakeMediaSource,
    HTMLMediaElement: { HAVE_FUTURE_DATA: 3 },
    fetch: async (url: string) => stream(url),
    setTimeout: (run: () => void, ms = 0) => {
      timers.push({ at: now + ms, run, id: ++nextTimer });
      return nextTimer;
    },
    clearTimeout: (id: number) => (timers = timers.filter((timer) => timer.id !== id)),
  });
  Object.assign(URL, { createObjectURL: () => "blob:media", revokeObjectURL: () => {} });
});

afterEach(() => {
  Object.assign(globalThis, realGlobals);
  Object.assign(URL, realUrl);
});

/** Plays for `seconds` of the page's time, 100 ms a step. */
async function play(video: FakeVideo, seconds: number): Promise<void> {
  for (let step = 0; step < seconds * 10; step++) {
    now += 100;
    video.play(0.1);
    const due = timers.filter((timer) => timer.at <= now);
    timers = timers.filter((timer) => timer.at > now);
    due.forEach((timer) => timer.run());
    for (let i = 0; i < 20; i++) await flush();
  }
}

test("a full buffer of a video with long keyframe intervals keeps playing", async () => {
  const { RemuxSource } = await import("./source");
  const video = new FakeVideo();
  FakeMediaSource.element = video;
  const states: SourceState[] = [];
  const options = { id: "x", file: 0, duration: LENGTH, type: "video/mp4", video: "copy" as const, audio: undefined, start: 0 };
  const source = new RemuxSource(video as unknown as HTMLVideoElement, options, (state) => states.push(state));
  await new Promise((resolve) => realSetTimeout(resolve, 5));
  await play(video, 120);
  source.destroy();
  expect(states.filter((state) => state.kind === "failed")).toEqual([]);
  expect(video.currentTime).toBeGreaterThan(110);
});
