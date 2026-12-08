import { afterEach, beforeEach, expect, mock, test } from "bun:test";
import type { HlsOptions, SourceState } from "./source";

/** Stands in for hls.js: records what the source asks of it, and lets a test raise its events. */
class FakeHls {
  static made: FakeHls[] = [];
  loaded: string | null = null;
  attached: unknown = null;
  recovered = 0;
  stopped = false;
  destroyed = false;
  private handlers = new Map<string, ((event: string, data: unknown) => void)[]>();

  constructor(readonly config: unknown) {
    FakeHls.made.push(this);
  }
  on(event: string, handler: (event: string, data: unknown) => void): void {
    this.handlers.set(event, [...(this.handlers.get(event) ?? []), handler]);
  }
  emit(event: string, data: unknown = {}): void {
    for (const handler of this.handlers.get(event) ?? []) handler(event, data);
  }
  loadSource(url: string): void {
    this.loaded = url;
  }
  attachMedia(media: unknown): void {
    this.attached = media;
  }
  recoverMediaError(): void {
    this.recovered += 1;
  }
  stopLoad(): void {
    this.stopped = true;
  }
  destroy(): void {
    this.destroyed = true;
  }
}

const Events = { ERROR: "hlsError", FRAG_BUFFERED: "hlsFragBuffered" };
const ErrorTypes = { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError", OTHER_ERROR: "otherError" };
mock.module("hls.js", () => ({ default: FakeHls, Events, ErrorTypes }));
const { HlsSource } = await import("./source");

class FakeElement extends EventTarget {
  currentTime = 0;
  src = "";
  disableRemotePlayback = false;
  error: { code: number } | null = null;
  ranges: [number, number][] = [];

  get buffered() {
    const ranges = this.ranges;
    return { length: ranges.length, start: (i: number) => ranges[i]![0], end: (i: number) => ranges[i]![1] };
  }
  removeAttribute(name: string): void {
    if (name === "src") this.src = "";
  }
  load(): void {}
}

const realFetch = globalThis.fetch;
let asked: string[];
let answers: Response[];
let element: FakeElement;
let states: SourceState[];

beforeEach(() => {
  FakeHls.made = [];
  asked = [];
  answers = [];
  states = [];
  element = new FakeElement();
  globalThis.fetch = (async (url: string) => {
    asked.push(url);
    return answers.shift() ?? new Response("#EXTM3U\n");
  }) as typeof fetch;
});

afterEach(() => {
  globalThis.fetch = realFetch;
});

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};

const engineError = (status: number, code: string, message: string) =>
  new Response(JSON.stringify({ error: { code, message } }), { status });

function open(options: Partial<HlsOptions> = {}) {
  const source = new HlsSource(
    element as unknown as HTMLVideoElement,
    { id: "ab12", file: 0, duration: 600, video: "copy", audio: 2, start: 30.5, player: "hlsjs", ...options },
    (state) => states.push(state),
  );
  return source;
}

const failure = () => states.find((state) => state.kind === "failed");

test("hls.js plays the playlist the engine began, then moves on to where the person was", async () => {
  open();
  await settle();
  const [hls] = FakeHls.made;
  expect(asked[0]).toMatch(/^\/api\/stream\/ab12\/0\/2-copy\/[0-9a-f]{16}\/index\.m3u8\?t=30\.500$/);
  expect(hls?.loaded).toBe(asked[0]!);
  expect(hls?.attached).toBe(element);
  expect(element.disableRemotePlayback).toBe(true);

  element.currentTime = 28;
  element.ranges = [[28, 32]];
  hls!.emit(Events.FRAG_BUFFERED);
  expect(element.currentTime).toBe(30.5);
  element.currentTime = 100;
  hls!.emit(Events.FRAG_BUFFERED);
  expect(element.currentTime).toBe(100);
  expect(failure()).toBeUndefined();
});

test("the engine's reason for refusing a stream is the failure", async () => {
  answers = [engineError(400, "usage", "film.mkv has no audio track at stream 2")];
  open();
  await settle();
  expect(FakeHls.made).toHaveLength(0);
  expect(failure()).toEqual({
    kind: "failed",
    error: { code: "usage", message: "film.mkv has no audio track at stream 2" },
  });
});

test("a media error is recovered once, and the second fails", async () => {
  open();
  await settle();
  const hls = FakeHls.made[0]!;
  const error = { fatal: true, type: ErrorTypes.MEDIA_ERROR, details: "bufferAppendError" };
  hls.emit(Events.ERROR, error);
  expect([hls.recovered, failure()]).toEqual([1, undefined]);
  hls.emit(Events.ERROR, error);
  expect(failure()).toMatchObject({ error: { code: "media_error_3" } });
  expect(hls.stopped).toBe(true);
});

test("a stream that ended early plays out what is buffered before it fails", async () => {
  open();
  await settle();
  const hls = FakeHls.made[0]!;
  answers = [engineError(404, "not_found", "the video stream ended before 120 s")];
  element.ranges = [[100, 120]];
  element.currentTime = 110;
  const frag = { url: "/api/stream/ab12/0/2-copy/x/30.m4s", start: 120 };
  hls.emit(Events.ERROR, { fatal: true, type: ErrorTypes.NETWORK_ERROR, frag, response: { code: 404 } });
  await settle();
  expect(asked.at(-1)).toBe(frag.url);
  expect(failure()).toBeUndefined();
  element.currentTime = 119.8;
  element.dispatchEvent(new Event("waiting"));
  expect(failure()).toEqual({
    kind: "failed",
    error: {
      code: "stream_ended_early",
      message: "The video stream stopped before the end of the file.",
      hint: "the video stream ended before 120 s",
    },
  });
});

test("a missing segment in the last minute is the end of a file a little shorter than it says", async () => {
  open();
  await settle();
  answers = [engineError(404, "not_found", "the video stream ended before 596 s")];
  element.ranges = [[580, 594]];
  element.currentTime = 593.9;
  const frag = { url: "/x/149.m4s", start: 596 };
  FakeHls.made[0]!.emit(Events.ERROR, { fatal: true, type: ErrorTypes.NETWORK_ERROR, frag, response: { code: 404 } });
  await settle();
  element.dispatchEvent(new Event("waiting"));
  expect(failure()).toBeUndefined();
});

test("a browser without a Media Source plays the playlist itself", async () => {
  const source = open({ player: "native", start: 0 });
  await settle();
  expect(FakeHls.made).toHaveLength(0);
  expect(element.src).toBe(asked[0]!);
  expect(element.disableRemotePlayback).toBe(false);
  element.error = { code: 4 };
  element.dispatchEvent(new Event("error"));
  expect(failure()).toMatchObject({ error: { code: "media_error_4" } });
  source.destroy();
  expect(element.src).toBe("");
});

test("destroying the source stops hls.js and a playlist still loading", async () => {
  let release = () => {};
  globalThis.fetch = ((_: string, init?: RequestInit) =>
    new Promise((resolve, reject) => {
      release = () => resolve(new Response("#EXTM3U\n"));
      init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
    })) as typeof fetch;
  const source = open();
  source.destroy();
  release();
  await settle();
  expect(FakeHls.made).toHaveLength(0);
  expect(failure()).toBeUndefined();

  globalThis.fetch = (async () => new Response("#EXTM3U\n")) as unknown as typeof fetch;
  const playing = open();
  await settle();
  playing.destroy();
  expect(FakeHls.made[0]?.destroyed).toBe(true);
});
