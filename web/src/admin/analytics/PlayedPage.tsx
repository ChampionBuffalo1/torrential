import { type ReactNode, useEffect, useRef, useState } from "react";
import { setTitle } from "../../lib/brand";
import { navigate, playedPath } from "../../router";
import { Button } from "../../ui/Button";
import { Header } from "../../ui/Header";
import { GhostRows, PLAYED_COLUMNS, PlayRow } from "./PlayRow";
import { BackLink, DayHeading, Problem, RangeControl, RowTable, SearchBox } from "./parts";
import { RANGE_OPTIONS, type AnalyticsRange } from "./ranges";
import { useDeletePlay } from "./useDeletePlay";
import { PLAYS_DEBOUNCE_MS, PLAY_PAGE_SIZE, usePlays } from "./usePlays";
import {
  ACTIONS,
  allPlaysShown,
  dayHeading,
  LOADING_PLAYS,
  NO_PLAYS_MATCH,
  NOTHING_PLAYED,
  PLAYS_FILTER_LABEL,
  PLAYS_RANGE_LABEL,
  playsSummary,
  SEARCH_PLAYS,
  TABLES,
  TITLES,
} from "./words";

const RESTORE_SEARCH = "playedSearch";

function remembersSearch(): boolean {
  const state = history.state;
  return Boolean(state?.inApp || state?.[RESTORE_SEARCH]);
}

function dayStart(unixSeconds: number): number {
  const at = new Date(unixSeconds * 1000);
  return new Date(at.getFullYear(), at.getMonth(), at.getDate()).getTime() / 1000;
}

export function PlayedPage({ range, query }: { range: AnalyticsRange; query: string }) {
  useEffect(() => setTitle(TITLES.whatWasPlayed, true), []);
  const [text, setText] = useState(() => (remembersSearch() ? query : ""));
  useEffect(() => {
    if (history.state?.[RESTORE_SEARCH]) return;
    history.replaceState({ ...(history.state ?? {}), [RESTORE_SEARCH]: true }, "", location.href);
  }, []);
  const committed = useRef(query);
  const edited = useRef(false);
  useEffect(() => {
    if (query !== committed.current) {
      committed.current = query;
      setText(query);
    }
  }, [query]);
  useEffect(() => {
    if (!edited.current) return;
    const words = text.trim();
    if (words === committed.current) return;
    const timer = setTimeout(() => {
      committed.current = words;
      navigate(playedPath({ range, query: words }), { replace: true });
    }, PLAYS_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  });

  const { state, loadMore, retry, retryMore, deleted } = usePlays({ range, query, limit: PLAY_PAGE_SIZE });
  const { ask, dialog } = useDeletePlay(deleted);
  const sentinel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (state.status !== "ready" || state.next === null || state.loadingMore || state.moreError !== null) return;
    const node = sentinel.current;
    if (!node || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadMore();
      },
      { rootMargin: "600px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [state.status, state.next, state.loadingMore, state.moreError, loadMore]);

  const dayCounts = new Map<number, number>();
  for (const play of state.plays) {
    const day = dayStart(play.started_at);
    dayCounts.set(day, (dayCounts.get(day) ?? 0) + 1);
  }
  for (const day of state.totals?.days ?? []) dayCounts.set(day.start, day.plays);

  const total = state.totals?.plays ?? state.plays.length;
  const rows: ReactNode[] = [];
  if (state.status === "loading") {
    rows.push(<GhostRows key="opening" count={8} />);
  } else if (state.status === "ready") {
    let lastDay: number | null = null;
    for (const play of state.plays) {
      const day = dayStart(play.started_at);
      if (day !== lastDay) {
        rows.push(<DayHeading key={`day-${day}`} day={dayHeading(day)} plays={dayCounts.get(day) ?? 0} />);
        lastDay = day;
      }
      rows.push(<PlayRow key={play.id} play={play} started="time" onDelete={ask} />);
    }
    if (state.next !== null && state.moreError === null) {
      rows.push(<GhostRows key="more" count={4} />);
    }
  }

  const footer =
    state.status === "loading"
      ? LOADING_PLAYS
      : state.next !== null
        ? LOADING_PLAYS
        : total > 1
          ? allPlaysShown(total)
          : "";

  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main aria-labelledby="all-played-h" className="text-sm leading-[1.45]">
        <div className="shell flex flex-col gap-3.5 pb-10">
          <section aria-labelledby="all-played-h" className="pt-6 max-sm:pt-2">
            <div className="flex">
              <BackLink />
            </div>
            <h1
              id="all-played-h"
              className="mt-2 w-fit text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
            >
              {TITLES.whatWasPlayed}
            </h1>
            <p className="mt-2.5 tabular-nums">
              {state.totals ? (
                playsSummary(state.totals.plays, state.totals.people)
              ) : (
                <span aria-hidden="true">&nbsp;</span>
              )}
            </p>
          </section>
          <section aria-label="All plays">
            <div
              role="group"
              aria-label={PLAYS_FILTER_LABEL}
              className="sticky top-0 z-[2] -mx-1 flex flex-wrap items-center gap-x-3 gap-y-2 bg-paper px-1 py-2.5"
            >
              <div className="flex max-sm:w-full">
                <RangeControl
                  label={PLAYS_RANGE_LABEL}
                  value={range}
                  options={RANGE_OPTIONS}
                  onChange={(next) => navigate(playedPath({ range: next, query: committed.current }))}
                />
              </div>
              <div className="flex max-w-[280px] min-w-[150px] flex-[1_1_200px] max-sm:w-full max-sm:max-w-none max-sm:basis-full">
                <SearchBox
                  label={SEARCH_PLAYS.label}
                  placeholder={SEARCH_PLAYS.placeholder}
                  value={text}
                  onChange={(next) => {
                    edited.current = true;
                    setText(next);
                  }}
                  compact
                  className="w-full"
                />
              </div>
            </div>
            {state.status === "failed" ? (
              <div className="flex flex-wrap items-center gap-3 py-2">
                {state.error && <Problem problem={state.error} what="plays" />}
                <Button size="small" variant="quiet" onClick={retry}>
                  {ACTIONS.tryAgain}
                </Button>
              </div>
            ) : (
              <>
                <RowTable label={TABLES.whatWasPlayed} variant="played" columns={PLAYED_COLUMNS}>
                  {rows}
                </RowTable>
                {state.status === "ready" && state.plays.length === 0 && (
                  <p className="m-0 border-t border-white/[0.07] py-3.5 text-pencil">
                    {query.trim() ? NO_PLAYS_MATCH : NOTHING_PLAYED}
                  </p>
                )}
                {state.moreError !== null ? (
                  <div className="flex flex-wrap items-center gap-3 border-t border-white/[0.07] pt-3 text-[13px] text-pencil tabular-nums">
                    <Problem problem={state.moreError} what="more plays" />
                    <Button size="small" variant="quiet" onClick={retryMore}>
                      {ACTIONS.tryAgain}
                    </Button>
                  </div>
                ) : (
                  <p
                    aria-live="polite"
                    className="m-0 border-t border-white/[0.07] pt-3 text-[13px] text-pencil tabular-nums"
                  >
                    {footer}
                  </p>
                )}
              </>
            )}
            <div ref={sentinel} aria-hidden="true" className="h-px w-full" />
          </section>
        </div>
        {dialog}
      </main>
    </div>
  );
}
