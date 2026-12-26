import { afterEach, beforeEach, expect, jest, mock, test } from "bun:test";
import type { HlsOptions, SourceState } from "./source";

/** Stands in for hls.js: records what the source asks of it, and lets a test raise its events. */
class FakeHls {
  static made: FakeHls[] = [];
  loaded: string | null = null;
  attached: unknown = null;
  recovered = 0;
  stopped = false;
  destroyed = false;
  audioTracks: { url: string }[] = [];
  audioTrack = -1;
  private handlers = new Map<string, ((event: string, data: unknown) => void)[]>();

  readonly config: Record<string, unknown>;

  constructor(config: object) {
    this.config = { ...config };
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

const Events = {
  ERROR: "hlsError",
  FRAG_BUFFERED: "hlsFragBuffered",
  AUDIO_TRACKS_UPDATED: "hlsAudioTracksUpdated",
  AUDIO_TRACK_SWITCHED: "hlsAudioTrackSwitched",
};
const ErrorTypes = { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError", OTHER_ERROR: "otherError" };
const ErrorDetails = { FRAG_PARSING_ERROR: "fragParsingError" };
mock.module("hls.js", () => ({ default: FakeHls, Events, ErrorTypes, ErrorDetails }));
const { HlsSource, audioTrackOf, SEEK_AHEAD, SETTLE_MS, AUDIO_SWITCH_MS, NOT_READY_MS } = await import("./source");

class FakeElement extends EventTarget {
  currentTime = 0;
  src = "";
  disableRemotePlayback = false;
  error: { code: number } | null = null;
  ranges: [number, number][] = [];
  paused = true;
  ended = false;
  played = 0;
  pauses = 0;

  get buffered() {
    const ranges = this.ranges;
    return { length: ranges.length, start: (i: number) => ranges[i]![0], end: (i: number) => ranges[i]![1] };
  }
  removeAttribute(name: string): void {
    if (name === "src") this.src = "";
  }
  load(): void {}
  pause(): void {
    this.pauses += 1;
    this.paused = true;
  }
  play(): Promise<void> {
    this.played += 1;
    this.paused = false;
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

function open(
  options: Partial<HlsOptions> = {},
  onAudioTimeout?: () => void,
  onAudioSwitch?: (switching: boolean) => void,
) {
  const source = new HlsSource(
    element as unknown as HTMLVideoElement,
    { id: "ab12", file: 0, duration: 600, video: "copy", audio: 2, start: 30.5, player: "hlsjs", ...options },
    (state) => states.push(state),
    onAudioTimeout,
    onAudioSwitch,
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

/** Lets answers arrive while the timers are fake. */
const arrive = async () => {
  for (let i = 0; i < 50; i++) await Promise.resolve();
};

test("a file that is not ready yet is asked for again after a pause, from the same place", async () => {
  jest.useFakeTimers();
  try {
    answers = [engineError(503, "interrupted", "film.mkv is not ready to play yet")];
    open();
    await arrive();
    expect(asked).toHaveLength(1);
    jest.advanceTimersByTime(NOT_READY_MS);
    await arrive();
    expect(asked).toHaveLength(2);
    expect(asked[1]).toContain("t=30.500");
    expect(FakeHls.made).toHaveLength(1);
    expect(failure()).toBeUndefined();
  } finally {
    jest.useRealTimers();
  }
});

test("a file whose index is late is asked for as long as it takes", async () => {
  jest.useFakeTimers();
  try {
    const waits: ((answer: Response) => void)[] = [];
    globalThis.fetch = ((url: string) =>
      url.startsWith("/api/stream/")
        ? new Promise<Response>((resolve) => waits.push(resolve))
        : Promise.resolve(new Response(null, { status: 204 }))) as typeof fetch;
    open();
    for (let n = 0; n < 6; n++) {
      jest.advanceTimersByTime(25_000);
      waits[n]!(engineError(503, "interrupted", "its keyframe index has not arrived"));
      await arrive();
    }
    expect(waits).toHaveLength(7);
    expect(failure()).toBeUndefined();
  } finally {
    jest.useRealTimers();
  }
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

test("seeking buffers about a segment ahead until the seeks stop, then the full minute", async () => {
  const source = open();
  await settle();
  const config = FakeHls.made[0]!.config;
  const ahead = () => [config.maxBufferLength, config.maxMaxBufferLength];
  expect(ahead()).toEqual([60, 60]);
  jest.useFakeTimers();
  try {
    for (let i = 0; i < 5; i++) {
      element.dispatchEvent(new Event("seeking"));
      expect(ahead()).toEqual([SEEK_AHEAD, SEEK_AHEAD]);
      jest.advanceTimersByTime(SETTLE_MS - 1);
    }
    expect(ahead()).toEqual([SEEK_AHEAD, SEEK_AHEAD]);
    jest.advanceTimersByTime(1);
    expect(ahead()).toEqual([60, 60]);

    element.dispatchEvent(new Event("seeking"));
    source.destroy();
    jest.advanceTimersByTime(SETTLE_MS);
    expect(ahead()).toEqual([SEEK_AHEAD, SEEK_AHEAD]);
  } finally {
    jest.useRealTimers();
  }
});

/** The audio tracks hls.js lists from the engine's playlist, for streams 1 and 2. */
const TRACKS = [
  { url: "http://192.168.1.4:47919/api/stream/ab12/0/copy/x/audio/1.m3u8" },
  { url: "http://192.168.1.4:47919/api/stream/ab12/0/copy/x/audio/2.m3u8" },
];

test("hls.js's audio tracks are found by the stream their playlist names", () => {
  expect(audioTrackOf(TRACKS, 2)).toBe(1);
  expect(audioTrackOf(TRACKS, 1)).toBe(0);
  expect(audioTrackOf(TRACKS, 12)).toBe(-1);
  expect(audioTrackOf([{ url: "/api/stream/ab12/0/copy/x/audio/3.m3u8?y=1" }], 3)).toBe(0);
});

test("another audio track is switched in hls.js, with no new play and the picture going on", async () => {
  const source = open();
  await settle();
  const hls = FakeHls.made[0]!;
  hls.audioTracks = TRACKS;
  hls.audioTrack = 1;
  source.hear(1);
  expect(hls.audioTrack).toBe(0);
  expect([FakeHls.made.length, asked.length, hls.destroyed]).toEqual([1, 1, false]);
  expect([element.pauses, element.played]).toEqual([0, 0]);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
  expect(element.played).toBe(0);
  source.hear(1);
  expect(asked).toHaveLength(1);
});

test("a playing video pauses for an audio switch and resumes on the new track once it is buffered", async () => {
  element.paused = false;
  element.currentTime = 42.25;
  const switching: boolean[] = [];
  const source = open({}, undefined, (on) => switching.push(on));
  await settle();
  const hls = FakeHls.made[0]!;
  hls.audioTracks = TRACKS;
  hls.audioTrack = 1;
  source.hear(1);
  expect(hls.audioTrack).toBe(0);
  expect(element.paused).toBe(true);
  expect(element.played).toBe(0);
  expect(switching).toEqual([true]);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 1 });
  expect(element.played).toBe(0);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
  expect([element.played, element.paused]).toEqual([1, false]);
  expect(element.currentTime).toBeCloseTo(42.251);
  expect(switching).toEqual([true, false]);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
  expect(element.played).toBe(1);
  source.destroy();
});

test("changing audio again while waiting keeps playback paused and resumes for the latest track", async () => {
  element.paused = false;
  const source = open();
  await settle();
  const hls = FakeHls.made[0]!;
  hls.audioTracks = TRACKS;
  hls.audioTrack = 1;
  source.hear(1);
  source.hear(2);
  expect(hls.audioTrack).toBe(1);
  expect([element.pauses, element.played]).toEqual([1, 0]);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
  expect(element.played).toBe(0);
  hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 1 });
  expect([element.played, element.paused]).toEqual([1, false]);
  source.destroy();
});

test("an audio switch still waiting after five seconds gives up paused and says so", async () => {
  element.paused = false;
  let timedOut = 0;
  const switching: boolean[] = [];
  const source = open(
    {},
    () => (timedOut += 1),
    (on) => switching.push(on),
  );
  await settle();
  const hls = FakeHls.made[0]!;
  hls.audioTracks = TRACKS;
  hls.audioTrack = 1;
  jest.useFakeTimers();
  try {
    source.hear(1);
    jest.advanceTimersByTime(AUDIO_SWITCH_MS - 1);
    expect(timedOut).toBe(0);
    jest.advanceTimersByTime(1);
    expect(timedOut).toBe(1);
    expect(element.paused).toBe(true);
    expect(element.played).toBe(0);
    expect(switching).toEqual([true, false]);
    expect(failure()).toBeUndefined();
    hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
    expect(element.played).toBe(0);
    source.destroy();
    jest.advanceTimersByTime(AUDIO_SWITCH_MS);
    expect(timedOut).toBe(1);
  } finally {
    jest.useRealTimers();
  }
});

test("destroying the source cancels a pending audio switch", async () => {
  element.paused = false;
  let timedOut = 0;
  const switching: boolean[] = [];
  const source = open(
    {},
    () => (timedOut += 1),
    (on) => switching.push(on),
  );
  await settle();
  const hls = FakeHls.made[0]!;
  hls.audioTracks = TRACKS;
  hls.audioTrack = 1;
  jest.useFakeTimers();
  try {
    source.hear(1);
    source.destroy();
    jest.advanceTimersByTime(AUDIO_SWITCH_MS);
    expect(timedOut).toBe(0);
    expect(switching).toEqual([true, false]);
    hls.emit(Events.AUDIO_TRACK_SWITCHED, { id: 0 });
    expect(element.played).toBe(0);
  } finally {
    jest.useRealTimers();
  }
});

test("a track picked before hls.js lists the tracks is picked once it does, and a reload opens with it", async () => {
  const source = open();
  await settle();
  const first = FakeHls.made[0]!;
  source.hear(1);
  expect(first.audioTrack).toBe(-1);
  first.audioTracks = TRACKS;
  first.emit(Events.AUDIO_TRACKS_UPDATED);
  expect(first.audioTrack).toBe(0);

  first.emit(Events.ERROR, { fatal: true, type: ErrorTypes.MEDIA_ERROR, details: ErrorDetails.FRAG_PARSING_ERROR });
  await settle();
  expect(FakeHls.made[1]?.loaded).toMatch(/\/index\.m3u8\?t=30\.500&audio=1$/);
});

test("the browser's own HLS opens the stream again with the other track, where the playhead is", async () => {
  const source = open({ player: "native" });
  await settle();
  const first = element.src;
  element.currentTime = 412.25;
  source.hear(1);
  await settle();
  expect(element.src).toMatch(/\/index\.m3u8\?t=412\.250&audio=1$/);
  expect(playOf(element.src)).not.toBe(playOf(first));
  expect(reports.at(-1)?.message).toBe(`audio to stream 1: reopen at 412.3 s, after play ${playOf(first)}`);
});

test("the browser's own HLS pauses for an audio switch and resumes once the new stream is attached", async () => {
  const switching: boolean[] = [];
  const source = open({ player: "native" }, undefined, (on) => switching.push(on));
  await settle();
  element.paused = false;
  element.currentTime = 20;
  source.hear(1);
  expect(element.paused).toBe(true);
  expect(element.played).toBe(0);
  expect(switching).toEqual([true]);
  await settle();
  expect(element.src).toMatch(/\/index\.m3u8\?t=20\.000&audio=1$/);
  expect([element.played, element.paused]).toEqual([1, false]);
  expect(switching).toEqual([true, false]);
  source.destroy();
});

test("the browser's own HLS does not start late after an audio switch times out", async () => {
  let release = () => {};
  globalThis.fetch = ((url: string, init?: RequestInit) =>
    url === "/api/player/report"
      ? Promise.resolve(new Response(null, { status: 204 }))
      : new Promise((resolve, reject) => {
          release = () => resolve(new Response("#EXTM3U\n"));
          init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
        })) as typeof fetch;
  let timedOut = 0;
  const switching: boolean[] = [];
  const source = open(
    { player: "native" },
    () => (timedOut += 1),
    (on) => switching.push(on),
  );
  await settle();
  element.paused = false;
  element.currentTime = 20;
  jest.useFakeTimers();
  try {
    source.hear(1);
    jest.advanceTimersByTime(AUDIO_SWITCH_MS);
    expect(timedOut).toBe(1);
    expect(switching).toEqual([true, false]);
  } finally {
    jest.useRealTimers();
  }
  release();
  await settle();
  expect(element.src).toMatch(/\/index\.m3u8\?t=20\.000&audio=1$/);
  expect([element.played, element.paused]).toEqual([0, true]);
  expect(failure()).toBeUndefined();
  source.destroy();
});
