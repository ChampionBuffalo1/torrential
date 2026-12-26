import { type DependencyList, useEffect, useState } from "react";
import { type ApiError, asApiError, type MediaInfo, play, type PlayInfo } from "../api";
import { useFeatures } from "../lib/account";
import { type Fetching, readMedia } from "./ffmpeg";
import { limits, readOr, readWhileSending } from "./waiting";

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
  /** How another source than `started` starts, once `started` is `silent`. */
  instead?: {
    silent: (started: S) => boolean;
    begin: (started: S, signal: AbortSignal, report: (progress: P) => void) => Promise<Begun<P, S>>;
  },
): Session<P, S> {
  const [session, setSession] = useState<Session<P, S>>({ stage: "starting", progress: first });
  const { play_wait } = useFeatures();

  useEffect(() => {
    const stop = new AbortController();
    let progress = first;
    let started: S | null = null;
    const asked = performance.now();
    const waits = limits(play_wait * 1000);
    setSession({ stage: "starting", progress });
    (async () => {
      const report = (now: P) => {
        progress = now;
        setSession({ stage: "starting", progress: now });
      };
      const reading = (ready: S, ffmpeg: Fetching | null) =>
        setSession({ stage: "reading", progress, started: ready, ffmpeg });
      let begun = await begin(stop.signal, report);
      for (let replaced = false; ; replaced = true) {
        progress = begun.progress;
        if ("error" in begun) return setSession({ stage: "failed", progress, error: begun.error, started: null });
        const ready = begun.started;
        started = ready;
        reading(ready, null);
        const read = new AbortController();
        const abort = () => read.abort();
        stop.signal.addEventListener("abort", abort);
        // The time it takes to fetch ffmpeg says nothing of the source.
        let fetches = false;
        const fetching = (ffmpeg: Fetching) => {
          fetches = true;
          if (started === ready) reading(ready, ffmpeg);
        };
        const { play } = ready;
        const media = readMedia(play.id, play.video.index, read.signal, fetching, languages(ready));
        const before = progress;
        let settled = false;
        const another = async (signal: AbortSignal): Promise<{ started: S; progress: P } | null> => {
          const other = await instead!
            .begin(ready, signal, (now) => {
              if (!signal.aborted) report(now);
            })
            .catch(() => null);
          if (other && !("error" in other)) return other;
          progress = before;
          if (!settled && !stop.signal.aborted) reading(ready, null);
          return null;
        };
        const silent = () => !fetches && instead!.silent(ready);
        const elapsed = () => performance.now() - asked;
        const reads = !instead
          ? media.then((media) => ({ media }))
          : replaced
            ? readWhileSending(media, silent, waits)
            : readOr(media, silent, another, stop.signal, elapsed, waits);
        const found = await reads.finally(() => {
          settled = true;
          read.abort();
          stop.signal.removeEventListener("abort", abort);
        });
        if (stop.signal.aborted) return;
        if ("media" in found) {
          return setSession({ stage: "ready", progress: before, started: ready, media: found.media });
        }
        begun = found.another;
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
