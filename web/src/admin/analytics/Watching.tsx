import { useState } from "react";
import { type ApiError, watching } from "../../api";
import { useAnswer } from "../../lib/useLatest";
import { Button } from "../../ui/Button";
import { Skeleton } from "../../ui/Skeleton";
import { Chart } from "./chart";
import { Problem, RangeControl, SectionHeading } from "./parts";
import { RANGE_OPTIONS, type AnalyticsRange } from "./ranges";
import { ACTIONS, NOTHING_WATCHED, RANGE_LABEL, TITLES, WATCH_TIME_OFF } from "./words";

/** The watch report for `range`, asked for by both Watching and Most watched. */
export function useWatching(range: AnalyticsRange, refresh: number) {
  const [attempt, setAttempt] = useState(0);
  const answer = useAnswer((signal) => watching(range, signal), [range], attempt + refresh);
  return { ...answer, again: () => setAttempt((count) => count + 1) };
}

/** A failed section: what the engine said, and a button to ask again. */
export function Failed({ problem, again }: { problem: ApiError; again: () => void }) {
  return (
    <div className="flex flex-wrap items-center gap-3">
      <Problem problem={problem} what="watching" />
      <Button size="small" onClick={again}>
        {ACTIONS.tryAgain}
      </Button>
    </div>
  );
}

export function Watching({
  range,
  onRange,
  refresh,
}: {
  range: AnalyticsRange;
  onRange: (range: AnalyticsRange) => void;
  refresh: number;
}) {
  const { value: report, problem, again } = useWatching(range, refresh);
  return (
    <div>
      <SectionHeading id="watch-h" title={TITLES.watching} className="mb-[18px] max-sm:gap-y-2.5">
        <RangeControl label={RANGE_LABEL} value={range} options={RANGE_OPTIONS} onChange={onRange} />
      </SectionHeading>
      {problem !== null ? (
        <Failed problem={problem} again={again} />
      ) : report === null ? (
        <div aria-hidden="true" className="flex flex-col gap-3">
          <Skeleton className="h-8 w-48 max-w-full" />
          <Skeleton className="h-[260px] w-full" />
        </div>
      ) : report.tracking === "off" ? (
        <p className="m-0 text-sm text-pencil">{WATCH_TIME_OFF}</p>
      ) : report.hours === 0 ? (
        <p className="m-0 text-sm text-pencil">{NOTHING_WATCHED}</p>
      ) : (
        <Chart range={range} report={report} />
      )}
    </div>
  );
}
