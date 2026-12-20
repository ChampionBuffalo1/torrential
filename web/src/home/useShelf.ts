import { useEffect, useState } from "react";
import {
  type ApiError,
  type Continue,
  ENGINE_UNREACHABLE,
  forgetWatched,
  type Home as HomeData,
  home,
  saveWatched,
} from "../api";
import { useJobs } from "../lib/jobs";
import { forgetPosition, HISTORY_FORGOTTEN, type Position, positions, savePosition } from "../lib/storage";
import { useLatest } from "../lib/useLatest";

export type HomeState = { kind: "loading" } | { kind: "ready"; home: HomeData } | { kind: "failed"; error: ApiError };

/** The shelf as it last was in this visit, shown at once on the way back while the engine is asked again. */
let lastShelf: HomeData | null = null;

const EMPTY: HomeData = { continue: [], saved: [] };

/** The videos played from links in this browser that did not play to the end, newest first. */
export function unfinishedLinks(): Position[] {
  return positions().filter((entry) => !entry.finished);
}

/** What was loaded earlier, kept when the engine is unreachable so the offline page can still show it. */
export function useShelf() {
  const [state, setState] = useState<HomeState>(() =>
    lastShelf ? { kind: "ready", home: lastShelf } : { kind: "loading" },
  );
  const [links, setLinks] = useState(unfinishedLinks);
  const [forgotten, setForgotten] = useState(0);
  useEffect(() => {
    const forget = () => {
      setLinks(unfinishedLinks());
      setForgotten((times) => times + 1);
    };
    addEventListener(HISTORY_FORGOTTEN, forget);
    return () => removeEventListener(HISTORY_FORGOTTEN, forget);
  }, []);
  // Asks again when the engine comes back.
  const live = useJobs().link === "live";
  useLatest(
    home,
    (found) => {
      lastShelf = found;
      setState({ kind: "ready", home: found });
    },
    (error) =>
      setState((before) =>
        error.code === ENGINE_UNREACHABLE && before.kind === "ready" ? before : { kind: "failed", error },
      ),
    [live, forgotten],
  );

  const shelf = state.kind === "ready" ? state.home : (lastShelf ?? EMPTY);
  const show = (found: HomeData) => {
    lastShelf = found;
    setState({ kind: "ready", home: found });
  };
  const remove = (item: Continue) => {
    forgetWatched(item.video, true)
      .then(() => home())
      .then(show);
  };
  // Saved as stopped at its end, so a show's next episode takes its place. One not started has no length yet, so it
  // goes on record as one second long.
  const watched = (item: Continue) => {
    const end = item.duration ?? 1;
    const at = {
      video: item.video,
      position: end,
      duration: end,
      release: null,
      tab: "",
      starts: false,
      playing: false,
    };
    saveWatched(at)
      .then(() => home())
      .then(show);
  };
  const refreshLinks = () => setLinks(unfinishedLinks());
  const playLink = (entry: Position) => {
    savePosition({ ...entry, time: entry.duration });
    refreshLinks();
  };
  const forgetLink = (entry: Position) => {
    forgetPosition(entry.id, entry.file);
    refreshLinks();
  };
  return { state, shelf, links, refreshLinks, remove, watched, playLink, forgetLink };
}
