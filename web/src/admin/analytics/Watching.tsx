import { Skeleton } from "../../ui/Skeleton";
import { RangeControl, SectionHeading } from "./parts";
import { RANGE_OPTIONS, type AnalyticsRange } from "./ranges";
import { RANGE_LABEL, TITLES } from "./words";

export function Watching({ range, onRange }: { range: AnalyticsRange; onRange: (range: AnalyticsRange) => void }) {
  return (
    <div>
      <SectionHeading id="watch-h" title={TITLES.watching} className="mb-[18px]">
        <RangeControl label={RANGE_LABEL} value={range} options={RANGE_OPTIONS} onChange={onRange} />
      </SectionHeading>
      <div aria-hidden="true" className="flex flex-col gap-3">
        <Skeleton className="h-8 w-48 max-w-full" />
        <Skeleton className="h-[260px] w-full" />
      </div>
    </div>
  );
}
