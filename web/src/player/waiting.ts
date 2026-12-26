import { type ApiError, EngineError } from "../api";

/** How long a source that started gets to send enough to read what is in the file. */
const READ_WITHIN_MS = 15_000;
/** Another source is looked for only in this share of the time a play tries sources. */
const REPLACED_WITHIN = 0.75;
/** A source with no other to turn to may send nothing for this long. */
const SILENT_FOR_MS = 30_000;
const LOOK_EVERY_MS = 1000;

const SILENT: ApiError = {
  code: "no_source",
  message: "This source stopped sending the video.",
  hint: "Try again, or choose another source.",
};

export interface Limits {
  read: number;
  replaced: number;
  tries: number;
  silent: number;
  look: number;
}

/** The limits of a play that tries sources for `playWait` milliseconds. */
export function limits(playWait: number): Limits {
  return {
    read: READ_WITHIN_MS,
    replaced: playWait * REPLACED_WITHIN,
    tries: playWait,
    silent: SILENT_FOR_MS,
    look: LOOK_EVERY_MS,
  };
}

/** `media` once it is known, or null after `wait`. */
async function within<M>(media: Promise<M>, wait: number): Promise<{ media: M } | null> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const waited = new Promise<null>((resolve) => (timer = setTimeout(() => resolve(null), wait)));
  try {
    return await Promise.race([media.then((media) => ({ media })), waited]);
  } finally {
    clearTimeout(timer);
  }
}

/** Waits for `media`, what is in the file of a source, until the source has been `silent` for too long. */
export async function readWhileSending<M>(
  media: Promise<M>,
  silent: () => boolean,
  limits: Limits,
): Promise<{ media: M }> {
  let since = performance.now();
  for (;;) {
    const read = await within(media, limits.look);
    if (read) return read;
    if (!silent()) since = performance.now();
    if (performance.now() - since >= limits.silent) throw new EngineError(SILENT, 200);
  }
}

/**
 * Waits for `media`, what is in the file of a source that started. If the source goes `silent`, `another` source is
 * looked for beside it, once, and the first of the two to be ready plays. `another` answers null when there is none, and
 * then this source has as long as it needs.
 */
export async function readOr<M, B extends object>(
  media: Promise<M>,
  silent: () => boolean,
  another: (signal: AbortSignal) => Promise<B | null>,
  signal: AbortSignal,
  /** Milliseconds since the person asked for the video. */
  asked: () => number,
  limits: Limits,
): Promise<{ media: M } | { another: B }> {
  // It is awaited again below, once it is known whether another source plays.
  media.catch(() => {});
  for (let wait = limits.read; ; wait = limits.look) {
    const read = await within(media, wait);
    if (read) return read;
    if (signal.aborted || asked() >= limits.replaced) return readWhileSending(media, silent, limits);
    if (silent()) break;
  }

  const stop = new AbortController();
  const abort = () => stop.abort();
  signal.addEventListener("abort", abort);
  const timer = setTimeout(abort, limits.tries - asked());
  try {
    const found = another(stop.signal).catch(() => null);
    const read = media.then((media) => ({ media }));
    // A source that cannot be read leaves it to the other.
    const first = await Promise.race([read.catch(() => null), found.then((another) => another && { another })]);
    if (first) return first;
    const other = await found;
    if (other !== null) return { another: other };
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", abort);
    stop.abort();
  }
  return readWhileSending(media, silent, limits);
}
