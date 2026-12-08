import { useState } from "react";
import type { Range } from "../../api";
import { initial } from "../../lib/people";
import { Chip } from "../../ui/Chip";
import type { ActivityPerson } from "../../wire";
import type { Section } from "./ActivityPage";
import { duration, type Show } from "./duration";
import { Problem, useActivity, when } from "./last";

/** A person's recent change in watch time, as the Trend column shows it. */
export type Trend = {
  /** The percent more or less, `new` when the earlier period has no watch time, or null with none in either. */
  change: number | "new" | null;
  /** The hours of each of the last 7 days, today last. */
  bars: number[];
};

/** What the Trend column compares: today with yesterday so far for 7 days, otherwise the last 7 days with the 7 before. */
export function trendHead(range: Range): string {
  return range === "7d" ? "Today vs yesterday" : "This week vs last";
}

const sum = (hours: number[]) => hours.reduce((total, h) => total + h, 0);

export function trend(
  { days, yesterday_so_far }: Pick<ActivityPerson, "days" | "yesterday_so_far">,
  range: Range,
): Trend {
  const bars = days.slice(-7);
  const [now, before]: [number, number] =
    range === "7d" ? [days.at(-1) ?? 0, yesterday_so_far] : [sum(bars), sum(days.slice(-14, -7))];
  const change = before > 0 ? Math.round(((now - before) / before) * 100) : now > 0 ? "new" : null;
  return { change, bars };
}

/** `▲ 12%`, `▼ 40%`, `0%`, `new`, or `—`. */
export function trendText(change: Trend["change"]): string {
  if (change === null || change === "new") return change ?? "—";
  return `${change > 0 ? "▲ " : change < 0 ? "▼ " : ""}${Math.abs(change)}%`;
}

type Column = {
  name: string;
  /** What the column sorts by, largest first. */
  key: (person: ActivityPerson, range: Range) => number | string;
  /** Hidden while watch time is off. */
  watched?: boolean;
};

const COLUMNS: Column[] = [
  { name: "Person", key: (p) => p.name.toLowerCase() },
  { name: "Time watched", key: (p) => p.hours, watched: true },
  { name: "Share", key: (p) => p.hours, watched: true },
  { name: "Trend", key: (p, range) => trendChange(p, range), watched: true },
  { name: "Finished", key: (p) => p.finished },
  { name: "Screens", key: (p) => p.screens.length },
  { name: "IPs", key: (p) => p.ips },
  { name: "Last activity", key: (p) => (p.signed_in ? p.last : -1) },
];

/** The trend as one number to sort by: new above any rise, none at all below any fall. */
function trendChange(person: ActivityPerson, range: Range): number {
  const { change } = trend(person, range);
  return change === "new" ? Infinity : (change ?? -Infinity);
}

function TrendCell({ person, range }: { person: ActivityPerson; range: Range }) {
  const { change, bars } = trend(person, range);
  const tone = typeof change !== "number" || change === 0 ? "text-pencil" : change > 0 ? "text-action" : "text-error";
  const most = Math.max(...bars);
  return (
    <div className="flex items-center gap-2.5">
      <div aria-hidden="true" className="flex h-4.5 w-13.5 items-end gap-0.5">
        {bars.map((hours, day) => (
          <div
            key={day}
            className={`min-h-px flex-1 rounded-[1px] ${day === bars.length - 1 ? "bg-ink" : "bg-pencil/70"}`}
            style={{ height: `${most > 0 ? (hours / most) * 100 : 0}%` }}
          />
        ))}
      </div>
      <span className={`w-13 ${tone}`}>{trendText(change)}</span>
    </div>
  );
}

function Person({
  person,
  total,
  range,
  show,
  watching,
  picked,
  pick,
}: {
  person: ActivityPerson;
  total: number;
  range: Range;
  show: Show;
  watching: boolean;
  picked: boolean;
  pick: (person: string | null) => void;
}) {
  const cell = `border-t border-white/6 px-3 py-2.5 whitespace-nowrap ${picked ? "bg-action/10" : ""}`;
  const share = total > 0 ? Math.round((person.hours / total) * 100) : 0;
  return (
    <tr>
      <th scope="row" className={`${cell} text-left font-normal`}>
        <span className="flex items-center gap-2.5">
          <span
            aria-hidden="true"
            className="grid size-6.5 shrink-0 place-items-center rounded-full bg-white/10 text-xs font-semibold text-soft"
          >
            {initial(person.name)}
          </span>
          <button
            type="button"
            aria-pressed={picked}
            onClick={() => pick(picked ? null : person.name)}
            className="rounded font-medium text-ink hover:text-action pointer-coarse:py-2"
          >
            {person.name}
          </button>
          {person.role === "admin" && <Chip>Admin</Chip>}
        </span>
      </th>
      {watching && (
        <>
          <td className={`${cell} text-ink`}>{person.hours > 0 ? duration(person.hours, show) : "—"}</td>
          <td className={cell}>
            <div className="flex items-center gap-2">
              <div className="h-1.25 w-20 rounded-full bg-white/10">
                <div className="h-full rounded-full bg-action" style={{ width: `${share}%` }} />
              </div>
              <span className="w-8 text-soft">{share}%</span>
            </div>
          </td>
          <td className={cell}>
            <TrendCell person={person} range={range} />
          </td>
        </>
      )}
      <td className={`${cell} text-soft`}>{person.finished}</td>
      <td className={`${cell} text-soft`}>{person.screens.join(", ") || "—"}</td>
      <td className={`${cell} text-soft`}>{person.ips || "—"}</td>
      <td className={`${cell} text-soft`}>{person.signed_in ? when(person.last) : "Never"}</td>
    </tr>
  );
}

/** The People table, most watched first. The page wraps it in the `#people` anchor. */
export function PeopleTable({ person: picked, range, show, pick }: Section) {
  const { activity, problem } = useActivity(null, range);
  const [find, setFind] = useState("");
  const [sort, setSort] = useState({ column: 1, down: true });
  const watching = activity?.watch_time ?? true;
  const columns = COLUMNS.map((column, place) => ({ ...column, place })).filter((c) => watching || !c.watched);
  const everyone = activity?.people ?? [];
  const total = everyone.reduce((all, person) => all + person.hours, 0);
  const sortBy = COLUMNS[sort.column]!.key;
  const shown = everyone
    .filter((person) => person.name.toLowerCase().includes(find.trim().toLowerCase()))
    .sort((a, b) => {
      const [x, y] = [sortBy(a, range), sortBy(b, range)];
      const order = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
      return (sort.down ? -order : order) || a.name.localeCompare(b.name);
    });
  const toggle = (column: number) =>
    // A name sorts A to Z first, every figure largest first.
    setSort((now) => (now.column === column ? { column, down: !now.down } : { column, down: column !== 0 }));
  const head = "border-b border-rule px-3 py-2 text-left font-medium whitespace-nowrap";
  return (
    <section
      aria-labelledby="people-head"
      className="flex flex-col gap-2.5 rounded-xl border border-rule bg-raised px-2 pt-4 pb-1.5"
    >
      <div className="flex flex-wrap items-center justify-between gap-2.5 px-3">
        <h2 id="people-head" className="text-sm font-medium text-ink">
          People
          {watching && sort.column === 1 && sort.down && (
            <span className="font-normal text-pencil"> · most watched first</span>
          )}
        </h2>
        <input
          type="search"
          aria-label="Find a person"
          placeholder="Find a person"
          value={find}
          onChange={(event) => setFind(event.target.value)}
          className="min-h-9.5 rounded-lg bg-paper px-3 text-[0.8125rem] text-ink inset-ring inset-ring-white/10 placeholder:text-pencil focus:outline-2 focus:-outline-offset-1 focus:outline-action/70 max-sm:w-full pointer-coarse:min-h-11 tv:focus:outline-[0.1875rem] tv:focus:outline-ink"
        />
      </div>
      {problem && <Problem problem={problem} />}
      {!watching && <p className="px-3 text-sm text-pencil">Watch time is off in config.yaml.</p>}
      {activity && shown.length === 0 && (
        <p className="px-3 pb-3 text-sm text-pencil">No one’s name has “{find.trim()}” in it.</p>
      )}
      {shown.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-200 border-collapse text-[0.8125rem] tabular-nums">
            <thead className="text-xs text-pencil">
              <tr>
                {columns.map(({ name, place }) => (
                  <th
                    key={name}
                    scope="col"
                    aria-sort={sort.column === place ? (sort.down ? "descending" : "ascending") : undefined}
                    className={head}
                  >
                    <button
                      type="button"
                      onClick={() => toggle(place)}
                      className="inline-flex items-center gap-1 rounded hover:text-ink pointer-coarse:py-2"
                    >
                      {name === "Trend" ? trendHead(range) : name}
                      <span aria-hidden="true" className={sort.column === place ? "text-soft" : "invisible"}>
                        {sort.down ? "↓" : "↑"}
                      </span>
                    </button>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {shown.map((person) => (
                <Person
                  key={person.name}
                  person={person}
                  total={total}
                  range={range}
                  show={show}
                  watching={watching}
                  picked={person.name === picked}
                  pick={pick}
                />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
