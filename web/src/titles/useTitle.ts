import { useState } from "react";
import { type ApiError, title, type TitlePage } from "../api";
import { useLatest } from "../lib/useLatest";

export type TitleState = { kind: "loading" } | { kind: "ready"; page: TitlePage } | { kind: "failed"; error: ApiError };

/** Pages read in this visit, so going back to one shows it at once while the engine is asked again. */
const kept = new Map<string, TitlePage>();

/** One title as the engine describes it, and a way to show a change to it at once. */
export function useTitle(id: string): [TitleState, (page: TitlePage) => void] {
  const [stored, setStored] = useState<{ id: string; state: TitleState }>(() => {
    const page = kept.get(id);
    return { id, state: page ? { kind: "ready", page } : { kind: "loading" } };
  });

  useLatest(
    (signal) => title(id, signal),
    (page) => {
      kept.set(id, page);
      setStored({ id, state: { kind: "ready", page } });
    },
    (error) =>
      setStored((before) => {
        const page = before.id === id && before.state.kind === "ready" ? before.state.page : kept.get(id);
        return { id, state: page ? { kind: "ready", page } : { kind: "failed", error } };
      }),
    [id],
  );

  const update = (page: TitlePage) => {
    kept.set(id, page);
    setStored({ id, state: { kind: "ready", page } });
  };

  let state: TitleState;
  if (stored.id === id) {
    state = stored.state;
  } else {
    const page = kept.get(id);
    state = page ? { kind: "ready", page } : { kind: "loading" };
  }
  return [state, update];
}
