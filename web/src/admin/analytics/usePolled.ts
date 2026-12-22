import { type DependencyList, useEffect, useRef, useState } from "react";
import { type ApiError, asApiError } from "../../api";

export type Polled<T> = {
  /** The latest answer. Kept during a refresh and when a later ask fails. */
  value: T | null;
  /** Why the latest ask failed, cleared when one answers. */
  problem: ApiError | null;
  /** Asks again at once, for a Try again button. */
  again: () => void;
};

/** How often live streams are refreshed while the page is visible. */
export const POLL_EVERY = 60_000;

/**
 * Asks with `ask` at once, then every `everyMs` while the page is visible, and again as soon as it
 * becomes visible. A refresh keeps the last answer on screen, and so does a failed ask.
 */
export function usePolled<T>(
  ask: (signal: AbortSignal) => Promise<T>,
  deps: DependencyList,
  everyMs = POLL_EVERY,
): Polled<T> {
  const [value, setValue] = useState<T | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  const [attempt, setAttempt] = useState(0);
  const askRef = useRef(ask);
  askRef.current = ask;
  const key = JSON.stringify(deps);
  const lastKey = useRef<string | null>(null);

  useEffect(() => {
    if (lastKey.current !== key) {
      lastKey.current = key;
      setValue(null);
      setProblem(null);
    }
    let stopped = false;
    let current: AbortController | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const run = () => {
      current?.abort();
      const stop = new AbortController();
      current = stop;
      askRef.current(stop.signal).then(
        (answer) => {
          if (stopped || stop.signal.aborted) return;
          setValue(answer);
          setProblem(null);
        },
        (thrown) => {
          if (stopped || stop.signal.aborted) return;
          setProblem(asApiError(thrown));
        },
      );
    };
    const schedule = () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (document.visibilityState === "visible") run();
        schedule();
      }, everyMs);
    };
    const visible = () => {
      if (document.visibilityState !== "visible") return;
      run();
      schedule();
    };
    run();
    schedule();
    document.addEventListener("visibilitychange", visible);
    return () => {
      stopped = true;
      current?.abort();
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [key, everyMs, attempt]);

  return { value, problem, again: () => setAttempt((count) => count + 1) };
}
