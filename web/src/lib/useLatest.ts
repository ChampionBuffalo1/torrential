import { type DependencyList, useEffect, useState } from "react";
import { type ApiError, asApiError } from "../api";

/**
 * Asks with `ask` each time `deps` change, and gives `answered` the answer or `failed` the error.
 * A newer ask stops the one before, whose answer then counts for nothing.
 */
export function useLatest<T>(
  ask: (signal: AbortSignal) => Promise<T>,
  answered: (value: T) => void,
  failed: (error: ApiError) => void,
  deps: DependencyList,
): void {
  useEffect(() => {
    const stop = new AbortController();
    ask(stop.signal).then(
      (value) => !stop.signal.aborted && answered(value),
      (thrown) => !stop.signal.aborted && failed(asApiError(thrown)),
    );
    return () => stop.abort();
  }, deps);
}

/** What the latest ask answered, or why it failed. Both are null while it is asked. */
export type Answer<T> =
  { value: T; problem: null } | { value: null; problem: ApiError } | { value: null; problem: null };

const ASKING = { value: null, problem: null } as const;

/** `useLatest` as state: an answer given for older `deps` reads as still asking, so it never shows for newer ones. */
export function useAnswer<T>(ask: (signal: AbortSignal) => Promise<T>, deps: DependencyList): Answer<T> {
  const [kept, setKept] = useState<{ deps: DependencyList; answer: Answer<T> } | null>(null);
  useLatest(
    ask,
    (value) => setKept({ deps, answer: { value, problem: null } }),
    (problem) => setKept({ deps, answer: { value: null, problem } }),
    deps,
  );
  const current =
    kept !== null && kept.deps.length === deps.length && kept.deps.every((dep, at) => Object.is(dep, deps[at]));
  return current ? kept.answer : ASKING;
}
