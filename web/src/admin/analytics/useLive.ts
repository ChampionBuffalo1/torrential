import { type ApiError, live } from "../../api";
import type { LiveStream } from "../../wire";
import { usePolled } from "./usePolled";

export type Live = {
  /** Null until the first answer. Kept across refreshes and failed refreshes. */
  streams: LiveStream[] | null;
  /** Why the latest ask failed, cleared when one answers. */
  problem: ApiError | null;
  /** Asks again at once, for a Try again button. */
  again: () => void;
};

/** Every live stream, refreshed every 60 s while the page is visible. */
export function useLive(): Live {
  const { value, problem, again } = usePolled(live, []);
  return { streams: value?.streams ?? null, problem, again };
}
