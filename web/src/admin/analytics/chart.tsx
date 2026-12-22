import { type KeyboardEvent, type PointerEvent, useRef, useState } from "react";
import { isTv } from "../../lib/tv";
import { axisTicks, bucketName, tickLabel, type WatchData } from "./chart.parts";
import type { AnalyticsRange } from "./ranges";
import { changeWord, chartAria, hoursTime } from "./words";

/** Keys that move between bars, and where each goes from bar `at` of `n`. */
const MOVES: Record<string, (at: number, n: number) => number> = {
  ArrowLeft: (at) => at - 1,
  ArrowRight: (at) => at + 1,
  Home: () => 0,
  End: (_, n) => n - 1,
};

/**
 * Watch time in each hour, day or week. Hovering, focusing or tapping a bar changes the big number
 * to it. The bars are one tab stop, and the arrow keys move between them; on a TV, each bar is its
 * own stop.
 */
export function Chart({ range, report }: { range: AnalyticsRange; report: WatchData }) {
  const { buckets } = report;
  const [hovered, setHovered] = useState<number | null>(null);
  const [focused, setFocused] = useState<number | null>(null);
  // The bar Tab lands on: the last one it was on, or the latest.
  const [kept, setStop] = useState(Infinity);
  const stop = Math.min(kept, buckets.length - 1);
  const bars = useRef<(HTMLSpanElement | null)[]>([]);
  const { limit, ticks } = axisTicks(buckets);
  const raw = hovered ?? focused;
  const active = raw !== null && raw < buckets.length ? raw : null;
  const current = active === null ? null : (buckets[active] ?? null);
  const title = chartAria(report.hours, report.change, range);
  const pad = range === "24h" || range === "30d" ? "px-[1.5px]" : "px-[5px]";
  const tv = isTv();
  const big = current === null ? hoursTime(report.hours) : hoursTime(current.hours);
  const small =
    current === null
      ? changeWord(report.change, range)
      : bucketName(range, current.start, active === buckets.length - 1);
  // The whole plot answers a pointer, so a finger finds a bar too narrow to tap by sliding along it.
  const point = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const at = Math.floor(((event.clientX - box.left) / box.width) * buckets.length);
    setHovered(Math.min(buckets.length - 1, Math.max(0, at)));
  };
  const move = (event: KeyboardEvent<HTMLSpanElement>, from: number) => {
    const to = MOVES[event.key]?.(from, buckets.length);
    if (to === undefined || event.metaKey || event.ctrlKey || event.altKey) return;
    event.preventDefault();
    bars.current[Math.min(buckets.length - 1, Math.max(0, to))]?.focus();
  };
  return (
    <>
      <p className="m-0 flex flex-wrap items-baseline gap-x-3 gap-y-0.5 text-sm leading-[1.45]">
        <span className="text-[32px] leading-[1.2] font-semibold tracking-[-0.02em] text-ink">{big}</span>
        <span>{small}</span>
      </p>
      <div className="mt-5 grid grid-cols-[minmax(0,1fr)_34px]">
        <div
          role="group"
          aria-label={title}
          onPointerDown={point}
          onPointerMove={point}
          // A tap keeps its bar's figures showing; a mouse that leaves hides them.
          onPointerLeave={(event) => event.pointerType === "mouse" && setHovered(null)}
          className="relative h-[216px] touch-pan-y"
        >
          {ticks.map((tick) => (
            <span
              key={tick.hours}
              aria-hidden="true"
              className="absolute inset-x-0 h-px bg-white/[0.07]"
              style={{ bottom: `${tick.bottom}%` }}
            />
          ))}
          <div className="absolute inset-0 flex items-stretch">
            {buckets.map((bucket, index) => {
              const name = bucketName(range, bucket.start, index === buckets.length - 1);
              const dim = active !== null && active !== index ? "opacity-40" : "";
              return (
                <span
                  key={bucket.start}
                  ref={(bar) => {
                    bars.current[index] = bar;
                  }}
                  tabIndex={tv || index === stop ? 0 : -1}
                  role="img"
                  aria-label={`${name} · ${hoursTime(bucket.hours)}`}
                  onFocus={() => {
                    setFocused(index);
                    setStop(index);
                  }}
                  onBlur={() => setFocused(null)}
                  onKeyDown={(event) => move(event, index)}
                  className={`flex min-w-0 flex-1 items-end justify-center outline-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-[-2px] focus-visible:outline-action ${pad}`}
                >
                  <span
                    aria-hidden="true"
                    className={`w-full max-w-[28px] rounded-t-[4px] bg-action ${dim}`}
                    style={{ height: `${(bucket.hours / limit) * 100}%` }}
                  />
                </span>
              );
            })}
          </div>
        </div>
        <div aria-hidden="true" className="relative text-xs leading-[1.45] text-pencil">
          {ticks.map((tick) => (
            <span key={tick.hours} className="absolute right-0 translate-y-1/2" style={{ bottom: `${tick.bottom}%` }}>
              {tick.hours === 0 ? "0" : `${tick.hours} h`}
            </span>
          ))}
        </div>
        <div aria-hidden="true" className="mt-2 flex text-xs leading-[1.45] text-pencil">
          {buckets.map((bucket, index) => (
            <span key={bucket.start} className="flex h-[18px] min-w-0 flex-1 justify-center whitespace-nowrap">
              {tickLabel(range, bucket.start, index)}
            </span>
          ))}
        </div>
      </div>
    </>
  );
}
