import { type DependencyList, useEffect, useState } from "react";
import { type ApiError, asApiError } from "../api";

/** Asks once and gives `answered` the answer or `failed` the error, unless the returned stop comes first. */
export function latest<T>(
  ask: (signal: AbortSignal) => Promise<T>,
  answered: (value: T) => void,
  failed: (error: ApiError) => void,
): () => void {
  const stop = new AbortController();
  ask(stop.signal).then(
    (value) => !stop.signal.aborted && answered(value),
    (thrown) => !stop.signal.aborted && failed(asApiError(thrown)),
  );
  return () => stop.abort();
}

/**
 * Asks with `ask` each time `deps` change, for a caller that keeps its own state across asks.
 * A newer ask stops the one before, whose answer then counts for nothing.
 */
export function useLatest<T>(
  ask: (signal: AbortSignal) => Promise<T>,
  answered: (value: T) => void,
  failed: (error: ApiError) => void,
  deps: DependencyList,
): void {
  useEffect(() => latest(ask, answered, failed), deps);
}

/** What the latest ask answered, or why it failed. Both are null while it is asked. */
export type Answer<T> =
  { value: T; problem: null } | { value: null; problem: ApiError } | { value: null; problem: null };

/** An answer, and the `deps` it was asked for. */
type Kept<T> = { deps: DependencyList; answer: Answer<T> };

const ASKING = { value: null, problem: null } as const;

/** The kept answer if it was asked for `deps`, otherwise still asking, so an old answer never shows for new deps. */
export function answerFor<T>(kept: Kept<T> | null, deps: DependencyList): Answer<T> {
  const current =
    kept !== null && kept.deps.length === deps.length && kept.deps.every((dep, at) => Object.is(dep, deps[at]));
  return current ? kept.answer : ASKING;
}

/**
 * `useLatest` for a caller whose state is just the answer. A change of `again` asks again for the
 * same `deps`, and the answer already shown stays until the new one comes.
 */
export function useAnswer<T>(ask: (signal: AbortSignal) => Promise<T>, deps: DependencyList, again = 0): Answer<T> {
  const [kept, setKept] = useState<Kept<T> | null>(null);
  useLatest(
    ask,
    (value) => setKept({ deps, answer: { value, problem: null } }),
    (problem) => setKept({ deps, answer: { value: null, problem } }),
    [...deps, again],
  );
  return answerFor(kept, deps);
}

/**
 * `ask`, except that callers who ask for the same key while its request is on its way share that
 * request, which goes on when one of them stops waiting.
 */
export function sharing<K, T>(ask: (key: K) => Promise<T>): (key: K) => Promise<T> {
  const asking = new Map<string, Promise<T>>();
  return (key) => {
    const id = JSON.stringify(key);
    let answer = asking.get(id);
    if (!answer) {
      answer = ask(key).finally(() => asking.delete(id));
      asking.set(id, answer);
    }
    return answer;
  };
}
