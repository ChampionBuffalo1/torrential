import { useSyncExternalStore } from "react";
import { type ApiError, asApiError, exploreOptions } from "../api";
import type { ExploreOptions } from "../wire";
import { type JobsView, useJobs } from "./jobs";
import { useLinkMode } from "./linkMode";

export type CatalogState =
  | { status: "loading"; options: null; online: null; error: null }
  | { status: "failed"; options: null; online: null; error: ApiError }
  | { status: "ready"; options: ExploreOptions; online: boolean; error: null };

let state: CatalogState = { status: "loading", options: null, online: null, error: null };
let inflight: Promise<void> | null = null;
const listeners = new Set<() => void>();

function notify(): void {
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function start(): Promise<void> {
  if (inflight) return inflight;
  if (state.status !== "ready") {
    state = { status: "loading", options: null, online: null, error: null };
    notify();
  }
  inflight = exploreOptions()
    .then(
      (options) => {
        state = { status: "ready", options, online: options.online, error: null };
      },
      (thrown) => {
        state = { status: "failed", options: null, online: null, error: asApiError(thrown) };
      },
    )
    .finally(() => {
      inflight = null;
      notify();
    });
  return inflight;
}

/** Loads the catalog's genres, years and online flag once; a call after it loaded already is a no-op. */
export function loadCatalog(): Promise<void> {
  if (state.status === "ready") return inflight ?? Promise.resolve();
  return start();
}

/** Asks again after a failure, or refreshes what was loaded. Concurrent calls share one request. */
export function retryCatalog(): Promise<void> {
  return start();
}

/** The catalog's options and whether title lookups are on. `online` stays null when the engine cannot answer. */
export function useCatalog(): CatalogState {
  return useSyncExternalStore(subscribe, () => state);
}

export function catalogEnabled(linkMode: boolean, online: boolean | null, link: JobsView["link"]): boolean {
  return !linkMode && link !== "lost" && online === true;
}

export function useCatalogEnabled(): boolean {
  const linkMode = useLinkMode();
  const catalog = useCatalog();
  const { link } = useJobs();
  return catalogEnabled(linkMode, catalog.online, link);
}
