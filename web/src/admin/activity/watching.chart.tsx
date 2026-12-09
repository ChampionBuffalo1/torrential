import { Fragment, type KeyboardEvent, type PointerEvent, useRef, useState, useSyncExternalStore } from "react";
import type { Range, WatchTime } from "../../api";
import { isTv } from "../../lib/tv";
import { axisLabel, bucketName } from "../chart";
import type { Show } from "./duration";
import { duration } from "./duration";
import { CARD } from "./parts";
import { RANGES } from "./ranges";
import { gridlines, KINDS, stack } from "./watching.parts";

/** The plot's height and baseline in its view box, which leave room for the top gridline's label. */
const [HEIGHT, BASE, ROOM] = [240, 220, 210];
/** Tailwind's `max-sm`, where a label under every bar would overlap the next. */
const NARROW = "(width < 40rem)";
/** Keys that move between bars, and where each goes from bar `at` of `n`. */
const MOVES: Record<string, (at: number, n: number) => number> = {
  ArrowLeft: (at) => at - 1,
  ArrowRight: (at) => at + 1,
  Home: () => 0,
  End: (_, n) => n - 1,
};

function subscribeNarrow(changed: () => void): () => void {
  const query = matchMedia(NARROW);
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
}

type Props = {
  person: string | null;
  range: Range;
  show: Show;
  report: Extract<WatchTime, { tracking: "on" }>;
};

/**
 * Watch time in each day, week or month: by kind for everyone, or one person against everyone
 * else. The bars are one tab stop, and the arrow keys move between them. On a TV, where the
 * remote's arrows move focus across the whole page, each bar is its own stop.
 */
export function Chart({ person, range, show, report }: Props) {
  const { buckets } = report;
  const [hovered, setHovered] = useState<number | null>(null);
  const [focused, setFocused] = useState<number | null>(null);
  // The bar Tab lands on: the last one it was on, or the latest.
  const [kept, setStop] = useState(Infinity);
  const stop = Math.min(kept, buckets.length - 1);
  const bars = useRef<(SVGGElement | null)[]>([]);
  const narrow = useSyncExternalStore(subscribeNarrow, () => matchMedia(NARROW).matches);
  const every = range === "30d" ? 7 : range === "7d" ? 1 : narrow ? 2 : 1;
  const stacks = buckets.map((bucket) => stack(bucket, person));
  const totals = stacks.map((parts) => parts.reduce((sum, part) => sum + part.hours, 0));
  const lines = gridlines(Math.max(0, ...totals), show);
  const top = lines.at(-1)!;
  const label = (line: number) => (line === 0 ? "0" : duration(line, show));
  const y = (value: number) => BASE - (value / top) * ROOM;
  const width = 1000 / buckets.length;
  const title = `Time watched each ${RANGES[range].each}${person === null ? "" : `, ${person} against everyone`}`;
  const told = (i: number) => {
    const head = `${bucketName(range, buckets[i]!.start)} · ${duration(totals[i]!, show)}`;
    return {
      head,
      rest: stacks[i]!.filter((part) => part.hours > 0).map((p) => `${p.name} ${duration(p.hours, show)}`),
    };
  };
  const active = hovered ?? focused;
  const shown = active === null ? null : told(active);
  const at = active === null ? 0 : ((active + 0.5) / buckets.length) * 100;
  const legend: { name: string; color: string }[] = person === null ? KINDS : stacks[0]!;
  const tv = isTv();
  const move = (event: KeyboardEvent<SVGGElement>, from: number) => {
    const to = MOVES[event.key]?.(from, buckets.length);
    if (to === undefined || event.metaKey || event.ctrlKey || event.altKey) return;
    event.preventDefault();
    bars.current[Math.min(buckets.length - 1, Math.max(0, to))]?.focus();
  };
  // The whole plot answers a pointer, so a finger finds a bar too narrow to tap by sliding along it.
  const point = (event: PointerEvent<SVGSVGElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const i = Math.floor(((event.clientX - box.left) / box.width) * buckets.length);
    setHovered(Math.min(buckets.length - 1, Math.max(0, i)));
  };
  return (
    <section aria-labelledby="watched-each" className={`${CARD} flex flex-col gap-3.5 px-4.5 pt-4.5 pb-3.5`}>
      <div className="flex flex-wrap items-baseline justify-between gap-x-5 gap-y-2">
        <h3 id="watched-each" className="text-sm font-medium text-ink">
          {title}
        </h3>
        <ul role="list" className="flex flex-wrap gap-x-4 gap-y-1.5 text-[0.8125rem] text-soft">
          {legend.map(({ name, color }) => (
            <li key={name} className="flex items-center gap-1.5">
              <span aria-hidden="true" className="size-2 rounded-xs" style={{ background: color }} />
              {name}
            </li>
          ))}
        </ul>
      </div>
      <div className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-2">
        <div aria-hidden="true" className="relative h-60 text-right text-xs whitespace-nowrap text-pencil tabular-nums">
          {/* The widest label, unseen, sets the axis's width. */}
          <span className="invisible">{label(top)}</span>
          {lines.map((line) => (
            <span
              key={line}
              className="absolute right-0 -translate-y-1/2"
              style={{ top: `${(y(line) / HEIGHT) * 100}%` }}
            >
              {label(line)}
            </span>
          ))}
        </div>
        <div className="relative">
          <svg
            role="group"
            aria-label={title}
            viewBox={`0 0 1000 ${HEIGHT}`}
            preserveAspectRatio="none"
            onPointerDown={point}
            onPointerMove={point}
            // A tap keeps its bar's figures showing; a mouse that leaves hides them.
            onPointerLeave={(event) => event.pointerType === "mouse" && setHovered(null)}
            className="block h-60 w-full touch-pan-y"
          >
            {lines.map((line) => (
              <line
                key={line}
                x1={0}
                x2={1000}
                y1={y(line)}
                y2={y(line)}
                stroke={line === 0 ? "var(--color-pencil)" : "var(--color-rule)"}
                vectorEffect="non-scaling-stroke"
              />
            ))}
            {buckets.map((bucket, i) => {
              const { head, rest } = told(i);
              let below = 0;
              return (
                <g
                  key={bucket.start}
                  ref={(bar) => {
                    bars.current[i] = bar;
                  }}
                  tabIndex={tv || i === stop ? 0 : -1}
                  role="img"
                  aria-label={[head, ...rest].join(", ")}
                  onFocus={() => {
                    setFocused(i);
                    setStop(i);
                  }}
                  onBlur={() => setFocused(null)}
                  onKeyDown={(event) => move(event, i)}
                  className="group/bar outline-none"
                >
                  <rect
                    x={i * width}
                    y={0}
                    width={width}
                    height={BASE}
                    fill={active === i ? "rgb(255 255 255 / 0.06)" : "transparent"}
                  />
                  {stacks[i]!.map((part) => {
                    if (part.hours === 0) return null;
                    below += part.hours;
                    return (
                      <rect
                        key={part.name}
                        x={i * width + width * 0.17}
                        y={y(below)}
                        width={width * 0.66}
                        height={(part.hours / top) * ROOM}
                        fill={part.color}
                      />
                    );
                  })}
                  {/* The focus ring, drawn inside the plot so the bars beside it do not cover it. */}
                  <rect
                    x={i * width + width * 0.05}
                    y={1}
                    width={width * 0.9}
                    height={BASE - 1}
                    fill="none"
                    vectorEffect="non-scaling-stroke"
                    className="stroke-transparent stroke-2 group-focus-visible/bar:stroke-action tv:stroke-3 tv:group-focus/bar:stroke-ink"
                  />
                </g>
              );
            })}
          </svg>
          <div
            aria-hidden="true"
            className="grid pt-1.5 text-center text-xs whitespace-nowrap text-pencil"
            style={{ gridTemplateColumns: `repeat(${buckets.length}, minmax(0, 1fr))` }}
          >
            {buckets.map((bucket, i) => (
              <span key={bucket.start} className={active === i ? "text-ink" : undefined}>
                {i % every === 0 ? axisLabel(range, bucket.start, buckets[i - every]?.start ?? null) : ""}
              </span>
            ))}
          </div>
          {shown && (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute -top-1 w-max max-w-full rounded-lg border border-rule bg-paper px-2.5 py-1.5 text-xs tabular-nums shadow-lg shadow-black/40"
              style={{ left: `${at}%`, transform: `translateX(-${at}%)` }}
            >
              {/* It wraps between parts, never inside one, to stay inside the plot. */}
              <span className="font-medium whitespace-nowrap text-ink">{shown.head}</span>
              {shown.rest.map((part) => (
                <Fragment key={part}>
                  {" "}
                  <span className="whitespace-nowrap text-pencil">· {part}</span>
                </Fragment>
              ))}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
