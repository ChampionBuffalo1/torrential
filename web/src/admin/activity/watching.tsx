import { useState } from "react";
import { type ApiError, type Range, type WatchTime, watchTime } from "../../api";
import { ago, count, twelveHour } from "../../lib/format";
import { useLatest } from "../../lib/useLatest";
import { Problem } from "../../ui/Problem";
import type { Section } from "./ActivityPage";
import { duration } from "./duration";
import { CARD } from "./parts";
import { RANGES } from "./ranges";
import { Chart } from "./watching.chart";
import { busiestText, hours, KINDS, kindShares, nothingWatched, titleMeta } from "./watching.parts";

type Tracked = Extract<WatchTime, { tracking: "on" }>;
/** A report or a problem, with the person and range it is for, which the page shows until the next one comes. */
type Loaded = { person: string | null; range: Range } & ({ report: WatchTime } | { problem: ApiError });

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** Watching: the summary cards, the chart, when people watch, and what was watched. */
export function Watching(section: Section) {
  const { person, range } = section;
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  useLatest(
    (signal) => watchTime(range, person, signal),
    (report) => setLoaded({ person, range, report }),
    (problem) => setLoaded({ person, range, problem }),
    [person, range],
  );
  if (loaded === null) return null;
  if ("problem" in loaded) return <Problem problem={loaded.problem} />;
  const { report } = loaded;
  // Until the next report comes, the one shown keeps the person and range it is for.
  const picked = section.everyone.users.find((user) => user.name === loaded.person) ?? null;
  const shown = { ...section, person: loaded.person, picked, range: loaded.range };
  return (
    <section aria-labelledby="watching-head" className="flex flex-col gap-2.5">
      <h2 id="watching-head" className="sr-only">
        Watching
      </h2>
      {report.tracking === "off" ? (
        <p className={`${CARD} px-4 py-3.5 text-sm text-pencil`}>Watch time is off in config.yaml.</p>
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
    <div className={`${CARD} flex min-w-0 flex-col gap-0.5 px-3.5 py-3 sm:px-4.5 sm:py-3.5`}>
      <p className="text-[0.8125rem] text-pencil">{label}</p>
      <p className="text-[1.375rem] font-medium tracking-tight text-ink tabular-nums sm:text-[1.75rem]">{value}</p>
      {note && <p className={`text-[0.8125rem] ${color}`}>{note}</p>}
    </div>
  );
}

function Cards({ person, picked, range, show, everyone, report }: Panel) {
  const { change, busiest, share } = report;
  return (
    <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-[repeat(auto-fit,minmax(13rem,1fr))]">
      <Card
        label="Time watched"
        value={duration(hours(report.kinds), show)}
        note={
          change === undefined
            ? undefined
            : `${change < 0 ? "−" : "+"}${Math.round(Math.abs(change))}% on ${RANGES[range].before}`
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
      {picked === null ? (
        <Card label="People watching" value={`${report.watching} of ${everyone.users.length}`} />
      ) : (
        <Card
          label="Last seen"
          value={picked.seen_at === null ? "Never" : ago(picked.seen_at)}
          note={picked.ips === 0 ? "Not signed in now" : `Signed in from ${count(picked.ips, "IP")}`}
        />
      )}
    </div>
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
        className="my-auto grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-2 gap-y-0.75"
      >
        {heat.map((day, d) => (
          <div key={DAYS[d]} className="contents">
            <span className="text-xs text-pencil">{DAYS[d]}</span>
            <div className="grid grid-cols-[repeat(24,minmax(0,1fr))] gap-0.5 sm:gap-0.75">
              {day.map((value, h) => (
                <div
                  key={h}
                  title={`${DAYS[d]} ${twelveHour(h)}: ${duration(value, show)}`}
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
  const kinds = KINDS.map((kind) => ({ ...kind, share: shares[kind.kind] })).filter(({ share }) => share > 0);
  return (
    <section
      aria-labelledby="what-watched"
      className={`${CARD} flex min-w-0 flex-[1_1_22.5rem] flex-col gap-3 px-4.5 py-4.5`}
    >
      <h3 id="what-watched" className="text-sm font-medium text-ink">
        What was watched
      </h3>
      <div aria-hidden="true" className="flex h-2.5 gap-0.5 overflow-hidden rounded-full">
        {kinds.map(({ kind, share, color }) => (
          <div key={kind} style={{ width: `${share}%`, background: color }} />
        ))}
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
