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
const ErrorDetails = { FRAG_PARSING_ERROR: "fragParsingError" };
mock.module("hls.js", () => ({ default: FakeHls, Events, ErrorTypes, ErrorDetails }));
const { HlsSource } = await import("./source");

class FakeElement extends EventTarget {
  currentTime = 0;
  src = "";
  disableRemotePlayback = false;
  error: { code: number } | null = null;
  ranges: [number, number][] = [];
  paused = true;
  ended = false;
  played = 0;

  get buffered() {
    const ranges = this.ranges;
    return { length: ranges.length, start: (i: number) => ranges[i]![0], end: (i: number) => ranges[i]![1] };
  }
  removeAttribute(name: string): void {
    if (name === "src") this.src = "";
  }
  load(): void {}
  play(): Promise<void> {
    this.played += 1;
    return Promise.resolve();
  }
}

const realFetch = globalThis.fetch;
let asked: string[];
let answers: Response[];
let element: FakeElement;
let states: SourceState[];
/** What the source wrote to the engine's log, as `{ play, message }`. */
let reports: { play: string; message: string }[];

beforeEach(() => {
  FakeHls.made = [];
  asked = [];
  answers = [];
  states = [];
  reports = [];
  element = new FakeElement();
  globalThis.fetch = (async (url: string, init?: RequestInit) => {
    if (url === "/api/player/report") {
      reports.push(JSON.parse(String(init?.body)));
      return new Response(null, { status: 204 });
    }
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
  expect(asked[0]).toMatch(/^\/api\/stream\/ab12\/0\/copy\/[0-9a-f]{16}\/index\.m3u8\?t=30\.500&audio=2$/);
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
  expect(failure()?.error).toEqual({ code: "usage", message: "film.mkv has no audio track at stream 2" });
});

/** The play a stream URL names. */
const playOf = (url: string | null) => url?.split("/")[6];

test("a media error is recovered once, and the next reloads the stream at the playhead as a new play", async () => {
  open();
  await settle();
  const first = FakeHls.made[0]!;
  const error = { fatal: true, type: ErrorTypes.MEDIA_ERROR, details: "bufferAppendError" };
  first.emit(Events.ERROR, error);
  expect([first.recovered, FakeHls.made.length]).toEqual([1, 1]);

  element.currentTime = 1234.5;
  element.paused = false;
  first.emit(Events.ERROR, error);
  await settle();
  const second = FakeHls.made[1]!;
  expect(first.destroyed).toBe(true);
  expect(second.loaded).toMatch(/^\/api\/stream\/ab12\/0\/copy\/[0-9a-f]{16}\/index\.m3u8\?t=1234\.500&audio=2$/);
  expect(playOf(second.loaded)).not.toBe(playOf(first.loaded));
  expect(states.at(-1)).toEqual({ kind: "streaming", play: playOf(second.loaded) });
  expect(element.played).toBe(1);
  expect(failure()).toBeUndefined();

  element.currentTime = 1232;
  element.ranges = [[1232, 1240]];
  second.emit(Events.FRAG_BUFFERED);
  expect(element.currentTime).toBe(1234.5);
});

test("a segment hls.js cannot parse reloads at once, and the error shows after three reloads, with hls.js's reason", async () => {
  open();
  await settle();
  const parsing = {
    fatal: true,
    type: ErrorTypes.MEDIA_ERROR,
    details: ErrorDetails.FRAG_PARSING_ERROR,
    reason: "no moof box",
    frag: { sn: 41, url: "/api/stream/ab12/0/copy/x/video/41.m4s", start: 164 },
  };
  for (let n = 0; n < 3; n++) {
    FakeHls.made.at(-1)!.emit(Events.ERROR, parsing);
    await settle();
  }
  expect(FakeHls.made.map((hls) => hls.recovered)).toEqual([0, 0, 0, 0]);
  expect(failure()).toBeUndefined();

  const last = FakeHls.made.at(-1)!;
  last.emit(Events.ERROR, parsing);
  expect(failure()).toMatchObject({ error: { code: "media_error_3", hint: "no moof box (segment 41)" } });
  expect(last.stopped).toBe(true);
});

test("errors and each step taken go to the engine's log under the play, at most 20 a minute", async () => {
  open();
  await settle();
  const first = FakeHls.made[0]!;
  const firstPlay = playOf(first.loaded)!;
  const frag = { sn: 7, url: "http://192.168.1.4:47919/api/stream/ab12/0/copy/x/video/7.m4s?y=1", start: 28 };
  const retried = { fatal: false, type: ErrorTypes.NETWORK_ERROR, details: "fragLoadError", frag };
  first.emit(Events.ERROR, { ...retried, error: new Error("HTTP Error 503") });
  expect(FakeHls.made).toHaveLength(1);
  element.currentTime = 31.25;
  first.emit(Events.ERROR, { fatal: true, type: ErrorTypes.OTHER_ERROR, details: "internalException", reason: "boom" });
  await settle();
  const secondPlay = playOf(FakeHls.made[1]!.loaded)!;
  expect(reports).toEqual([
    {
      play: firstPlay,
      message:
        "retried networkError fragLoadError: HTTP Error 503 (segment 7) at /api/stream/ab12/0/copy/x/video/7.m4s",
    },
    { play: firstPlay, message: "fatal otherError internalException: boom" },
    { play: secondPlay, message: `silent reload 1 of 3 at 31.3 s, after play ${firstPlay}` },
  ]);

  for (let n = 0; n < 30; n++) FakeHls.made[1]!.emit(Events.ERROR, retried);
  expect(reports.filter((report) => report.play === secondPlay)).toHaveLength(20);
});

test("a stream that ended early plays out what is buffered before it fails", async () => {
  open();
  await settle();
  const hls = FakeHls.made[0]!;
  answers = [engineError(404, "not_found", "the video stream ended before 120 s")];
  element.ranges = [[100, 120]];
  element.currentTime = 110;
  const frag = { url: "/api/stream/ab12/0/copy/x/video/30.m4s", start: 120 };
  hls.emit(Events.ERROR, { fatal: true, type: ErrorTypes.NETWORK_ERROR, frag, response: { code: 404 } });
  await settle();
  expect(asked.at(-1)).toBe(frag.url);
  expect(failure()).toBeUndefined();
  element.currentTime = 119.8;
  element.dispatchEvent(new Event("waiting"));
  expect(failure()?.error).toEqual({
    code: "stream_ended_early",
    message: "The video stream stopped before the end of the file.",
    hint: "the video stream ended before 120 s",
  });
  expect(FakeHls.made).toHaveLength(1);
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

test("a browser without a Media Source plays the playlist itself, and reloads it when it stops", async () => {
  const source = open({ player: "native", start: 0 });
  await settle();
  expect(FakeHls.made).toHaveLength(0);
  expect(element.src).toBe(asked[0]!);
  expect(element.disableRemotePlayback).toBe(false);
  element.error = { code: 4 };
  for (let n = 0; n < 3; n++) {
    element.dispatchEvent(new Event("error"));
    await settle();
  }
  expect(new Set(asked.map(playOf)).size).toBe(4);
  expect(element.src).toBe(asked[3]!);
  expect(failure()).toBeUndefined();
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
