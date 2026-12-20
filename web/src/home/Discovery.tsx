import { ChevronRightIcon } from "@heroicons/react/24/outline";
import { useEffect, useState } from "react";
import { type ApiError, artUrl, type HomeRail, type HomeTrending, trending, type TitleCard } from "../api";
import { DEFAULT_EXPLORE, type ExploreFilter, explorePath } from "../explore/query";
import { retryCatalog, useCatalog } from "../lib/catalog";
import { sentence } from "../lib/format";
import { useJobs } from "../lib/jobs";
import { useLinkMode } from "../lib/linkMode";
import { latest } from "../lib/useLatest";
import { Link, titlePath } from "../router";
import { Blank, Picture } from "../titles/Picture";
import { cardFacts } from "../titles/words";
import { Button } from "../ui/Button";
import { HorizontalRail } from "../ui/HorizontalRail";
import { Notice } from "../ui/Notice";
import { Skeleton } from "../ui/Skeleton";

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

function PosterCard({ card }: { card: TitleCard }) {
  return (
    <Link
      href={titlePath(card.id)}
      aria-label={[card.name, cardFacts(card)].filter(Boolean).join(", ")}
      className="group/card block rounded-[0.625rem] tv:focus:outline-none"
    >
      {/* On a TV the card grows with its ring when it has focus, and the link keeps the place arrow keys measure. */}
      <div className="flex min-w-0 flex-col gap-1.5 rounded-[0.625rem] tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
        <div className="relative aspect-2/3 overflow-hidden rounded-[0.625rem] bg-raised inset-ring inset-ring-white/10 group-hover/card:inset-ring-white/30">
          <Picture
            src={artUrl(card.id, "poster")}
            alt=""
            className="absolute inset-0 size-full object-cover"
            fallback={<Blank kind={card.kind} />}
          />
        </div>
        <p className="line-clamp-2 text-sm leading-[1.3] font-medium text-ink tv:hidden" title={card.name}>
          {card.name}
        </p>
        <p className="text-[13px] text-pencil tabular-nums max-sm:leading-[normal] tv:hidden">{cardFacts(card)}</p>
      </div>
    </Link>
  );
}

/** The Explore filters that list the same titles as a themed Home rail. */
export function railExploreFilter(rail: HomeRail): ExploreFilter {
  return { ...DEFAULT_EXPLORE, type: rail.kind, sort: rail.sort, genre: rail.genre };
}

function SeeMore({ filter }: { filter: ExploreFilter }) {
  return (
    <Link
      href={explorePath(filter)}
      className="relative hit-area inline-flex min-h-11 items-center gap-0.5 text-sm font-medium text-soft hover:text-ink tv:hidden sm:h-10 sm:min-h-0 sm:gap-1 sm:rounded-[0.625rem] sm:bg-raised sm:pr-2.5 sm:pl-3.5 sm:font-semibold sm:text-ink sm:inset-ring sm:inset-ring-rule sm:hover:bg-white/8"
    >
      See more
      <ChevronRightIcon aria-hidden="true" className="size-4" />
    </Link>
  );
}

function ThemedRail({ rail }: { rail: HomeRail }) {
  return (
    <HorizontalRail
      title={rail.title}
      label={rail.title}
      gapClass="gap-3.5 max-sm:gap-2"
      controls={<SeeMore filter={railExploreFilter(rail)} />}
    >
      {rail.cards.map((card) => (
        <li key={card.id} className="w-[12.25rem] flex-none snap-start max-sm:w-28 tv:w-[8.9167rem]">
          <PosterCard card={card} />
        </li>
      ))}
    </HorizontalRail>
  );
}

function DiscoverySkeleton() {
  return (
    <div
      role="status"
      aria-label="Loading trending titles"
      aria-busy="true"
      className="flex flex-col gap-7 sm:gap-12 tv:gap-[1.6667rem]"
    >
      {[0, 1].map((rail) => (
        <section key={rail} aria-hidden="true" className="flex flex-col gap-3.5 max-sm:gap-2 tv:gap-[0.8333rem]">
          <Skeleton className="h-5 w-40" />
          <div className="flex gap-4 overflow-hidden max-sm:gap-3 tv:gap-[1.1667rem]">
            {Array.from({ length: 6 }, (_, at) => (
              <div key={at} className="w-[12.25rem] flex-none max-sm:w-28 tv:w-[8.9167rem]">
                <Skeleton className="aspect-2/3 w-full" />
                <Skeleton className="mt-1.5 h-4 w-3/4" />
                <Skeleton className="mt-1.5 h-3 w-1/2" />
              </div>
            ))}
          </div>
        </section>
      ))}
    </div>
  );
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
  const enabled = !linkMode && !offline && catalog.online === true;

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
