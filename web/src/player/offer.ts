import { useEffect, useRef, useState } from "react";
import { betterSubtitle } from "../api";
import { usable, type SubtitleOption } from "./tracks";

/** The engine compares this many subtitles at most. */
const MOST = 6;
/** When none was found, it is looked for again this many seconds of video further on, a few times in all. */
const AGAIN = 120;
const TRIES = 3;

/** The online subtitles to offer in place of `chosen`, the ones in its own regional form of the language first. */
export function others(
  chosen: SubtitleOption,
  found: SubtitleOption[],
  drifted: ReadonlySet<string> = new Set(),
): SubtitleOption[] {
  const same = found.filter(
    (option) =>
      option.key !== chosen.key &&
      option.language !== null &&
      option.language === chosen.language &&
      usable(option) &&
      !option.partial &&
      !drifted.has(option.key),
  );
  const near = (option: SubtitleOption) => Number(option.tag === chosen.tag);
  return same.sort((a, b) => near(b) - near(a)).slice(0, MOST);
}

const onlineId = (option: SubtitleOption) => (option.source?.kind === "online" ? option.source.id : null);

/**
 * Another subtitle that fits the speech with one steady timing, for when `chosen` drifts, or null. `driftedAt` is where
 * the engine last said it drifts, null when it does not or when there is nothing to offer now.
 */
export function useOffer(
  id: string,
  file: number,
  audio: number | null,
  chosen: SubtitleOption | null,
  found: SubtitleOption[],
  driftedAt: number | null,
): SubtitleOption | null {
  const [better, setBetter] = useState<{ of: string; id: string } | null>(null);
  /** Those seen to drift, so that two of them are not offered in turn. */
  const drifted = useRef(new Set<string>());
  const tries = useRef({ count: 0, at: 0, asking: false });
  const key = chosen?.key ?? null;
  const drifts = driftedAt !== null;
  const among = chosen && drifts ? others(chosen, found, drifted.current).map(onlineId).join(",") : "";

  const stop = useRef<AbortController | null>(null);
  useEffect(() => {
    if (key === null || !drifts) return;
    drifted.current.add(key);
    tries.current = { count: 0, at: 0, asking: false };
    stop.current = new AbortController();
    return () => {
      stop.current?.abort();
      setBetter(null);
    };
  }, [id, file, audio, key, drifts]);

  useEffect(() => {
    const tried = tries.current;
    if (key === null || driftedAt === null || !among || better || tried.asking || tried.count >= TRIES) return;
    if (tried.count > 0 && Math.abs(driftedAt - tried.at) < AGAIN) return;
    const { signal } = stop.current!;
    Object.assign(tried, { count: tried.count + 1, at: driftedAt, asking: true });
    betterSubtitle(id, file, among.split(","), driftedAt, audio, signal)
      .then((subtitle) => {
        if (!signal.aborted && subtitle !== null) setBetter({ of: key, id: subtitle });
      })
      .catch(() => {})
      .finally(() => {
        tried.asking = false;
      });
  }, [id, file, audio, key, driftedAt, among, better]);

  if (!better || better.of !== key || !drifts) return null;
  return found.find((option) => onlineId(option) === better.id) ?? null;
}
