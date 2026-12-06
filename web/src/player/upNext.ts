import { useSyncExternalStore } from "react";
import type { EpisodeInfo, TitlePage, UpNext } from "../api";

/** A show's episodes around the one playing, for a title play of an episode. */
export interface Show {
  page: TitlePage;
  playing: EpisodeInfo;
  /** The aired episode after it, in playing order. */
  next: EpisodeInfo | null;
  /** What the engine said about the next episode at the latest save. */
  upNext: UpNextStore;
}

const same = (a: UpNext | null, b: UpNext | null) =>
  a === b || (a !== null && b !== null && a.video === b.video && a.state === b.state && a.rate === b.rate);

/** What the reply to the latest save said about the next episode: null until the episode has crossed the share. */
export class UpNextStore {
  private value: UpNext | null = null;
  private readonly listeners = new Set<() => void>();

  set(value: UpNext | null): void {
    if (same(value, this.value)) return;
    this.value = value;
    this.listeners.forEach((listener) => listener());
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  snapshot = (): UpNext | null => this.value;
}

const nothing = () => () => {};

/** What the engine said about the next episode, once it is the one after `show.playing`. */
export function useUpNext(show: Show | null, video: string | null): UpNext | null {
  const store = show?.upNext;
  const said = useSyncExternalStore(store?.subscribe ?? nothing, () => store?.snapshot() ?? null);
  return said && said.video === video ? said : null;
}
