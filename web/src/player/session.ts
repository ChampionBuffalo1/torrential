import { type DependencyList, useEffect, useState } from "react";
import { type ApiError, asApiError, type MediaInfo, play, type PlayInfo } from "../api";
import { type Fetching, readMedia } from "./ffmpeg";

/**
 * The steps between opening a video and having something to play, whichever way it starts. `P` is what the start has
 * said so far, and `S` what started, with the download that plays it.
 */
export type Session<P, S extends { play: PlayInfo }> =
  | { stage: "starting"; progress: P }
  /**
   * The download runs. Waiting for the first pieces to see what is in the file, and for ffmpeg while the engine fetches
   * it to convert the file.
   */
  | { stage: "reading"; progress: P; started: S; ffmpeg: Fetching | null }
  | { stage: "ready"; progress: P; started: S; media: MediaInfo }
  | { stage: "failed"; progress: P; error: ApiError; started: S | null };

/** How a start ended: what started, or why nothing did. */
export type Begun<P, S> = { started: S; progress: P } | { error: ApiError; progress: P };

/** How long a source that started gets to send enough to read what is in the file. */
const READ_WITHIN_MS = 15_000;
/** A source is replaced for that once, and only this soon after the start. After that it gets as long as it needs. */
const REPLACED_WITHIN_MS = 45_000;

/** `readMedia`, or null once it takes too long. The time it takes to fetch ffmpeg does not count. */
function readSoon(
  { id, video }: PlayInfo,
  signal: AbortSignal,
  onFetch: (fetching: Fetching) => void,
  languages: string[],
): Promise<MediaInfo | null> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => resolve(null), READ_WITHIN_MS);
    const fetching = (progress: Fetching) => {
      clearTimeout(timer);
      onFetch(progress);
    };
    readMedia(id, video.index, signal, fetching, languages)
      .then(resolve, reject)
      .finally(() => clearTimeout(timer));
  });
}

/**
 * Starts a video with `begin`, which says its progress as it goes, then reads the video that started. Starts again when
 * `deps` change.
 */
export function useVideoSession<P, S extends { play: PlayInfo }>(
  first: P,
  begin: (signal: AbortSignal, report: (progress: P) => void) => Promise<Begun<P, S>>,
  deps: DependencyList,
  /** The languages to hear what started in, best first. */
  languages: (started: S) => string[] = () => [],
  /** Starts another source than `started`, which sends too little to read. */
  instead?: (started: S, signal: AbortSignal, report: (progress: P) => void) => Promise<Begun<P, S>>,
): Session<P, S> {
  const [session, setSession] = useState<Session<P, S>>({ stage: "starting", progress: first });

  useEffect(() => {
    const stop = new AbortController();
    let progress = first;
    let started: S | null = null;
    const asked = performance.now();
    setSession({ stage: "starting", progress });
    (async () => {
      const report = (now: P) => {
        progress = now;
        setSession({ stage: "starting", progress: now });
      };
      let begun = await begin(stop.signal, report);
      for (let replaced = false; ; replaced = true) {
        progress = begun.progress;
        if ("error" in begun) return setSession({ stage: "failed", progress, error: begun.error, started: null });
        const ready = begun.started;
        started = ready;
        setSession({ stage: "reading", progress, started: ready, ffmpeg: null });
        const fetching = (ffmpeg: Fetching) => {
          if (started === ready) setSession({ stage: "reading", progress, started: ready, ffmpeg });
        };
        const { play } = ready;
        const media =
          instead && !replaced && performance.now() - asked < REPLACED_WITHIN_MS - READ_WITHIN_MS
            ? await readSoon(play, stop.signal, fetching, languages(ready))
            : await readMedia(play.id, play.video.index, stop.signal, fetching, languages(ready));
        if (stop.signal.aborted) return;
        if (media) return setSession({ stage: "ready", progress, started: ready, media });
        started = null;
        begun = await instead!(ready, stop.signal, report);
      }
    })().catch((thrown) => {
      if (!stop.signal.aborted) setSession({ stage: "failed", progress, error: asApiError(thrown), started });
    });
    return () => stop.abort();
    // `deps` stand for what `first` and `begin` read.
  }, deps);

  return session;
}

/** Starts the download of `target` and reads its video. A new `attempt` number tries again. */
export function useSession(target: string, file: number | null, attempt: number): Session<null, { play: PlayInfo }> {
  return useVideoSession<null, { play: PlayInfo }>(
    null,
    async (signal) => ({ started: { play: await play(target, file ?? undefined, signal) }, progress: null }),
    [target, file, attempt],
  );
}
