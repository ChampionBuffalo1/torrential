import { playingPath } from "../../router";
import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { LiveProblem, StreamTable } from "./StreamRow";
import type { Live } from "./useLive";
import { NO_STREAMS_MATCH, SEE_MORE_LIVE, TABLES, TITLES } from "./words";

/** The overview's five busiest live streams. */
export function PlayingNow({ live }: { live: Live }) {
  const { streams, problem, again } = live;
  const more =
    streams !== null && streams.length > 5
      ? { kind: "link" as const, href: playingPath(), label: SEE_MORE_LIVE }
      : undefined;
  return (
    <>
      <SectionHeading id="playing-h" title={TITLES.playingNow} more={more} />
      {streams === null ? (
        problem !== null ? (
          <div className="h-[238px] max-sm:h-[428px]">
            <LiveProblem problem={problem} onRetry={again} />
          </div>
        ) : (
          <Skeleton className="h-[238px] w-full max-sm:h-[428px]" />
        )
      ) : streams.length === 0 ? (
        <div className="h-[238px] max-sm:h-[428px]">
          <p className="m-0 border-t border-white/8 py-[13px] text-[14px] leading-[1.45] text-pencil">
            {NO_STREAMS_MATCH}
          </p>
        </div>
      ) : (
        <StreamTable label={TABLES.playingNow} streams={streams.slice(0, 5)} />
      )}
    </>
  );
}
