import { errorOf, hlsUrl, type PlayInfo } from "../api";
import type { Plan } from "./plan";
import { playId } from "./source";

/** Bytes that a source sends from the playhead before it takes over, several seconds of most films. */
const ENOUGH = 4 << 20;
/** A playhead that moved on this many seconds while they came is asked for again. */
const NEAR_S = 10;
const ROUNDS = 3;
/** A source that cannot send them within this is not ready to play from there. */
const WITHIN_MS = 60_000;

/**
 * Has the engine fetch the video from the playhead on, so that a source which takes over from
 * another does not start with a wait. `at` says where the playhead is, in seconds.
 */
export async function prime(
  play: PlayInfo,
  how: Plan,
  audio: number | null,
  duration: number | null,
  at: () => number,
  signal: AbortSignal,
): Promise<void> {
  const within = AbortSignal.any([signal, AbortSignal.timeout(WITHIN_MS)]);
  const stream = playId();
  for (let round = 0; round < ROUNDS; round++) {
    const from = at();
    try {
      await read(play, how, stream, audio, duration, from, within);
    } catch (error) {
      if (signal.aborted || !within.aborted) throw error;
      throw new TooSlow();
    }
    if (Math.abs(at() - from) < NEAR_S) return;
  }
}

/** The source plays, but sent too little of the part at the playhead in time. */
export class TooSlow extends Error {}

async function read(
  play: PlayInfo,
  how: Plan,
  stream: string,
  audio: number | null,
  duration: number | null,
  from: number,
  signal: AbortSignal,
): Promise<void> {
  const { id, video } = play;
  if (how.kind === "hls") {
    const url = hlsUrl(id, video.index, { play: stream, t: from, audio: audio ?? undefined, video: how.video });
    return readHls(new URL(url, location.href), from, signal);
  }
  const start = duration ? Math.min(Math.floor((from / duration) * video.size), Math.max(0, video.size - ENOUGH)) : 0;
  const end = Math.min(start + ENOUGH, video.size) - 1;
  const request = new AbortController();
  const response = await get(video.url, AbortSignal.any([signal, request.signal]), { range: `bytes=${start}-${end}` });
  if (!response.body) throw await errorOf(response);
  const reader = response.body.getReader();
  let got = 0;
  try {
    while (got < ENOUGH) {
      const { done, value } = await reader.read();
      if (done) break;
      got += value.length;
    }
  } finally {
    request.abort();
    reader.cancel().catch(() => {});
  }
}

/** Reads the picture's segments from `from` on. The sound comes from the same stretch of the file. */
async function readHls(main: URL, from: number, signal: AbortSignal): Promise<void> {
  await (await get(main, signal)).text();
  const list = new URL("video.m3u8", main);
  const segments = segmentsFrom(await (await get(list, signal)).text(), from);
  let got = 0;
  for (const segment of segments) {
    got += (await (await get(new URL(segment, list), signal)).arrayBuffer()).byteLength;
    if (got >= ENOUGH) return;
  }
}

/** The URIs of a media playlist's segments, from the one that holds `from` seconds to the last. */
export function segmentsFrom(playlist: string, from: number): string[] {
  const uris: string[] = [];
  let end = 0;
  for (const line of playlist.split("\n")) {
    if (line.startsWith("#EXTINF:")) end += parseFloat(line.slice("#EXTINF:".length));
    else if (line && !line.startsWith("#") && end > from) uris.push(line);
  }
  return uris;
}

async function get(url: string | URL, signal: AbortSignal, headers?: HeadersInit): Promise<Response> {
  const response = await fetch(url, { signal, headers });
  if (!response.ok) throw await errorOf(response);
  return response;
}
