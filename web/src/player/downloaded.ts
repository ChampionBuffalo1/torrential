import { useEffect, useMemo, useState } from "react";
import { EngineError, type FilePieces, type Job, type JobState, pieces, type StreamedFile } from "../api";
import { arrived } from "../lib/pieces";
import { PIECE_RUNS } from "../wire";

/** How much of each equal run of the playing file is on disk, from 0 to 1, in file order. */
export type Downloaded = number[];

const POLL_MS = 1000;
/** The longest wait between tries while the engine keeps failing. */
export const BACKOFF_MS = 30_000;
/** The engine knows what has arrived only while the download runs. Asked about a stopped one, it answers 404. */
const RUNNING: readonly JobState[] = ["queued", "metadata", "checking", "downloading"];
const WHOLE: Downloaded = Array.from({ length: PIECE_RUNS }, () => 1);

/** The torrent-wide map, read for this file: coarse for a small file in a large torrent, but always there. */
function fromTorrentMap(job: Job, file: StreamedFile, totalSize: number): Downloaded {
  const runs = arrived(job, file, totalSize);
  return Array.from({ length: PIECE_RUNS }, (_, i) => {
    const middle = (i + 0.5) / PIECE_RUNS;
    return runs.find((run) => run.from <= middle && middle < run.to)?.share ?? 0;
  });
}

/** One poll of a file's piece map, shared by every part of the player that shows it. */
interface Poll {
  listeners: Set<(own: FilePieces | null) => void>;
  last: FilePieces | null;
  stop: AbortController;
  timer?: ReturnType<typeof setTimeout>;
  wait: number;
}

const polls = new Map<string, Poll>();

/** Asking again would answer the same: the engine has no such file, or no download for it. */
const gone = (error: unknown) => error instanceof EngineError && (error.status === 404 || error.status === 410);

/**
 * Calls `listener` with each answer for file `index` of `id` until the returned function is called.
 * Stops asking when the engine says the file is gone, waits longer after each other failure, and
 * waits while the page is hidden.
 */
export function watchPieces(id: string, index: number, listener: (own: FilePieces | null) => void): () => void {
  const key = `${id}:${index}`;
  let poll = polls.get(key);
  if (poll) {
    listener(poll.last);
  } else {
    const started: Poll = { listeners: new Set(), last: null, stop: new AbortController(), wait: POLL_MS };
    const { signal } = started.stop;
    const tell = (own: FilePieces | null) => {
      started.last = own;
      for (const listen of started.listeners) listen(own);
    };
    const next = () => {
      if (signal.aborted) return;
      if (document.hidden) return document.addEventListener("visibilitychange", next, { once: true, signal });
      started.timer = setTimeout(ask, started.wait);
    };
    const ask = () =>
      pieces(id, index, signal).then(
        (own) => {
          started.wait = POLL_MS;
          tell(own);
          next();
        },
        (error: unknown) => {
          if (signal.aborted) return;
          tell(null);
          if (gone(error)) return;
          started.wait = Math.min(started.wait * 2, BACKOFF_MS);
          next();
        },
      );
    polls.set(key, (poll = started));
    void ask();
  }
  const watching = poll;
  watching.listeners.add(listener);
  return () => {
    watching.listeners.delete(listener);
    if (watching.listeners.size) return;
    watching.stop.abort();
    clearTimeout(watching.timer);
    polls.delete(key);
  };
}

/**
 * What the engine says has arrived of the playing file, asked about once a second while the
 * download runs. Nothing while the engine does not answer, and while the download is stopped or done.
 */
function usePieces(job: Job, file: StreamedFile): FilePieces | null {
  const [own, setOwn] = useState<FilePieces | null>(null);
  const running = RUNNING.includes(job.state);
  const { id } = job;

  useEffect(() => {
    if (!running) return;
    return watchPieces(id, file.index, setOwn);
  }, [id, file.index, running]);

  return running ? own : null;
}

/**
 * Which parts of the playing file have downloaded. Reads the file's own piece map from the engine,
 * and the job's torrent-wide map while the engine does not answer.
 */
export function useDownloaded(job: Job, file: StreamedFile, totalSize: number): Downloaded {
  const own = usePieces(job, file);
  const done = job.state === "done";
  const runs = useMemo(() => own && [...own.pieces].map((eighths) => (Number(eighths) || 0) / 8), [own]);
  const coarse = useMemo(
    () => (runs || done ? null : fromTorrentMap(job, file, totalSize)),
    [runs, done, job, file, totalSize],
  );
  return done ? WHOLE : (runs ?? coarse ?? WHOLE);
}

/** The index is the only thing missing for this long before the player says so. */
export const INDEX_LATE_MS = 3000;

/** The start of a file is on disk and its end, where a Matroska file keeps its keyframe index, is not. */
const onlyEndMissing = ({ pieces }: FilePieces) => pieces[0] === "8" && pieces.at(-1) !== "8";

/**
 * Tells `listener` since when the file's start has been here without its end, once that is INDEX_LATE_MS, and null
 * otherwise. An answer the engine fails to give changes nothing.
 */
export function watchIndex(id: string, index: number, listener: (since: number | null) => void): () => void {
  let since: number | null = null;
  return watchPieces(id, index, (own) => {
    if (own) since = onlyEndMissing(own) ? (since ?? Date.now()) : null;
    listener(since !== null && Date.now() - since >= INDEX_LATE_MS ? since : null);
  });
}

/** Since when a stream still `opening` waits only for the keyframe index at the end of its Matroska file. */
export function useIndexLate(id: string, index: number, opening: boolean): number | null {
  const [late, setLate] = useState<number | null>(null);
  useEffect(() => {
    if (!opening) return;
    const stop = watchIndex(id, index, setLate);
    return () => {
      stop();
      setLate(null);
    };
  }, [id, index, opening]);
  return opening ? late : null;
}

/**
 * How much of the playing file has downloaded, from 0 to 1, as the engine says about once a
 * second. Null until it answers.
 */
export function useFileShare(job: Job, file: StreamedFile): number | null {
  const own = usePieces(job, file);
  if (job.state === "done" || file.size === 0) return 1;
  return own && own.verified / file.size;
}

/**
 * The bytes within `margin` of `fraction` of the file are all on disk. Both are shares of the
 * file's length.
 */
export function isDownloaded(downloaded: Downloaded, fraction: number, margin: number): boolean {
  const run = (share: number) => Math.min(downloaded.length - 1, Math.max(0, Math.floor(share * downloaded.length)));
  for (let at = run(fraction - margin); at <= run(fraction + margin); at++) {
    if ((downloaded[at] ?? 1) < 1) return false;
  }
  return true;
}
