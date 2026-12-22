import { artUrl } from "../../api";
import { Blank, Picture } from "../../titles/Picture";
import { Skeleton } from "../../ui/Skeleton";
import type { WatchData } from "./chart.parts";
import { TitleLink } from "./parts";
import { Failed, useWatching } from "./Watching";
import type { AnalyticsRange } from "./ranges";
import { hoursTime, NOTHING_WATCHED, people, rangeLast, TITLES } from "./words";

const LIST =
  "no-scrollbar m-0 flex list-none flex-col gap-4 p-0 max-sm:-mx-4 max-sm:snap-x max-sm:snap-proximity max-sm:scroll-px-4 max-sm:flex-row max-sm:gap-3 max-sm:overflow-x-auto max-sm:px-4";
const ITEM =
  "flex items-center gap-3.5 max-sm:w-[204px] max-sm:flex-none max-sm:snap-start max-sm:flex-col max-sm:items-stretch max-sm:gap-2.5";
const ART = "relative h-[63px] w-28 shrink-0 overflow-hidden rounded-lg bg-raised max-sm:h-[115px] max-sm:w-[204px]";
const WORDS = "min-w-0 text-sm leading-[1.45] max-sm:grid max-sm:grid-cols-[1fr_auto]";

function TopList({ top }: { top: WatchData["top"] }) {
  return (
    <ol className={LIST}>
      {top.map((item) => (
        <li key={item.title ?? item.name} className="max-sm:flex-none max-sm:snap-start">
          <TitleLink title={item.title} className={`group/title rounded-lg ${ITEM}`}>
            <div className={ART}>
              <Picture
                src={item.title === null ? null : artUrl(item.title, "background")}
                alt=""
                className="size-full object-cover"
                fallback={<Blank kind={item.kind} />}
              />
            </div>
            <div className={WORDS}>
              <div
                className={`font-medium text-ink max-sm:col-span-2 ${item.title ? "group-hover/title:underline" : ""}`}
              >
                {item.name}
              </div>
              <div className="text-[13px] tabular-nums">{hoursTime(item.hours)}</div>
              <div className="text-[13px] text-pencil">{people(item.people)}</div>
            </div>
          </TitleLink>
        </li>
      ))}
    </ol>
  );
}

function LoadingList() {
  return (
    <ol aria-hidden="true" className={LIST}>
      {[0, 1, 2, 3, 4].map((row) => (
        <li key={row} className={ITEM}>
          <Skeleton className="h-[63px] w-28 shrink-0 max-sm:h-[115px] max-sm:w-[204px]" />
          <div
            className={`${WORDS} flex flex-1 flex-col gap-1.5 max-sm:grid max-sm:grid-cols-[1fr_auto] max-sm:gap-0.5`}
          >
            <Skeleton className="h-4 w-32 max-w-full max-sm:col-span-2" />
            <Skeleton className="h-3 w-20" />
            <Skeleton className="h-3 w-20" />
          </div>
        </li>
      ))}
    </ol>
  );
}

export function MostWatched({ range, refresh }: { range: AnalyticsRange; refresh: number }) {
  const { value: report, problem, again } = useWatching(range, refresh);
  if (report?.tracking === "off") return null;
  return (
    <>
      <h2 id="most-h" className="m-0 text-lg leading-[1.4] font-semibold text-ink">
        {TITLES.mostWatched}
      </h2>
      <p className="mt-0.5 mb-4 text-[13px] leading-[1.45] text-pencil">{rangeLast(range)}</p>
      {problem !== null ? (
        <Failed problem={problem} again={again} />
      ) : report === null ? (
        <LoadingList />
      ) : report.hours === 0 ? (
        <p className="m-0 text-sm text-pencil">{NOTHING_WATCHED}</p>
      ) : (
        <TopList top={report.top} />
      )}
    </>
  );
}
