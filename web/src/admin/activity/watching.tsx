import { useEffect, useState, useSyncExternalStore } from "react";
import { type ApiError, asApiError, type Range, type WatchTime, watchTime } from "../../api";
import { ago, sentence } from "../../lib/format";
import type { Bucket, Kinds } from "../../wire";
import { axisLabel, bucketName, gridStep } from "../chart";
import type { Section } from "./ActivityPage";
import { duration } from "./duration";
import { BEFORE, busiestText, clockHour, EACH, hours, kindShares, nothingWatched, titleMeta } from "./watching.parts";

type Tracked = Extract<WatchTime, { tracking: "on" }>;
/** A report or a problem, with the person and range it is for, which the page shows until the next one comes. */
type Loaded = { person: string | null; range: Range } & ({ report: WatchTime } | { problem: ApiError });

/** Each kind, bottom of a bar first, with its colour. */
const KINDS: { kind: keyof Kinds; name: string; color: string }[] = [
  { kind: "title", name: "Library", color: "var(--color-action)" },
  { kind: "link", name: "Magnet links", color: "var(--color-person-2)" },
  { kind: "incognito", name: "Incognito", color: "var(--color-person-3)" },
];
const OTHERS = "color-mix(in oklab, var(--color-pencil) 60%, transparent)";
const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/** The plot's height and baseline in its view box, which leave room for the top gridline's label. */
const [HEIGHT, BASE, ROOM] = [240, 220, 210];
/** Tailwind's `max-sm`, where a label under every bar would overlap the next. */
const NARROW = "(width < 40rem)";
const CARD = "rounded-xl border border-rule bg-raised";

function subscribeNarrow(changed: () => void): () => void {
  const query = matchMedia(NARROW);
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
}

/** Watching: the summary cards, the chart, when people watch, and what was watched. */
export function Watching(section: Section) {
  const { person, range, everyone } = section;
  // The person card says when no one has the name asked for.
  const known = person === null || everyone.users.some((user) => user.name === person);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  useEffect(() => {
    if (!known) return;
    const stop = new AbortController();
    watchTime(range, person, stop.signal).then(
      (report) => setLoaded({ person, range, report }),
      (thrown) => {
        if (!stop.signal.aborted) setLoaded({ person, range, problem: asApiError(thrown) });
      },
    );
    return () => stop.abort();
  }, [known, person, range]);
  if (!known || loaded === null) return null;
  if ("problem" in loaded) {
    return (
      <p role="alert" className="text-sm text-pretty text-error">
        {sentence(loaded.problem.message)}
        {loaded.problem.hint && <span className="text-pencil"> {sentence(loaded.problem.hint)}</span>}
      </p>
    );
  }
  const { report } = loaded;
  const shown = { ...section, person: loaded.person, range: loaded.range };
  return (
    <section aria-labelledby="watching-head" className="flex flex-col gap-2.5">
      <h2 id="watching-head" className="sr-only">
        Watching
      </h2>
      {report.tracking === "off" ? (
        <p className={`${CARD} px-4 py-3.5 text-sm text-pencil`}>Watch time is off in config.yaml</p>
      ) : hours(report.kinds) === 0 ? (
        <p className={`${CARD} px-4 py-3.5 text-sm text-pencil`}>{nothingWatched(shown.person, shown.range)}</p>
      ) : (
        <>
          <Cards {...shown} report={report} />
          <Chart {...shown} report={report} />
          <div className="flex flex-wrap gap-2.5">
            <When {...shown} report={report} />
            <What {...shown} report={report} />
          </div>
        </>
      )}
    </section>
  );
}

type Panel = Section & { report: Tracked };

function Card({ label, value, note, tone }: { label: string; value: string; note?: string; tone?: "up" | "down" }) {
  const color = tone === "up" ? "text-action" : tone === "down" ? "text-error" : "text-pencil";
  return (
    <div className={`${CARD} flex flex-col gap-0.5 px-4.5 py-3.5`}>
      <p className="text-[0.8125rem] text-pencil">{label}</p>
      <p className="text-[1.75rem] font-medium tracking-tight text-ink tabular-nums">{value}</p>
      {note && <p className={`text-[0.8125rem] ${color}`}>{note}</p>}
    </div>
  );
}

function Cards({ person, range, show, everyone, report }: Panel) {
  const { change, busiest, share } = report;
  const seenAt = everyone.users.find((user) => user.name === person)?.seen_at ?? null;
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(13rem,1fr))] gap-2.5">
      <Card
        label="Time watched"
        value={duration(hours(report.kinds), show)}
        note={
          change === undefined
            ? undefined
            : `${change < 0 ? "−" : "+"}${Math.round(Math.abs(change))}% on ${BEFORE[range]}`
        }
        tone={change === undefined ? undefined : change < 0 ? "down" : "up"}
      />
      <Card
        label="Daily average"
        value={duration(report.per_day, show)}
        note={
          person !== null
            ? share === undefined
              ? undefined
              : `${Math.round(share)}% of everyone’s time`
            : busiest && `Busiest: ${busiestText(busiest)}`
        }
      />
      <Card label="Titles finished" value={report.finished.toLocaleString("en")} note={`${report.started} started`} />
      {person === null ? (
        <Card label="People watching" value={`${report.watching} of ${everyone.users.length}`} />
      ) : (
        <Card
          label="Last seen"
          value={seenAt === null ? "Never" : ago(seenAt)}
          note={report.ips === undefined ? undefined : signedIn(report.ips)}
        />
      )}
    </div>
  );
}

function signedIn(ips: number): string {
  if (ips === 0) return "Not signed in now";
  return `Signed in from ${ips} ${ips === 1 ? "IP" : "IPs"}`;
}

/** A bar's parts, bottom first: the kinds for everyone, or the person's time under everyone else's. */
function stack(bucket: Bucket, person: string | null): { name: string; hours: number; color: string }[] {
  if (person === null) return KINDS.map(({ kind, name, color }) => ({ name, hours: bucket.hours[kind], color }));
  const mine = hours(bucket.hours);
  return [
    { name: person, hours: mine, color: "var(--color-action)" },
    { name: "Everyone else", hours: Math.max(0, (bucket.everyone ?? mine) - mine), color: OTHERS },
  ];
}

/** Watch time in each day, week or month: by kind for everyone, or one person against everyone else. */
function Chart({ person, range, show, report }: Panel) {
  const [active, setActive] = useState<number | null>(null);
  const narrow = useSyncExternalStore(subscribeNarrow, () => matchMedia(NARROW).matches);
  const every = range === "30d" ? 7 : range === "7d" ? 1 : narrow ? 2 : 1;
  const { buckets } = report;
  const stacks = buckets.map((bucket) => stack(bucket, person));
  const totals = stacks.map((parts) => parts.reduce((sum, part) => sum + part.hours, 0));
  const tallest = Math.max(0, ...totals);
  const step = gridStep(tallest);
  const top = step * Math.max(1, Math.ceil(tallest / step));
  const lines = Array.from({ length: Math.round(top / step) + 1 }, (_, i) => i * step);
  const label = (line: number) => (line === 0 ? "0" : duration(line, show));
  const y = (value: number) => BASE - (value / top) * ROOM;
  const width = 1000 / buckets.length;
  const title = `Time watched each ${EACH[range]}${person === null ? "" : `, ${person} against everyone`}`;
  const told = (i: number) => {
    const parts = stacks[i]!.filter((part) => part.hours > 0);
    const head = `${bucketName(range, buckets[i]!.start)} · ${duration(totals[i]!, show)}`;
    return { head, rest: parts.map((part) => `${part.name} ${duration(part.hours, show)}`) };
  };
  const shown = active === null ? null : told(active);
  const at = active === null ? 0 : ((active + 0.5) / buckets.length) * 100;
  const legend: { name: string; color: string }[] = person === null ? KINDS : stacks[0]!;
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
            aria-label={title}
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
              className="pointer-events-none absolute -top-1 rounded-lg border border-rule bg-paper px-2.5 py-1.5 text-xs whitespace-nowrap tabular-nums shadow-lg shadow-black/40"
              style={{ left: `${at}%`, transform: `translateX(-${at}%)` }}
            >
              <span className="font-medium text-ink">{shown.head}</span>
              {shown.rest.length > 0 && <span className="text-pencil"> · {shown.rest.join(" · ")}</span>}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}

/** Watch time by weekday and hour, in this browser's time zone, with the busiest two hours named. */
function When({ person, show, report }: Panel) {
  const { heat, busiest } = report;
  const most = Math.max(0, ...heat.flat());
  const busy = busiest ? `Busiest: ${busiestText(busiest)}` : "";
  return (
    <section
      aria-labelledby="when-watched"
      className={`${CARD} flex min-w-0 flex-[999_1_37.5rem] flex-col gap-3 px-4.5 py-4.5`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2.5">
        <h3 id="when-watched" className="text-sm font-medium text-ink">
          When {person ?? "everyone"} watches
        </h3>
        {busy && <p className="text-[0.8125rem] text-soft">{busy}</p>}
      </div>
      <div
        role="img"
        aria-label={`Watch time by weekday and hour${busy && `. ${busy}`}`}
        className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-2 gap-y-0.75"
      >
        {heat.map((day, d) => (
          <div key={DAYS[d]} className="contents">
            <span className="text-xs text-pencil">{DAYS[d]}</span>
            <div className="grid grid-cols-[repeat(24,minmax(0,1fr))] gap-0.5 sm:gap-0.75">
              {day.map((value, h) => (
                <div
                  key={h}
                  title={`${DAYS[d]} ${clockHour(h)}: ${duration(value, show)}`}
                  className="h-4.5 rounded-[0.1875rem]"
                  style={{
                    background:
                      value === 0
                        ? "rgb(255 255 255 / 0.04)"
                        : `color-mix(in oklab, var(--color-action) ${Math.round(12 + (value / most) * 88)}%, transparent)`,
                  }}
                />
              ))}
            </div>
          </div>
        ))}
        <span />
        <div aria-hidden="true" className="flex justify-between text-xs text-pencil">
          <span>12 am</span>
          <span>6 am</span>
          <span>12 pm</span>
          <span>6 pm</span>
          <span>11 pm</span>
        </div>
      </div>
    </section>
  );
}

/** The split between library, magnet links and incognito, and the titles watched most. */
function What({ person, show, report }: Panel) {
  const shares = kindShares(report.kinds);
  const kinds = KINDS.map((kind) => ({ ...kind, share: shares[kind.kind] }));
  return (
    <section aria-labelledby="what-watched" className={`${CARD} flex flex-[1_1_22.5rem] flex-col gap-3 px-4.5 py-4.5`}>
      <h3 id="what-watched" className="text-sm font-medium text-ink">
        What was watched
      </h3>
      <div aria-hidden="true" className="flex h-2.5 gap-0.5 overflow-hidden rounded-full">
        {kinds.map(
          ({ kind, share, color }) => share > 0 && <div key={kind} style={{ width: `${share}%`, background: color }} />,
        )}
      </div>
      <p className="flex flex-wrap gap-x-3.5 gap-y-1 text-[0.8125rem] text-soft">
        {kinds.map(({ kind, name, share }) => (
          <span key={kind}>
            <b className="font-medium text-ink tabular-nums">{share}%</b> {name.toLowerCase()}
          </span>
        ))}
      </p>
      {report.titles.length === 0 ? (
        <p className="text-sm text-pencil">Only incognito plays, which keep no titles.</p>
      ) : (
        <ol className="flex flex-col gap-2 pt-1">
          {report.titles.map((title, i) => (
            <li
              key={`${title.kind}${title.name}`}
              className="grid grid-cols-[1rem_minmax(0,1fr)_auto] items-center gap-2.5"
            >
              <span className="text-xs text-pencil tabular-nums">{i + 1}</span>
              <div className="min-w-0">
                <p className="truncate font-medium text-ink">{title.name}</p>
                <p className="text-xs text-pencil">{titleMeta(title, person !== null)}</p>
              </div>
              <span className="text-[0.8125rem] text-ink tabular-nums">{duration(title.hours, show)}</span>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
