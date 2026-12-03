import { useState, useSyncExternalStore } from "react";
import type { Range, WatchTime } from "../api";
import { personColor } from "../lib/people";
import { amount, axisLabel, bucketName, gridStep, type Unit, unitFor } from "./chart";

export type Tracked = Extract<WatchTime, { tracking: "on" }>;

const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const BEFORE: Record<Range, string> = {
  "4w": "the 4 weeks before",
  "12w": "the 12 weeks before",
  year: "the year before",
};
const EACH: Record<Range, string> = { "4w": "day", "12w": "week", year: "month" };
const SPAN: Record<Range, string> = { "4w": "4 weeks", "12w": "12 weeks", year: "year" };
/** The plot's height and baseline in its view box, which leave room for the top gridline's label. */
const [HEIGHT, BASE, ROOM] = [240, 220, 210];
/** Tailwind's `max-sm`, where a label under every week or month would overlap the next. */
const NARROW = "(width < 40rem)";

function subscribeNarrow(changed: () => void): () => void {
  const query = matchMedia(NARROW);
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
}

function sum(values: number[]): number {
  return values.reduce((total, value) => total + value, 0);
}

/** The unit for every figure of `report`, so its smallest still reads. */
export function unitOf(report: Tracked): Unit {
  const { total, per_day, people, buckets } = report;
  return unitFor([total.hours, per_day, ...people.map((person) => person.hours), ...buckets.flatMap((b) => b.hours)]);
}

function Stat({ label, value, note, up }: { label: string; value: string; note: string | null; up?: boolean }) {
  return (
    <div className="flex flex-col gap-1 rounded-xl border border-rule bg-raised px-4 py-3.5">
      <p className="text-pencil">{label}</p>
      <p className="text-[1.75rem] font-medium tracking-tight text-ink tabular-nums">{value}</p>
      {note && <p className={`text-[0.8125rem] ${up ? "text-action" : "text-pencil"}`}>{note}</p>}
    </div>
  );
}

export function Stats({ report, range, unit }: { report: Tracked; range: Range; unit: Unit }) {
  const { total, busiest, people } = report;
  const watching = people.filter((person) => person.hours > 0);
  const most = watching.reduce<(typeof people)[number] | null>(
    (top, p) => (top && top.hours >= p.hours ? top : p),
    null,
  );
  const change = total.change;
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(12.5rem,1fr))] gap-3">
      <Stat
        label={`${unit.name} watched`}
        value={amount(total.hours, unit)}
        note={
          change === undefined ? null : `${change < 0 ? "−" : "+"}${Math.round(Math.abs(change))}% on ${BEFORE[range]}`
        }
        up={change !== undefined && change >= 0}
      />
      <Stat
        label="Per day, on average"
        value={amount(report.per_day, unit)}
        note={busiest && `Busiest: ${WEEKDAYS[busiest.weekday]} ${busiest.part}s`}
      />
      <Stat label="Titles started" value={String(report.started)} note={`${report.finished} finished`} />
      <Stat
        label="People watching"
        value={`${watching.length} of ${people.length}`}
        note={most && `Most: ${most.name}, ${Math.round((most.hours / total.hours) * 100)}%`}
      />
    </div>
  );
}

/** Watch time by person in each day, week or month, stacked in the order people were added. */
export function Chart({ report, range, unit }: { report: Tracked; range: Range; unit: Unit }) {
  const [active, setActive] = useState<number | null>(null);
  const narrow = useSyncExternalStore(subscribeNarrow, () => matchMedia(NARROW).matches);
  const every = range === "4w" ? 7 : narrow ? 2 : 1;
  const { buckets, people } = report;
  const totals = buckets.map((bucket) => sum(bucket.hours) * unit.per);
  const tallest = Math.max(0, ...totals);
  const step = gridStep(tallest);
  const top = step * Math.max(1, Math.ceil(tallest / step));
  const lines = Array.from({ length: Math.round(top / step) + 1 }, (_, i) => +(i * step).toFixed(2));
  const label = (line: number) => (line === 0 ? "0" : `${line.toLocaleString("en")} ${unit.short}`);
  const y = (value: number) => BASE - (value / top) * ROOM;
  const width = 1000 / buckets.length;
  const told = (i: number) => {
    const shares = people
      .map((person, place) => ({ name: person.name, hours: buckets[i]!.hours[place]! }))
      .filter((share) => share.hours > 0)
      .sort((a, b) => b.hours - a.hours);
    return {
      head: `${bucketName(range, buckets[i]!.start)} · ${amount(totals[i]! / unit.per, unit)}`,
      rest: shares.map((share) => `${share.name} ${amount(share.hours, unit)}`),
    };
  };
  const shown = active === null ? null : told(active);
  const at = active === null ? 0 : ((active + 0.5) / buckets.length) * 100;
  return (
    <section
      aria-labelledby="watched-each"
      className="flex flex-col gap-3.5 rounded-xl border border-rule bg-raised px-4.5 pt-4.5 pb-3.5"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-x-5 gap-y-2">
        <h2 id="watched-each" className="text-sm font-medium text-ink">
          {unit.name} watched each {EACH[range]}
        </h2>
        <ul role="list" className="flex flex-wrap gap-x-4 gap-y-1.5 text-[0.8125rem]">
          {people.map(
            (person, place) =>
              person.hours > 0 && (
                <li key={person.name} className="flex items-center gap-1.5">
                  <span aria-hidden="true" className="size-2 rounded-xs" style={{ background: personColor(place) }} />
                  {person.name}
                </li>
              ),
          )}
        </ul>
      </div>
      {tallest === 0 ? (
        <p className="text-sm text-pencil">No one watched in these {SPAN[range]}.</p>
      ) : (
        <div className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-2">
          <div
            aria-hidden="true"
            className="relative h-60 text-right text-xs whitespace-nowrap text-pencil tabular-nums"
          >
            {/* The widest label, unseen, sets the axis's width. */}
            <span className="invisible">{label(lines.at(-1)!)}</span>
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
              aria-label={`${unit.name} watched each ${EACH[range]} by person`}
              viewBox={`0 0 1000 ${HEIGHT}`}
              preserveAspectRatio="none"
              className="block h-60 w-full"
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
                if (totals[i] === 0) return null;
                const { head, rest } = told(i);
                let below = 0;
                return (
                  <g
                    key={bucket.start}
                    tabIndex={0}
                    role="img"
                    aria-label={[head, ...rest].join(", ")}
                    onMouseEnter={() => setActive(i)}
                    onMouseLeave={() => setActive(null)}
                    onFocus={() => setActive(i)}
                    onBlur={() => setActive(null)}
                    className="outline-none"
                  >
                    <rect
                      x={i * width}
                      y={0}
                      width={width}
                      height={BASE}
                      fill={active === i ? "rgb(255 255 255 / 0.06)" : "transparent"}
                    />
                    {bucket.hours.map((hours, place) => {
                      if (hours === 0) return null;
                      const value = hours * unit.per;
                      below += value;
                      return (
                        <rect
                          key={place}
                          x={i * width + width * 0.17}
                          y={y(below)}
                          width={width * 0.66}
                          height={(value / top) * ROOM}
                          fill={personColor(place)}
                        />
                      );
                    })}
                  </g>
                );
              })}
            </svg>
            <div
              aria-hidden="true"
              className="grid pt-1.5 text-center text-xs whitespace-nowrap text-pencil"
              style={{ gridTemplateColumns: `repeat(${buckets.length}, minmax(0, 1fr))` }}
            >
              {buckets.map((bucket, i) => {
                const label = i % every === 0 ? axisLabel(range, bucket.start, buckets[i - every]?.start ?? null) : "";
                return (
                  <span key={bucket.start} className={active === i ? "text-ink" : undefined}>
                    {label}
                  </span>
                );
              })}
            </div>
            {shown && (
              <div
                aria-hidden="true"
                className="pointer-events-none absolute -top-1 rounded-lg border border-rule bg-paper px-2.5 py-1.5 text-xs whitespace-nowrap tabular-nums shadow-lg shadow-black/40"
                style={{ left: `${at}%`, transform: `translateX(-${at}%)` }}
              >
                <span className="font-medium text-ink">{shown.head}</span>
                {shown.rest.length > 0 && <span className="text-pencil"> · {shown.rest.join(" · ")}</span>}
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
