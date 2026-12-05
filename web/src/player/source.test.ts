import { afterEach, beforeEach, expect, test } from "bun:test";
import type { SourceState } from "./source";

/**
 * A fake Media Source that follows how a browser handles a full buffer. `firefox` follows Gecko's
 * TrackBuffersManager: a 150 MB limit, eviction only of data the decoder has read, run after the
 * append that went over, and nothing evictable once a paused video goes dormant after 5 s.
 * `chrome` evicts played groups of pictures before it refuses. Both remove up to the next keyframe.
 */
type Browser = "firefox" | "chrome";

const MB = 1_000_000;
const DORMANT_MS = 5000;
/** How far ahead of the playhead the decoder has read. */
const DEMUXED_AHEAD = 3;

interface Scene {
  browser: Browser;
  /** Bytes a second of video takes. */
  rate: number;
  /** Seconds between keyframes, which is how long each fragment runs. */
  gop: number;
  quota: number;
  length: number;
  readBytes?: number;
}

let scene: Scene;
let now = 0;
let timers: { at: number; run: () => void; id: number }[] = [];
let nextTimer = 0;
const realSetTimeout = globalThis.setTimeout;
const replaced = ["document", "MediaSource", "HTMLMediaElement", "fetch", "setTimeout", "clearTimeout"];
const realGlobals = Object.fromEntries(replaced.map((name) => [name, Reflect.get(globalThis, name)]));
const realUrl = { createObjectURL: URL.createObjectURL, revokeObjectURL: URL.revokeObjectURL };
const flush = () => new Promise((resolve) => setImmediate(resolve));

// The engine's stream: an init segment, then one moof and mdat per group of pictures. Video is
// track 1 at 1/1000 s, audio track 2 at 1/48000 s, and the audio traf comes first.
function box(type: string, ...parts: Uint8Array[]): Uint8Array {
  const size = 8 + parts.reduce((sum, part) => sum + part.length, 0);
  const out = new Uint8Array(size);
  new DataView(out.buffer).setUint32(0, size);
  out.set(
    [...type].map((c) => c.charCodeAt(0)),
    4,
  );
  let at = 8;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}
function words(...values: number[]): Uint8Array {
  const out = new Uint8Array(values.length * 4);
  values.forEach((value, i) => new DataView(out.buffer).setUint32(i * 4, value));
  return out;
}
const text = (value: string) => new Uint8Array([...value].map((c) => c.charCodeAt(0)));
function trak(id: number, timescale: number, handler: string): Uint8Array {
  const tkhd = box("tkhd", words(0, 0, 0, id));
  const mdhd = box("mdhd", words(0, 0, 0, timescale, 0));
  const hdlr = box("hdlr", words(0, 0), text(handler), words(0, 0, 0));
  return box("trak", tkhd, box("mdia", mdhd, hdlr));
}
const INIT = new Uint8Array([
  ...box("ftyp", text("isom"), words(0)),
  ...box("moov", trak(2, 48000, "soun"), trak(1, 1000, "vide")),
]);
function tfdt64(value: number): Uint8Array {
  const out = new Uint8Array(12);
  new DataView(out.buffer).setUint8(0, 1);
  new DataView(out.buffer).setBigUint64(4, BigInt(value));
  return out;
}
function moof(start: number): Uint8Array {
  const audio = box("traf", box("tfhd", words(0, 2)), box("tfdt", words(0, start * 48000)));
  const video = box("traf", box("tfhd", words(0, 1)), box("tfdt", tfdt64(start * 1000)));
  return box("moof", box("mfhd", words(0, 1)), audio, video);
}
function mdatHead(bytes: number): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setUint32(0, 8 + bytes);
  out.set(text("mdat"), 4);
  return out;
}

/** Reads what is appended, as a browser's parser does, into whole seconds of video. */
class Demuxer {
  private head: number[] = [];
  private box: { type: string; left: number; body: number[] } | null = null;
  private fragment = 0;
  private second = 0;
  private into = 0;
  constructor(private readonly onSecond: (second: number) => void) {}
  feed(chunk: Uint8Array): void {
    let at = 0;
    while (at < chunk.length) {
      if (!this.box) {
        while (at < chunk.length && this.head.length < 8) this.head.push(chunk[at++]!);
        if (this.head.length < 8) return;
        const bytes = new Uint8Array(this.head);
        const size = new DataView(bytes.buffer).getUint32(0);
        const type = String.fromCharCode(...bytes.subarray(4, 8));
        this.head = [];
        this.box = { type, left: size - 8, body: [] };
        if (type === "mdat") [this.second, this.into] = [this.fragment, 0];
        continue;
      }
      const take = Math.min(this.box.left, chunk.length - at);
      if (this.box.type === "moof") this.box.body.push(...chunk.subarray(at, at + take));
      if (this.box.type === "mdat") {
        this.into += take;
        while (this.into >= scene.rate) {
          this.onSecond(this.second++);
          this.into -= scene.rate;
        }
      }
      this.box.left -= take;
      at += take;
      if (this.box.left === 0) {
        if (this.box.type === "moof") {
          const body = new Uint8Array(this.box.body);
          const tfdt = body.length - 8;
          this.fragment = Number(new DataView(body.buffer).getBigUint64(tfdt)) / 1000;
        }
        this.box = null;
      }
    }
  }
}

class FakeBuffer extends EventTarget {
  seconds = new Set<number>();
  updating = false;
  private demuxer = new Demuxer((second) => this.seconds.add(second));
  private full = false;
  private eviction: "none" | "needed" | "completed" = "none";
  constructor(private readonly element: FakeVideo) {
    super();
  }
  size(): number {
    return this.seconds.size * scene.rate;
  }
  private done(): void {
    this.updating = true;
    queueMicrotask(() => {
      this.updating = false;
      this.dispatchEvent(new Event("updateend"));
    });
  }
  private keyframe(second: number): number {
    return Math.floor(second / scene.gop) * scene.gop;
  }
  /** Bytes of the whole groups of pictures before the decoder's read position. */
  private evictable(): number {
    if (this.element.dormant()) return 0;
    const read = this.keyframe(Math.floor(this.element.time) + DEMUXED_AHEAD);
    return [...this.seconds].filter((second) => second < read).length * scene.rate;
  }
  /** Removes whole groups of pictures before the playhead until `bytes` are gone. */
  private evictPlayed(bytes: number): void {
    if (this.element.dormant()) return;
    const limit = this.keyframe(Math.floor(this.element.time));
    const sorted = [...this.seconds].sort((a, b) => a - b);
    let freed = 0;
    for (const second of sorted) {
      if (second >= limit || (freed >= bytes && second % scene.gop === 0)) break;
      this.seconds.delete(second);
      freed += scene.rate;
    }
  }
  appendBuffer(chunk: Uint8Array): void {
    const over = this.size() + chunk.length - scene.quota;
    if (scene.browser === "chrome" && over > 0) {
      this.evictPlayed(over);
      if (this.size() + chunk.length > scene.quota)
        throw new DOMException("The SourceBuffer is full", "QuotaExceededError");
    }
    if (scene.browser === "firefox" && over > 0) {
      if (chunk.length > scene.quota || (this.full && this.eviction === "completed" && this.evictable() < over))
        throw new DOMException("MediaSource buffer not sufficient.", "QuotaExceededError");
      this.eviction = "needed";
      queueMicrotask(() => {
        this.eviction = "completed";
        this.evictPlayed(over);
        if (this.size() < scene.quota) this.full = false;
      });
    } else if (over <= 0) this.eviction = "none";
    this.demuxer.feed(chunk);
    if (this.size() >= scene.quota) this.full = true;
    this.done();
  }
  remove(from: number, to: number): void {
    const keyframes = [...this.seconds].filter((second) => second % scene.gop === 0 && second >= to);
    const end = Math.min(Infinity, ...keyframes);
    for (const second of this.seconds) if (second >= from && second < end) this.seconds.delete(second);
    if (this.size() < scene.quota) this.full = false;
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
  pausedAt = 0;
  seeking = false;
  ended = false;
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
  dormant(): boolean {
    return scene.browser === "firefox" && this.paused && now - this.pausedAt >= DORMANT_MS;
  }
  pause(): void {
    [this.paused, this.pausedAt] = [true, now];
  }
  removeAttribute(): void {}
  load(): void {}
  /** Plays `seconds` on where the next frame is buffered. */
  advance(seconds: number): void {
    if (!this.paused && this.buffer?.seconds.has(Math.floor(this.time)))
      this.time = Math.min(scene.length, this.time + seconds);
  }
}

/** The engine's stream from the keyframe at or before `t`, read as the page asks for it. */
function stream(url: string): { ok: true; body: ReadableStream<Uint8Array> } {
  const t = Number(new URL(url, "http://engine").searchParams.get("t"));
  const pieces: (() => Uint8Array)[] = [() => INIT];
  for (let start = Math.floor(t / scene.gop) * scene.gop; start < scene.length; start += scene.gop) {
    const seconds = Math.min(scene.gop, scene.length - start);
    pieces.push(() => new Uint8Array([...moof(start), ...mdatHead(seconds * scene.rate)]));
    // The engine's chunks do not line up with boxes.
    for (let left = seconds * scene.rate; left > 0; left -= 700_000)
      pieces.push(() => new Uint8Array(Math.min(left, 700_000)));
  }
  const body = new ReadableStream<Uint8Array>(
    {
      pull(controller) {
        const parts: Uint8Array[] = [];
        let size = 0;
        while (pieces.length && (size === 0 || size < (scene.readBytes ?? 0))) {
          const part = pieces.shift()!();
          parts.push(part);
          size += part.length;
        }
        if (!parts.length) return controller.close();
        const read = new Uint8Array(size);
        parts.reduce((at, part) => (read.set(part, at), at + part.length), 0);
        controller.enqueue(read);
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

/** Lets `seconds` of the page's time pass, 100 ms a step, playing unless the video is paused. */
async function pass(video: FakeVideo, seconds: number): Promise<void> {
  for (let step = 0; step < seconds * 10; step++) {
    now += 100;
    video.advance(0.1);
    const due = timers.filter((timer) => timer.at <= now);
    timers = timers.filter((timer) => timer.at > now);
    due.forEach((timer) => timer.run());
    for (let i = 0; i < 4; i++) await flush();
  }
}

async function open(set: Scene) {
  scene = set;
  const { RemuxSource } = await import("./source");
  const video = new FakeVideo();
  FakeMediaSource.element = video;
  const states: SourceState[] = [];
  const options = {
    id: "x",
    file: 0,
    duration: set.length,
    type: "video/mp4",
    video: "copy" as const,
    audio: undefined,
    start: 0,
  };
  const source = new RemuxSource(video as unknown as HTMLVideoElement, options, (state) => states.push(state));
  await new Promise((resolve) => realSetTimeout(resolve, 5));
  const failures = () => states.filter((state) => state.kind === "failed");
  return { video, source, failures, peak: () => video.buffer?.size() ?? 0 };
}

for (const browser of ["firefox", "chrome"] as const) {
  const SCENE: Scene = { browser, rate: 1.5 * MB, gop: 4, quota: 150 * MB, length: 900 };

  test(`a long session in ${browser} stays under its limit and keeps playing`, async () => {
    const { video, source, failures } = await open(SCENE);
    let peak = 0;
    for (let minute = 0; minute < 6; minute++) {
      await pass(video, 60);
      peak = Math.max(peak, video.buffer!.size());
    }
    source.destroy();
    expect(failures()).toEqual([]);
    expect(video.currentTime).toBeGreaterThan(350);
    // The budget holds only while the fragments are read: without them it would reach the limit.
    expect(peak).toBeLessThan(100 * MB);
  });

  test(`a long pause in ${browser} plays on`, async () => {
    const { video, source, failures } = await open({ ...SCENE, rate: 3 * MB, gop: 10 });
    await pass(video, 150);
    video.pause();
    await pass(video, 600);
    video.paused = false;
    await pass(video, 150);
    source.destroy();
    expect(failures()).toEqual([]);
    expect(video.currentTime).toBeGreaterThan(280);
  });

  test(`reads of 160 MB at once in ${browser}, more than it holds, keep playing`, async () => {
    const { video, source, failures } = await open({
      ...SCENE,
      rate: 3 * MB,
      gop: 10,
      length: 400,
      readBytes: 160 * MB,
    });
    await pass(video, 90);
    video.pause();
    await pass(video, 120);
    video.paused = false;
    await pass(video, 120);
    source.destroy();
    expect(failures()).toEqual([]);
    expect(video.currentTime).toBeGreaterThan(200);
  });

  test(`a 4K remux in ${browser}, larger than its limit a minute at a time, keeps playing`, async () => {
    const { video, source, failures } = await open({ ...SCENE, rate: 6 * MB, gop: 5, length: 400 });
    await pass(video, 120);
    video.pause();
    await pass(video, 120);
    video.paused = false;
    await pass(video, 120);
    source.destroy();
    expect(failures()).toEqual([]);
    expect(video.currentTime).toBeGreaterThan(220);
  });
}

test("a buffer smaller than what the player keeps, with long keyframe intervals, keeps playing", async () => {
  const { video, source, failures } = await open({
    browser: "chrome",
    rate: 1 * MB,
    gop: 20,
    quota: 40 * MB,
    length: 400,
  });
  await pass(video, 240);
  source.destroy();
  expect(failures()).toEqual([]);
  expect(video.currentTime).toBeGreaterThan(220);
});

test("after the browser refuses for a while, the player buffers far ahead again", async () => {
  const { video, source, failures } = await open({
    browser: "chrome",
    rate: 2 * MB,
    gop: 4,
    quota: 20 * MB,
    length: 600,
  });
  await pass(video, 60);
  scene.quota = 150 * MB;
  await pass(video, 120);
  const { buffered } = video.buffer!;
  const ahead = buffered.end(buffered.length - 1) - video.currentTime;
  source.destroy();
  expect(failures()).toEqual([]);
  expect(ahead).toBeGreaterThan(20);
});
