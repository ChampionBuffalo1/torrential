/**
 * What is appended to a Media Source buffer, fragment by fragment. The engine's ffmpeg starts
 * every fragment on a keyframe (`frag_keyframe`), so a fragment's start is a safe place to cut:
 * a removal runs on to the next keyframe, and ending one at a fragment's start ends it there.
 */
export class Fragments {
  /** Sorted by start, in seconds. */
  private entries: { start: number; bytes: number }[] = [];
  /** The fragment that arrived last, which the bytes that follow belong to. */
  private last: { start: number; bytes: number } | null = null;

  /** Bytes held, as far as this knows. */
  bytes(): number {
    return this.entries.reduce((sum, entry) => sum + entry.bytes, 0);
  }

  /** The start of the last fragment that starts at or before `time`. */
  keyframeAtOrBefore(time: number): number | null {
    let found: number | null = null;
    for (const entry of this.entries) {
      if (entry.start > time) break;
      found = entry.start;
    }
    return found;
  }

  /** Forgets the fragments that end at or before `time`: removed, or evicted by the browser. */
  forgetBefore(time: number): void {
    this.entries = this.entries.filter((_, i) => (this.entries[i + 1]?.start ?? Infinity) > time + 0.001);
  }

  clear(): void {
    this.entries = [];
  }

  /** A fragment starting at `start` arrived. One already there at that time is replaced. */
  begin(start: number, bytes: number): void {
    const others = this.entries.filter((entry) => Math.abs(entry.start - start) > 0.001);
    others.push({ start, bytes });
    others.sort((a, b) => a.start - b.start);
    this.entries = others;
    this.last = others.find((entry) => entry.start === start)!;
  }

  /** More bytes of the fragment that arrived last. */
  grow(bytes: number): void {
    if (this.last) this.last.bytes += bytes;
  }
}

const MOOV = "moov";
const MOOF = "moof";

/**
 * Follows the top-level boxes of one fragmented MP4 stream as it arrives in chunks of any size,
 * and tells `fragments` where each fragment starts and how many bytes it takes. It reads the
 * video track's timescale from `moov` and each fragment's start from its video `tfdt`.
 */
export class Mp4Scanner {
  private head = new Uint8Array(16);
  private headLength = 0;
  private box: { type: string; left: number; body: Uint8Array[] | null } | null = null;
  /** Bytes of a `moof` read before its start is known. */
  private pending = 0;
  private video: { track: number; timescale: number } | null = null;

  constructor(private readonly fragments: Fragments) {}

  feed(chunk: Uint8Array): void {
    let at = 0;
    while (at < chunk.length) {
      if (!this.box) {
        at = this.readHead(chunk, at);
        continue;
      }
      const box = this.box;
      const take = Math.min(box.left, chunk.length - at);
      const part = chunk.subarray(at, at + take);
      box.body?.push(part.slice());
      this.count(box.type, take);
      box.left -= take;
      at += take;
      if (box.left === 0) this.close(box);
    }
  }

  private readHead(chunk: Uint8Array, at: number): number {
    while (at < chunk.length && this.headLength < 8) this.head[this.headLength++] = chunk[at++]!;
    if (this.headLength < 8) return at;
    const view = new DataView(this.head.buffer);
    const size = view.getUint32(0);
    if (size === 1) {
      while (at < chunk.length && this.headLength < 16) this.head[this.headLength++] = chunk[at++]!;
      if (this.headLength < 16) return at;
    }
    const type = String.fromCharCode(...this.head.subarray(4, 8));
    const headBytes = this.headLength;
    const whole = size === 1 ? Number(view.getBigUint64(8)) : size === 0 ? Infinity : size;
    this.headLength = 0;
    const keep = type === MOOV || type === MOOF;
    this.box = { type, left: whole - headBytes, body: keep ? [] : null };
    this.count(type, headBytes);
    if (this.box.left <= 0) this.close(this.box);
    return at;
  }

  private count(type: string, bytes: number): void {
    if (type === MOOF) this.pending += bytes;
    else if (type !== MOOV) this.fragments.grow(bytes);
  }

  private close(box: { type: string; body: Uint8Array[] | null }): void {
    this.box = null;
    if (!box.body) return;
    const body = join(box.body);
    if (box.type === MOOV) this.video = videoTrack(body) ?? this.video;
    if (box.type === MOOF) {
      const start = this.video && fragmentStart(body, this.video);
      if (start !== null && start !== undefined) this.fragments.begin(start, this.pending);
      else this.fragments.grow(this.pending);
      this.pending = 0;
    }
  }
}

function join(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/** The boxes directly inside `body`, by type, each as its own payload. */
function* children(body: Uint8Array): Generator<[string, Uint8Array]> {
  const view = new DataView(body.buffer, body.byteOffset, body.byteLength);
  let at = 0;
  while (at + 8 <= body.length) {
    let size = view.getUint32(at);
    let headBytes = 8;
    if (size === 1 && at + 16 <= body.length) {
      size = Number(view.getBigUint64(at + 8));
      headBytes = 16;
    } else if (size === 0) size = body.length - at;
    if (size < headBytes || at + size > body.length) return;
    yield [String.fromCharCode(...body.subarray(at + 4, at + 8)), body.subarray(at + headBytes, at + size)];
    at += size;
  }
}

function child(body: Uint8Array, type: string): Uint8Array | null {
  for (const [found, payload] of children(body)) if (found === type) return payload;
  return null;
}

function view(payload: Uint8Array): DataView {
  return new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
}

function videoTrack(moov: Uint8Array): { track: number; timescale: number } | null {
  for (const [type, trak] of children(moov)) {
    if (type !== "trak") continue;
    const tkhd = child(trak, "tkhd");
    const mdia = child(trak, "mdia");
    const mdhd = mdia && child(mdia, "mdhd");
    const hdlr = mdia && child(mdia, "hdlr");
    if (!tkhd || !mdhd || !hdlr || hdlr.length < 12) continue;
    if (String.fromCharCode(...hdlr.subarray(8, 12)) !== "vide") continue;
    const track = view(tkhd).getUint32(tkhd[0] === 1 ? 20 : 12);
    const timescale = view(mdhd).getUint32(mdhd[0] === 1 ? 20 : 12);
    if (timescale > 0) return { track, timescale };
  }
  return null;
}

/** Seconds, from the video track's `tfdt`. */
function fragmentStart(moof: Uint8Array, video: { track: number; timescale: number }): number | null {
  for (const [type, traf] of children(moof)) {
    if (type !== "traf") continue;
    const tfhd = child(traf, "tfhd");
    const tfdt = child(traf, "tfdt");
    if (!tfhd || !tfdt || view(tfhd).getUint32(4) !== video.track) continue;
    const time = tfdt[0] === 1 ? Number(view(tfdt).getBigUint64(4)) : view(tfdt).getUint32(4);
    return time / video.timescale;
  }
  return null;
}
