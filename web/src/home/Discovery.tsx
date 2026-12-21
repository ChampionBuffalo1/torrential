import { useEffect, useState } from "react";
import { type ApiError, type HomeRail, type HomeTrending, trending } from "../api";
import { DEFAULT_EXPLORE, type ExploreFilter } from "../explore/query";
import { catalogEnabled, retryCatalog, useCatalog } from "../lib/catalog";
import { sentence } from "../lib/format";
import { useJobs } from "../lib/jobs";
import { useLinkMode } from "../lib/linkMode";
import { latest } from "../lib/useLatest";
import { DiscoverySkeleton, SeeMore } from "../titles/PosterCard";
import { RelatedRail } from "../titles/RelatedRail";
import { Button } from "../ui/Button";
import { Notice } from "../ui/Notice";

export type TrendingState =
  { kind: "idle" } | { kind: "loading" } | { kind: "ready"; data: HomeTrending } | { kind: "failed"; error: ApiError };

export type DiscoveryView = "hidden" | "loading" | "ready" | "failed";

/** Which discovery presentation the Current state calls for. */
export function discoveryView({
  linkMode,
  offline,
  catalogOnline,
  catalogFailed,
  state,
}: {
  linkMode: boolean;
  offline: boolean;
  catalogOnline: boolean | null;
  catalogFailed: boolean;
  state: TrendingState;
}): DiscoveryView {
  if (linkMode || offline || catalogOnline === false) return "hidden";
  if (catalogFailed) return "failed";
  switch (state.kind) {
    case "failed":
      return "failed";
    case "ready":
      return state.data.offline ? "hidden" : "ready";
    default:
      return "loading";
  }
}

/** The Explore filters that list the same titles as a themed Home rail. */
export function railExploreFilter(rail: HomeRail): ExploreFilter {
  return { ...DEFAULT_EXPLORE, type: rail.kind, sort: rail.sort, genre: rail.genre };
}

function ThemedRail({ rail }: { rail: HomeRail }) {
  return <RelatedRail title={rail.title} controls={<SeeMore filter={railExploreFilter(rail)} />} cards={rail.cards} />;
}

function DiscoveryError({ error, onRetry }: { error: ApiError; onRetry: () => void }) {
  return (
    <Notice tone="error" role="alert" lead="Trending is unavailable.">
      <span>{sentence(error.message)}</span>{" "}
      <Button size="small" onClick={onRetry} className="ml-1 align-baseline">
        Try again
      </Button>
    </Notice>
  );
}

/** Home's themed discovery rails, fetched separately from the personal shelf. */
export function Discovery() {
  const linkMode = useLinkMode();
  const catalog = useCatalog();
  const { link } = useJobs();
  const offline = link === "lost";
  const live = link === "live";
  const [state, setState] = useState<TrendingState>({ kind: "idle" });
  const [attempt, setAttempt] = useState(0);
  const enabled = catalogEnabled(linkMode, catalog.online, link);

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    setState((before) => (before.kind === "ready" ? before : { kind: "loading" }));
    const stop = latest(
      trending,
      (data) => {
        if (active) setState({ kind: "ready", data });
      },
      (error) => {
        if (active) setState({ kind: "failed", error });
      },
    );
    return () => {
      active = false;
      stop();
    };
  }, [enabled, live, attempt]);

  const catalogFailed = catalog.status === "failed";
  const view = discoveryView({
    linkMode,
    offline,
    catalogOnline: catalog.online,
    catalogFailed,
    state,
  });
  if (view === "hidden") return null;
  if (view === "loading") return <DiscoverySkeleton />;
  if (view === "failed" && catalogFailed) {
    return <DiscoveryError error={catalog.error} onRetry={() => void retryCatalog()} />;
  }
  if (view === "failed" && state.kind === "failed") {
    return <DiscoveryError error={state.error} onRetry={() => setAttempt((times) => times + 1)} />;
  }
  if (view === "ready" && state.kind === "ready") {
    const { rails } = state.data;
    if (rails.length === 0) return null;
    return (
      <>
        {rails.map((rail) => (
          <ThemedRail key={`${rail.kind}:${rail.title}`} rail={rail} />
        ))}
      </>
    );
  }
  return null;
}
