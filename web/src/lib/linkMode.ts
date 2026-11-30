import { useSyncExternalStore } from "react";
import { isIncognito } from "./incognito";
import { type Position, positions } from "./storage";

const KEY = "torrential:link-mode";
const SHOWN = 6;
const listeners = new Set<() => void>();

function stored(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

let on = stored();

function changed(): void {
  listeners.forEach((listener) => listener());
}

addEventListener("storage", (event) => {
  if (event.key !== KEY) return;
  on = stored();
  changed();
});

/** While on, home plays a magnet link, an infohash or a .torrent URL instead of searching titles. */
export function setLinkMode(value: boolean): void {
  on = value;
  try {
    if (value) localStorage.setItem(KEY, "1");
    else localStorage.removeItem(KEY);
  } catch {
    // Without storage it lasts until the page reloads.
  }
  changed();
}

export function isLinkMode(): boolean {
  return on;
}

/** Whether a download started now stays off the Downloads page: one from a link, or any in incognito. */
export function unlisted(): boolean {
  return on || isIncognito();
}

/** What a download that stays off the Downloads page says once it starts. */
export const UNLISTED_STARTED = "Downloading into your downloads folder. It stays off the Downloads page.";

export function useLinkMode(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => on,
  );
}

/** The header's bottom line. Incognito's wins, as the one that matters more to see. */
export function headerLine(incognito: boolean, linkMode: boolean): string {
  return incognito ? "border-incognito" : linkMode ? "border-action" : "border-transparent";
}

/** The newest plays "Played from links" lists, or null while incognito hides them. */
export function linkPlays(incognito: boolean): Position[] | null {
  return incognito ? null : positions().slice(0, SHOWN);
}
