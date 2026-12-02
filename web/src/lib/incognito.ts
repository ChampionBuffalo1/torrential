import { useSyncExternalStore } from "react";

const KEY = "torrential:incognito";
/** Sessions turned off whose downloads the engine has yet to delete. */
const ENDING = "torrential:incognito-ending";
const listeners = new Set<() => void>();

function newSession(): string {
  // `crypto.randomUUID` needs a secure context, which a phone on the local network is not.
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function stored(): string | null {
  try {
    const value = localStorage.getItem(KEY);
    // "1" is what this browser kept before incognito had sessions.
    if (value !== "1") return value;
    const session = newSession();
    localStorage.setItem(KEY, session);
    return session;
  } catch {
    return null;
  }
}

let session = stored();

function changed(): void {
  listeners.forEach((listener) => listener());
}

addEventListener("storage", (event) => {
  if (event.key !== KEY) return;
  session = stored();
  changed();
});

function ending(): string[] {
  try {
    return JSON.parse(localStorage.getItem(ENDING) ?? "[]") as string[];
  } catch {
    return [];
  }
}

function setEnding(sessions: string[]): void {
  try {
    if (sessions.length) localStorage.setItem(ENDING, JSON.stringify(sessions));
    else localStorage.removeItem(ENDING);
  } catch {
    // Without storage, a session the engine missed is left to the plays folder's limit.
  }
}

let sending = Promise.resolve();

/**
 * Asks the engine to delete what each ended session downloaded, keeping those it could not reach for the next load.
 * One round at a time, so no session is ended twice.
 */
function endSessions(): Promise<void> {
  sending = sending.then(async () => {
    for (const ended of ending()) {
      const response = await fetch("/api/incognito/end", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ session: ended }),
      }).catch(() => null);
      if (response?.ok) setEnding(ending().filter((kept) => kept !== ended));
    }
  });
  return sending;
}

void endSessions();

/** While on, nothing this browser plays is kept in the watch history, and what it downloads is deleted once it is off. */
export function isIncognito(): boolean {
  return session !== null;
}

/** What the engine tags this browser's incognito downloads with, or null while incognito is off. */
export function incognitoSession(): string | null {
  return session;
}

export function setIncognito(value: boolean): void {
  if (value === isIncognito()) return;
  const ended = session;
  session = value ? newSession() : null;
  try {
    if (session) localStorage.setItem(KEY, session);
    else localStorage.removeItem(KEY);
  } catch {
    // Without storage it lasts until the page reloads.
  }
  changed();
  if (ended) {
    setEnding([...ending(), ended]);
    void endSessions();
  }
}

export function onIncognitoChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useIncognito(): boolean {
  return useSyncExternalStore(onIncognitoChange, () => session !== null);
}
