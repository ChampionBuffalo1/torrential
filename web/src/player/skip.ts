import { useCallback, useEffect, useRef, useState } from "react";
import { segments as askSegments, type Segment, type Segments } from "../api";
import type { SkipMode } from "../lib/storage";
import type { VideoStore } from "./video";

export type PartKind = "recap" | "intro" | "credits";

export interface Part extends Segment {
  kind: PartKind;
}

/** A recap and an intro this close together go in one jump. A longer gap is a cold open, which plays. */
const JOINED = 3;
/** The button leaves this long before the part ends, when a press would gain nothing. */
const TAIL = 1;

/**
 * The parts that fit this file. IntroDB's times are for one cut, so a part that ends past this file's end, or credits
 * in its first half, are from another.
 */
export function fitting(segments: Segments, duration: number): Part[] {
  const kinds: PartKind[] = ["recap", "intro", "credits"];
  return kinds
    .flatMap((kind) => (segments[kind] ? [{ kind, ...segments[kind] }] : []))
    .filter((part) => part.end <= duration && (part.kind !== "credits" || part.start >= duration / 2))
    .sort((a, b) => a.start - b.start);
}

/** The recap, intro or credits that `time` is in. */
export function skippableAt(parts: Part[], time: number): Part | null {
  return parts.find((part) => part.start <= time && time < part.end) ?? null;
}

/**
 * The parts one press passes: `part`, and a recap or intro that follows within `JOINED` seconds. Credits go alone,
 * and when they run to the end of the file, passing them ends the video.
 */
export function jump(parts: Part[], part: Part): Part[] {
  const passed = [part];
  for (const next of parts) {
    const end = Math.max(...passed.map((p) => p.end));
    if (next.kind !== "credits" && !passed.includes(next) && next.start >= part.start && next.start <= end + JOINED)
      passed.push(next);
  }
  return passed;
}

export const jumpEnd = (passed: Part[]) => Math.max(...passed.map((part) => part.end));

/** Whether coming into `part` as the video plays skips it. A part undone, or reached by a seek, plays. */
export function autoSkips(mode: SkipMode, part: Part | null, spared: ReadonlySet<PartKind>): boolean {
  return mode === "auto" && part !== null && !spared.has(part.kind);
}

/** Whether the Skip button shows at `time` in `part`: in "button" mode, and where an automatic skip did not happen. */
export function buttonShows(mode: SkipMode, part: Part | null, time: number, spared: ReadonlySet<PartKind>): boolean {
  if (!part || time >= part.end - TAIL) return false;
  return mode === "button" || (mode === "auto" && spared.has(part.kind));
}

/** How long the player waits to ask again when IntroDB did not answer, and how many times it asks. */
const ASK_AGAIN_MS = 10_000;
const ASKS = 3;

/** Where a title's recap, intro and credits are, asked for once it plays. Null until IntroDB answers, and for a torrent. */
export function useSegments(video: string | null, started: boolean): Segments | null {
  const [found, setFound] = useState<{ video: string; segments: Segments } | null>(null);
  const [failed, setFailed] = useState(0);
  const asking = video !== null && started && found?.video !== video && failed < ASKS;
  useEffect(() => {
    if (!asking) return;
    const stop = new AbortController();
    const timer = setTimeout(
      () =>
        askSegments(video, stop.signal).then(
          (segments) => setFound({ video, segments }),
          () => !stop.signal.aborted && setFailed((n) => n + 1),
        ),
      failed === 0 ? 0 : ASK_AGAIN_MS,
    );
    return () => {
      clearTimeout(timer);
      stop.abort();
    };
  }, [asking, video, failed]);
  return found?.video === video ? found.segments : null;
}

/** An automatic skip, which Undo takes back. */
export interface Skipped {
  passed: Part[];
  /** Where the video was. */
  from: number;
}

export interface Skipping {
  /** The part the Skip button passes, while it shows. */
  offered: Part | null;
  skipped: Skipped | null;
  skip: () => boolean;
  undo: () => void;
  dismiss: () => void;
}

/** Skips recaps, intros and credits as `mode` says, and keeps which ones the person chose to watch. */
export function useSkipping(
  video: VideoStore,
  parts: Part[],
  mode: SkipMode,
  seekTo: (time: number) => void,
): Skipping {
  const { element } = video;
  const [offered, setOffered] = useState<Part | null>(null);
  const [skipped, setSkipped] = useState<Skipped | null>(null);
  const spared = useRef(new Set<PartKind>());
  const inside = useRef<Part | null>(null);
  const seekingByHand = useRef(false);
  const seekingOurs = useRef(false);

  useEffect(() => {
    spared.current = new Set();
    inside.current = null;
    setSkipped(null);
  }, [parts]);

  const go = useCallback(
    (time: number) => {
      seekingOurs.current = true;
      seekTo(time);
      // Where the seek landed: it stops short of the file's end, which can still be in the credits just passed.
      inside.current = skippableAt(parts, element.currentTime);
      setOffered(null);
    },
    [parts, element, seekTo],
  );

  const pass = useCallback(
    (part: Part, automatic: boolean) => {
      const passed = jump(parts, part);
      const from = element.currentTime;
      go(jumpEnd(passed));
      setSkipped(automatic ? { passed, from } : null);
    },
    [parts, element, go],
  );

  useEffect(() => {
    const follow = () => {
      const time = element.currentTime;
      const part = skippableAt(parts, time);
      if (part !== inside.current) {
        inside.current = part;
        if (part && seekingByHand.current) spared.current.add(part.kind);
        else if (autoSkips(mode, part, spared.current)) return pass(part!, true);
      }
      setOffered(buttonShows(mode, part, time, spared.current) ? part : null);
    };
    const seeking = () => {
      if (seekingOurs.current || !video.snapshot().started) return;
      seekingByHand.current = true;
      setSkipped(null);
    };
    const seeked = () => {
      follow();
      seekingByHand.current = seekingOurs.current = false;
    };
    const stop = new AbortController();
    element.addEventListener("timeupdate", follow, { signal: stop.signal });
    element.addEventListener("seeking", seeking, { signal: stop.signal });
    element.addEventListener("seeked", seeked, { signal: stop.signal });
    return () => stop.abort();
  }, [element, video, parts, mode, pass]);

  const skip = useCallback(() => {
    const part = skippableAt(parts, element.currentTime);
    if (!part || mode === "off") return false;
    pass(part, false);
    return true;
  }, [parts, element, mode, pass]);

  const undo = useCallback(() => {
    if (!skipped) return;
    for (const part of skipped.passed) spared.current.add(part.kind);
    go(skipped.from);
    setSkipped(null);
  }, [skipped, go]);

  const dismiss = useCallback(() => setSkipped(null), []);

  return { offered: mode === "off" ? null : offered, skipped, skip, undo, dismiss };
}
