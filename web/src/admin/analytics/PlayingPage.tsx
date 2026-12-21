import { useEffect } from "react";
import type { LiveStream } from "../../api";
import { setTitle } from "../../lib/brand";
import { navigate, playingPath } from "../../router";
import { Header } from "../../ui/Header";
import { Skeleton } from "../../ui/Skeleton";
import { BackLink, SearchBox, StateFilter } from "./parts";
import { type PlayKind } from "./ranges";
import { LiveProblem, StreamTable } from "./StreamRow";
import { useLive } from "./useLive";
import { liveLine, NO_STREAMS_MATCH, SEARCH_LIVE, streams as streamCount, streamText, TABLES, TITLES } from "./words";

function matches(stream: LiveStream, needle: string): boolean {
  if (needle === "") return true;
  const { person, title, detail } = streamText(stream);
  return [person, title, detail ?? ""].join(" ").toLowerCase().includes(needle);
}

function countStates(streams: LiveStream[]): Record<PlayKind, number> {
  const buffering = streams.filter((stream) => stream.state === "buffering").length;
  const paused = streams.filter((stream) => stream.state === "paused").length;
  return { all: streams.length, buffering, paused };
}

/** Every live stream, with search and a state filter. */
export function PlayingPage({ query, kind }: { query: string; kind: PlayKind }) {
  useEffect(() => setTitle(TITLES.playingNow, true), []);
  const { streams, problem, again } = useLive();
  const needle = query.trim().toLowerCase();
  const found = streams?.filter((stream) => matches(stream, needle)) ?? [];
  const counts = countStates(found);
  const shown = kind === "all" ? found : found.filter((stream) => stream.state === kind);
  const pickKind = (next: PlayKind) => {
    if (next !== kind) navigate(playingPath({ query, kind: next }));
  };
  const setQuery = (next: string) => {
    if (next !== query) navigate(playingPath({ query: next, kind }), { replace: true });
  };
  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="shell flex flex-col gap-7 pb-20 leading-[1.45]">
        <section aria-labelledby="all-live-h" className="pt-2 sm:pt-6">
          <BackLink gap={6} />
          <h1
            id="all-live-h"
            className="mt-2 text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
          >
            {TITLES.playingNow}
          </h1>
          {streams !== null ? (
            <p className="mt-2.5 flex flex-wrap gap-x-2 gap-y-0.5 text-[14px] leading-[1.45] tabular-nums max-sm:block">
              <span>{streamCount(streams.length)}</span>
              <span aria-hidden="true" className="text-pencil max-sm:ml-[0.3em]">
                ·
              </span>{" "}
              <span>{liveLine(counts.buffering, counts.paused)}</span>
            </p>
          ) : (
            problem === null && <Skeleton className="mt-2.5 h-5 w-60 max-w-full" />
          )}
        </section>
        <section aria-label="All streams">
          <div className="mb-2.5 flex flex-wrap items-center gap-x-4 gap-y-2.5">
            <SearchBox
              label={SEARCH_LIVE.label}
              placeholder={SEARCH_LIVE.placeholder}
              value={query}
              onChange={setQuery}
              className="flex-[0_1_280px] max-sm:flex-[1_1_100%] max-sm:w-full"
            />
            <StateFilter value={kind} counts={counts} onChange={pickKind} />
          </div>
          {streams === null ? (
            problem !== null ? (
              <LiveProblem problem={problem} onRetry={again} />
            ) : (
              <Skeleton className="h-[1023px] w-full max-sm:h-[2054px]" />
            )
          ) : (
            <>
              <StreamTable label={TABLES.allStreams} streams={shown} />
              {shown.length === 0 && (
                <p className="m-0 border-t border-white/8 py-[13px] text-[14px] leading-[1.45] text-pencil">
                  {NO_STREAMS_MATCH}
                </p>
              )}
            </>
          )}
        </section>
      </main>
    </div>
  );
}
