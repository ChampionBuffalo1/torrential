import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { type AnalyticsRange } from "./ranges";
import { rangeLast, TITLES } from "./words";

export function MostWatched({ range }: { range: AnalyticsRange }) {
  return (
    <>
      <SectionHeading id="most-h" title={TITLES.mostWatched} />
      <p className="mt-0.5 mb-4 text-[13px] text-pencil">{rangeLast(range)}</p>
      <div aria-hidden="true" className="flex flex-col gap-4">
        {[0, 1, 2, 3, 4].map((row) => (
          <div key={row} className="flex items-center gap-3.5">
            <Skeleton className="h-[63px] w-28 shrink-0" />
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <Skeleton className="h-4 w-32 max-w-full" />
              <Skeleton className="h-3 w-20" />
            </div>
          </div>
        ))}
      </div>
    </>
  );
}
