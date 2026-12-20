import { useSyncExternalStore } from "react";

const KEY = "torrential:link-mode";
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

/** What a download that stays off the Downloads page says once it starts. */
export const UNLISTED_STARTED =
  "Downloading. It stays off the Downloads page and pauses after 10 minutes unless you watch it.";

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

/** The header's bottom line in full: width and colour, with incognito ahead of link mode and offline. */
export function headerBorder(incognito: boolean, linkMode: boolean, offline = false): string {
  if (incognito) return "border-b-2 border-incognito";
  if (linkMode) return "border-b-2 border-action";
  if (offline) return "border-b-2 border-error";
  return "border-b border-rule";
}
