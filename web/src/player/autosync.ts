import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useSyncExternalStore } from "react";
import type { PlayInfo, SyncSource } from "../api";
import { subtitleSyncCorrected } from "../api";
import type { SubtitlePart, SubtitleSync, SubtitleSyncCorrection, SubtitleSyncState } from "../wire";
import { isIncognito } from "../lib/incognito";
import {
  autoSyncUndone,
  OWN,
  preferences,
  saveAutoSyncUndone,
  saveHandShift,
  savePreferences,
  sameTiming,
  savedHandShift,
  type HandShift,
  type Timing,
} from "../lib/storage";
import { follow, offsetText, partWithin, shiftedAt, tenths } from "./syncing";
import { Asking } from "./asking";
import { usePlayingJob } from "./Chrome";
import { usePlayer } from "./context";
import { useDownloaded } from "./downloaded";
import { useOnAirPlay } from "./system";
import type { SubtitleSource } from "./tracks";

/** Auto sync for the subtitle that shows, as the player's menu and lines need it. */
export interface AutoSync {
  /** It follows the speech for this subtitle. */
  on: boolean;
  /** The subtitle is pictures, not text. */
  pictures: boolean;
  /** How many lines the subtitle has, when too few to follow the speech by. */
  few: number | null;
  /** The picture is on another screen. */
  casting: boolean;
  /** What the engine said last, null before its first answer. */
  state: SubtitleSyncState | null;
  /** A timing was found for this subtitle. */
  synced: boolean;
  /** The engine was sure of the timing in use. */
  sure: boolean;
  /** The timing keeps changing. Null when the engine could not tell yet. */
  drifts: boolean | null;
  /** Seconds heard around the viewer, and how many there were to hear. */
  heard: number;
  near: number;
  /** The last question got no answer: it is asked again, failed several times in a row, or is not asked again. */
  trouble: "again" | "often" | "over" | null;
  /** The timing found, or the subtitle's own. */
  timing: Timing;
  /** Seconds added by hand, on top of `timing`. */
  hand: number;
  /** Seconds the lines move at the playhead, to 0.1 s. */
  shifted: number;
  /** Auto sync made the last change. */
  byItself: boolean;
  setOn: (on: boolean) => void;
  undo: () => void;
  reset: () => void;
  /** Returns the new `shifted`, 0 when no subtitle shows. */
  shiftBy: (seconds: number) => number;
}

/** What the player says when the lines moved by themselves. */
export interface SyncNote {
  title: string;
  /** More to say, or null. */
  detail: string | null;
}

/** What to say when the timing goes from `before` to `now` with the playhead at `at`, or null for nothing. */
export function syncNote(change: {
  before: HandShift | null;
  now: HandShift;
  at: number;
  first: boolean;
  jumped: boolean;
  state: SubtitleSyncState;
}): SyncNote | null {
  const { before, now, at, first, jumped, state } = change;
  const title = state === "nearby" ? "Subtitle timing adjusted" : "Subtitles synced";
  if (first) return { title, detail: state === "nearby" ? "May still change" : null };
  if (jumped) return null;
  const total = shiftedAt(now, at);
  if (Math.abs(total - shiftedAt(before, at)) < 1) return null;
  return { title, detail: tenths(total) === 0 ? "Now as written" : `Now ${offsetText(total)}` };
}

interface State {
  on: boolean;
  /** The timing found and the shift by hand, as stored. */
  saved: HandShift | null;
  synced: boolean;
  /** The engine was sure of the timing in use. */
  sure: boolean;
  drifts: boolean | null;
  /** Where the engine last said that it drifts, null when it does not. */
  driftedAt: number | null;
  byItself: boolean;
  state: SubtitleSyncState | null;
  heard: number;
  near: number;
  trouble: AutoSync["trouble"];
  note: (SyncNote & { id: number }) | null;
}

/** A subtitle that drifted is steady again after this many answers, each this many seconds of video from the last. */
const STEADY_ANSWERS = 3;
const STEADY_APART = 60;
const NO_DRIFT = { drifts: null, driftedAt: null };

/** Auto sync for one subtitle: its timing, whether it follows the speech, and what is remembered of both. */
export class Syncer {
  private state: State;
  private readonly listeners = new Set<() => void>();
  private parts: SubtitlePart[] = [];
  private before: HandShift | null = null;
  /** True from a jump until the engine has answered for the new place. */
  private jumping = false;
  private notes = 0;
  private counted = false;
  private failures = 0;
  /** The parts are of a drift and hold only inside their own range. */
  private drifting = false;
  /** The timing in use came from a drift. */
  private onDrift = false;
  private steady: number[] = [];
  /** It was in sync when Auto sync was turned on again. */
  private fitted = false;

  constructor(
    private readonly id: string,
    private readonly file: number,
    private readonly key: string | null,
    private readonly builtIn: boolean,
    private readonly corrected: (how: SubtitleSyncCorrection) => void = () => {},
    /** The subtitle has nothing to follow the speech by. */
    private readonly unfit = false,
  ) {
    const raw = key === null ? null : savedHandShift(id, file, key);
    const byHand = raw !== null && sameTiming(raw.on, OWN);
    const on = key !== null && !unfit && preferences().autoSync && !autoSyncUndone(id, file, key) && !byHand;
    const synced = raw !== null && !byHand;
    const saved = raw === null ? null : { shift: raw.shift, on: raw.on };
    this.state = {
      on,
      saved,
      synced,
      sure: synced && !raw?.unsure,
      ...NO_DRIFT,
      byItself: false,
      state: null,
      heard: 0,
      near: 0,
      trouble: null,
      note: null,
    };
  }

  private set(change: Partial<State>): void {
    this.state = { ...this.state, ...change };
    this.listeners.forEach((listener) => listener());
  }

  private count(how: SubtitleSyncCorrection): void {
    if (!this.state.synced || this.counted) return;
    this.counted = true;
    this.corrected(how);
  }

  setOn = (value: boolean): void => {
    if (this.key === null || this.unfit) return;
    savePreferences({ autoSync: value });
    if (value) {
      saveAutoSyncUndone(this.id, this.file, this.key, false);
      this.counted = false;
      this.fitted = this.state.sure;
      this.forget();
      this.set({ on: true, synced: false, sure: false, ...NO_DRIFT, state: null, trouble: null, note: null });
    } else {
      if (this.state.synced && !this.state.sure && this.state.saved !== null && !isIncognito())
        saveHandShift(this.id, this.file, this.key, { ...this.state.saved, unsure: true });
      this.forget();
      this.set({ on: false, ...NO_DRIFT, note: null });
    }
  };

  /** Whether the engine may take the subtitle as one that fits, though its timing is looked for again. */
  fits = (): boolean => this.fitted;

  /** The engine is asked anew, perhaps about other sound, so whether it drifts is open again. */
  begin = (): void => {
    if (this.state.drifts === null) return;
    if (this.drifting) this.parts = [];
    this.drifting = false;
    this.steady = [];
    this.set(NO_DRIFT);
  };

  private forget(): void {
    this.parts = [];
    this.drifting = false;
    this.onDrift = false;
    this.steady = [];
  }

  /** What is known of the drift after an answer about second `at`. */
  private drift(answer: SubtitleSync, at: number): Pick<State, "drifts" | "driftedAt"> {
    const { drifts, driftedAt } = this.state;
    if (answer.drifts) {
      this.steady = [];
      return { drifts: true, driftedAt: at };
    }
    if (!drifts) return { drifts: answer.drifts, driftedAt: null };
    if (answer.drifts === false && this.steady.every((place) => Math.abs(place - at) >= STEADY_APART))
      this.steady.push(at);
    if (this.steady.length < STEADY_ANSWERS) return { drifts, driftedAt };
    this.steady = [];
    return { drifts: false, driftedAt: null };
  }

  /** Takes an answer about second `at`, with the playhead at `now`. */
  heard = (answer: SubtitleSync, at: number, now: number, near = 0): void => {
    if (!this.state.on) return;
    this.failures = 0;
    if (answer.state !== "listening") this.fitted = false;
    const heard = { state: answer.state, heard: answer.heard_to - answer.heard_from, near, trouble: null };
    if (this.drifting && answer.drifts === null && partWithin(this.parts, now)) {
      // Too little was heard to tell, and the last drift found still says where the lines belong.
      if (answer.state !== "listening") this.jumping = false;
      this.set(heard);
      return;
    }
    this.parts = answer.parts;
    this.drifting = answer.drifts === true;
    this.state = { ...this.state, ...this.drift(answer, at) };
    const wasSure = this.state.sure;
    if (answer.state === "nearby") this.state = { ...this.state, sure: false };
    const before = this.state.saved;
    const holdByHand = this.holdByHand(answer.state);
    if (this.state.synced) {
      if (!holdByHand) this.move(now, answer.state, wasSure);
    } else if (answer.state === "synced") this.move(at, answer.state, wasSure);
    else if (answer.state === "nearby" && !holdByHand) this.move(at, answer.state, wasSure);
    if (
      !wasSure &&
      answer.state === "synced" &&
      this.state.saved === before &&
      this.state.saved !== null &&
      !isIncognito()
    ) {
      saveHandShift(this.id, this.file, this.key!, this.state.saved);
    }
    if (answer.state !== "listening") this.jumping = false;
    this.set({
      ...heard,
      synced: this.state.synced || answer.state === "synced" || (answer.state === "nearby" && !holdByHand),
      sure: this.state.sure || answer.state === "synced",
    });
  };

  failed = (again: boolean): void => {
    this.failures += 1;
    this.set({ trouble: !again ? "over" : this.failures < 3 ? "again" : "often" });
  };

  private handMoved(saved: HandShift | null): boolean {
    return Math.abs(saved?.shift ?? 0) > 0.2;
  }

  private holdByHand(state: SubtitleSyncState): boolean {
    return !this.state.sure && state === "nearby" && this.handMoved(this.state.saved);
  }

  /** Follows the last answer as the viewer moves on. */
  passed = (at: number): void => {
    if (!this.state.on) return;
    if (this.drifting && !this.state.sure) {
      // The last answer was not sure of the place it was asked about, but it is of this one.
      if (!partWithin(this.parts, at)) return;
      this.move(at, "synced", false);
      this.set({ synced: true, sure: true });
      return;
    }
    if (!this.state.synced) return;
    const state = this.state.sure ? "synced" : "nearby";
    if (!this.holdByHand(state)) this.move(at, state, this.state.sure);
  };

  jumped = (): void => {
    this.jumping = true;
    if (this.state.on && this.state.state !== null && this.state.state !== "unreadable") this.set({ state: null });
  };

  /** Moves the timing for the speech at `at`. */
  private move(at: number, state: SubtitleSyncState, wasSure: boolean): void {
    const saved = this.state.saved;
    const drifts = this.state.drifts === true;
    const going = drifts && this.onDrift;
    const drift = drifts ? { within: this.drifting, going } : null;
    const next = follow(saved, this.parts, at, this.state.synced, this.builtIn, drift);
    if (next === saved || next === null) return;
    this.onDrift = drifts;
    const first = !this.state.synced || saved === null;
    const note = syncNote({
      before: saved,
      now: next,
      at,
      first,
      // A jump changes the lines without a word, but not when a fix by hand goes.
      // Nor does every step along a drift.
      jumped: going || (this.jumping && !this.handMoved(saved)),
      state: drifts ? "nearby" : state,
    });
    const own = !this.state.synced || wasSure || this.handMoved(saved);
    const guessed = wasSure && !this.state.sure;
    if ((note !== null || guessed) && this.state.note === null && own) this.before = saved;
    if ((this.state.sure || state === "synced") && !isIncognito()) saveHandShift(this.id, this.file, this.key!, next);
    this.set({
      saved: next,
      byItself: true,
      note: note === null ? this.state.note : { ...note, id: ++this.notes },
    });
  }

  shiftBy = (seconds: number, at: number): number => {
    if (this.key === null) return 0;
    const saved = this.state.saved;
    const shift = tenths((saved?.shift ?? 0) + seconds);
    const on = saved?.on ?? OWN;
    const next = shift === 0 && sameTiming(on, OWN) ? null : { shift, on };
    if (Math.abs(saved?.shift ?? 0) <= 0.2 && Math.abs(shift) > 0.2) this.count("shift");
    const stored =
      next !== null && !this.state.sure && !sameTiming(on, OWN) ? { ...next, unsure: true as const } : next;
    saveHandShift(this.id, this.file, this.key, stored);
    this.set({ saved: next, byItself: false, note: null });
    return tenths(shiftedAt(next, at));
  };

  reset = (): void => {
    this.count("reset");
    this.leave(null);
  };

  undo = (): void => {
    this.count("undo");
    this.leave(this.before);
  };

  private leave(saved: HandShift | null): void {
    if (this.key === null) return;
    saveHandShift(this.id, this.file, this.key, saved);
    saveAutoSyncUndone(this.id, this.file, this.key, true);
    this.forget();
    this.set({ saved, on: false, synced: false, sure: false, ...NO_DRIFT, byItself: false, note: null });
  }

  dismiss = (): void => {
    this.set({ note: null });
  };

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  snapshot = (): State => this.state;
}

export function useAutoSync(
  element: HTMLVideoElement,
  id: string,
  file: number,
  chosen: { key: string; source: SubtitleSource | null; few?: number } | null,
): { sync: AutoSync; syncer: Syncer; note: (SyncNote & { id: number }) | null; driftedAt: number | null } {
  const key = chosen?.key ?? null;
  const builtIn = chosen?.source?.kind === "embedded";
  const pictures = chosen !== null && chosen.source === null;
  const few = chosen?.few ?? null;
  const unfit = pictures || few !== null;
  const syncer = useMemo(
    () => new Syncer(id, file, key, builtIn, (how) => void subtitleSyncCorrected(how).catch(() => {}), unfit),
    [id, file, key, builtIn, unfit],
  );
  const now = useSyncExternalStore(syncer.subscribe, syncer.snapshot);
  const casting = useOnAirPlay(element);

  const subscribeShift = useCallback(
    (notify: () => void) => {
      element.addEventListener("timeupdate", notify);
      element.addEventListener("seeked", notify);
      return () => {
        element.removeEventListener("timeupdate", notify);
        element.removeEventListener("seeked", notify);
      };
    },
    [element],
  );
  const getShifted = useCallback(() => tenths(shiftedAt(now.saved, element.currentTime)), [now.saved, element]);
  const shifted = useSyncExternalStore(subscribeShift, getShifted);
  const timing = now.saved?.on ?? OWN;
  const hand = now.saved?.shift ?? 0;

  const shiftBy = useCallback((seconds: number) => syncer.shiftBy(seconds, element.currentTime), [syncer, element]);

  const sync = useMemo<AutoSync>(
    () => ({
      on: now.on,
      pictures,
      few,
      casting,
      state: now.state,
      synced: now.synced,
      sure: now.sure,
      drifts: now.drifts,
      heard: now.heard,
      near: now.near,
      trouble: now.trouble,
      timing,
      hand,
      shifted,
      byItself: now.byItself,
      setOn: syncer.setOn,
      undo: syncer.undo,
      reset: syncer.reset,
      shiftBy,
    }),
    [now, pictures, few, casting, timing, hand, shifted, syncer, shiftBy],
  );

  return { sync, syncer, note: now.note, driftedAt: now.driftedAt };
}

/**
 * Asks the engine while it is mounted and moves the timing along with the playhead. It is a component
 * of its own because it renders every time the download moves.
 */
export function Listening({
  syncer,
  play,
  source,
  audio,
  duration,
}: {
  syncer: Syncer;
  play: PlayInfo;
  source: SyncSource;
  audio: number | null;
  duration: number;
}): null {
  const { element } = usePlayer();
  const downloaded = useDownloaded(usePlayingJob(play), play.video, play.total_size);
  const room = useRef({ downloaded, duration });
  room.current = { downloaded, duration };
  const asking = useRef<Asking | null>(null);

  // Layout effect so the old answer cannot arrive between a change and the cleanup.
  useLayoutEffect(() => {
    syncer.begin();
    const engine = new Asking(
      element,
      { id: play.id, file: play.video.index, source, audio },
      {
        synced: () => syncer.snapshot().sure,
        fits: syncer.fits,
        heard: (answer, at, near) => syncer.heard(answer, at, element.currentTime, near),
        failed: syncer.failed,
      },
      room.current,
    );
    asking.current = engine;
    const passed = () => syncer.passed(element.currentTime);
    const seeking = () => syncer.jumped();
    element.addEventListener("timeupdate", passed);
    element.addEventListener("seeked", passed);
    element.addEventListener("seeking", seeking);
    return () => {
      engine.stop();
      element.removeEventListener("timeupdate", passed);
      element.removeEventListener("seeked", passed);
      element.removeEventListener("seeking", seeking);
    };
    // The source is a new object on every render, so its key stands for its values.
  }, [element, syncer, play.id, play.video.index, audio, JSON.stringify(source)]);

  useEffect(() => {
    asking.current?.arrived(room.current);
  }, [downloaded, duration]);

  return null;
}

export function syncSource(source: SubtitleSource | null): SyncSource | null {
  if (!source) return null;
  if (source.kind === "embedded") return { stream: source.stream };
  return source.kind === "file" ? { track: source.index } : { online: source.id };
}
