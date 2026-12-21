import { playedPath } from "../../router";
import { Skeleton } from "../../ui/Skeleton";
import { RangeControl, SectionHeading } from "./parts";
import { RANGE_OPTIONS, type AnalyticsRange } from "./ranges";
import { PLAYS_RANGE_LABEL, SEE_MORE_PLAYED, TITLES } from "./words";

export function WhatWasPlayed({ range, onRange }: { range: AnalyticsRange; onRange: (range: AnalyticsRange) => void }) {
  return (
    <>
      <SectionHeading
        id="played-h"
        title={TITLES.whatWasPlayed}
        more={{ kind: "link", href: playedPath({ range }), label: SEE_MORE_PLAYED }}
      >
        <RangeControl label={PLAYS_RANGE_LABEL} value={range} options={RANGE_OPTIONS} onChange={onRange} />
      </SectionHeading>
      <div aria-hidden="true" className="mt-2 flex flex-col gap-2">
        <Skeleton className="h-5 w-full" />
        <Skeleton className="h-[230px] w-full" />
      </div>
    </>
  );
}
