import { EngineError, subtitleSync, type SyncSource } from "../api";
import type { SubtitleSync } from "../wire";
import type { Downloaded } from "./downloaded";
import { onDisk, tenths, worthAsking, type Asked, type Place } from "./syncing";

/** Seconds behind and ahead of the viewer the engine listens to until it is sure. */
const BEHIND = 600;
const AHEAD = 1200;
/** Seconds ahead of the viewer on disk from which the engine, which hears 30 s at a time, can tell a drift. */
const TELLS = 330;
/** The engine hears a piece once this share of the video after it is on disk too. */
const MARGIN = 0.02;

/** The subtitle and the sound to ask about. */
export interface Subject {
  id: string;
  file: number;
  source: SyncSource;
  audio: number | null;
}

/** The timing side of the player, as asking needs it. */
export interface Listener {
  /** A timing was found for this subtitle. */
  synced(): boolean;
  /** The engine's answer for second `at`, with `near` seconds of sound on disk to hear. Called before `synced` is read again. */
  heard(answer: SubtitleSync, at: number, near: number): void;
  /** The engine could not answer. `again` says it is asked once more later. */
  failed(again: boolean): void;
}

/** Asks the engine about a subtitle whenever asking can tell something new, from when it is made until `stop`. */
export class Asking {
  private last: Asked | null = null;
  private request: AbortController | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private failures = 0;
  private over = false;
  private room: { downloaded: Downloaded; duration: number };
  private readonly all = new AbortController();

  constructor(
    private readonly element: HTMLVideoElement,
    private readonly subject: Subject,
    private readonly listener: Listener,
    room: { downloaded: Downloaded; duration: number },
  ) {
    this.room = room;
    const { signal } = this.all;
    element.addEventListener("timeupdate", () => this.check(), { signal });
    element.addEventListener("play", () => this.check(), { signal });
    element.addEventListener("seeking", () => this.seeking(), { signal });
    document.addEventListener("visibilitychange", () => this.visibility(), { signal });
    this.check();
  }

  /** What is on disk changed. */
  arrived(room: { downloaded: Downloaded; duration: number }): void {
    this.room = room;
    this.check();
  }

  stop(): void {
    this.over = true;
    this.request?.abort();
    this.request = null;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.all.abort();
  }

  private check(): void {
    if (this.over || document.hidden || this.request !== null || this.timer !== null) return;
    const { downloaded, duration } = this.room;
    const at = tenths(this.element.currentTime);
    const near = onDisk(downloaded, duration, at - BEHIND, at + AHEAD);
    const tells = TELLS + MARGIN * duration;
    const place: Place = {
      at,
      near,
      full: near > 0 && near >= Math.min(duration, at + AHEAD) - Math.max(0, at - BEHIND) - 1,
      ahead: this.last ? onDisk(downloaded, duration, this.last.heardTo, this.last.heardTo + 600) : 0,
      duration,
      synced: this.listener.synced(),
      paused: this.element.paused,
      tells: duration > 0 && onDisk(downloaded, duration, at, at + tells) >= Math.min(duration - at, tells) - 1,
    };
    if (worthAsking(this.last, place)) this.ask(place);
  }

  private ask(place: Place): void {
    const request = new AbortController();
    this.request = request;
    const { at, near, full, synced, tells } = place;
    const { downloaded, duration } = this.room;
    subtitleSync(
      this.subject.id,
      this.subject.file,
      this.subject.source,
      at,
      this.subject.audio,
      synced,
      request.signal,
    ).then(
      (answer) => {
        if (request.signal.aborted) return;
        this.request = null;
        this.failures = 0;
        if (answer.state === "unreadable") this.over = true;
        this.listener.heard(answer, at, near);
        if (this.over) return;
        // The engine looked at the disk when it was asked.
        this.last = {
          at,
          near,
          full,
          synced,
          more: answer.more,
          tells,
          told: answer.drifts !== null,
          heardTo: answer.heard_to,
          ahead: onDisk(downloaded, duration, answer.heard_to, answer.heard_to + 600),
        };
        this.check();
      },
      (error: unknown) => {
        if (request.signal.aborted) return;
        this.request = null;
        if (error instanceof EngineError && error.error.code === "not_found") {
          this.over = true;
          this.listener.failed(false);
          return;
        }
        this.listener.failed(true);
        this.wait(Math.min(15_000 * 2 ** this.failures, 120_000));
        this.failures += 1;
      },
    );
  }

  private seeking(): void {
    if (this.over) return;
    this.request?.abort();
    this.request = null;
    this.last = null;
    this.wait(1000);
  }

  private visibility(): void {
    if (document.hidden) {
      this.request?.abort();
      this.request = null;
    } else {
      this.check();
    }
  }

  private wait(ms: number): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      this.check();
    }, ms);
  }
}
