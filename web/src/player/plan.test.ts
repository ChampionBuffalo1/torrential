import { afterEach, expect, test } from "bun:test";
import type { MediaInfo } from "../api";

/** What the stand-in browser says it plays, for `canPlayType` and `isTypeSupported` alike. */
let plays = new Set<string>();
const HLS = "application/vnd.apple.mpegurl";
const HEVC = `video/mp4; codecs="hvc1.2.4.L120.B0, mp4a.40.2"`;
const H264 = `video/mp4; codecs="avc1.640028, mp4a.40.2"`;

const realDocument = Reflect.get(globalThis, "document");
Reflect.set(globalThis, "document", {
  createElement: () => ({ canPlayType: (type: string) => (plays.has(type) ? "maybe" : "") }),
});
const { plan } = await import("./plan");
Reflect.set(globalThis, "document", realDocument);

const mediaSource = { isTypeSupported: (type: string) => plays.has(type) };

afterEach(() => {
  plays = new Set();
  Reflect.deleteProperty(globalThis, "MediaSource");
  Reflect.deleteProperty(globalThis, "ManagedMediaSource");
});

const film = {
  duration: 5400,
  container: "matroska",
  video: { mime: "hvc1.2.4.L120.B0" },
  audio: [{ stream: 1, codec: "eac3", default: true }],
  subtitles: [],
  direct: null,
  ffmpeg: "ready",
  chapters: [],
} as unknown as MediaInfo;

test("a browser with a Media Source plays HLS with hls.js, the picture copied where it decodes it", () => {
  Reflect.set(globalThis, "MediaSource", mediaSource);
  plays = new Set([HEVC, H264, HLS]);
  expect(plan(film, null, true)).toEqual({ kind: "hls", video: "copy", player: "hlsjs" });
  plays = new Set([H264]);
  expect(plan(film, null, true)).toEqual({ kind: "hls", video: "h264", player: "hlsjs" });
});

test("an iPhone's managed Media Source is a Media Source too", () => {
  Reflect.set(globalThis, "ManagedMediaSource", mediaSource);
  plays = new Set([HEVC]);
  expect(plan(film, null, true)).toEqual({ kind: "hls", video: "copy", player: "hlsjs" });
});

test("a browser without one plays the engine's HLS itself", () => {
  plays = new Set([HLS, H264]);
  expect(plan(film, null, true)).toEqual({ kind: "hls", video: "h264", player: "native" });
});

test("a browser that plays neither, or an engine without ffmpeg, cannot play the file", () => {
  plays = new Set([H264]);
  expect(plan(film, null, true)).toEqual({ kind: "blocked", reason: "browser" });
  Reflect.set(globalThis, "MediaSource", mediaSource);
  expect(plan({ ...film, ffmpeg: "missing" }, null, true)).toEqual({ kind: "blocked", reason: "ffmpeg" });
});
