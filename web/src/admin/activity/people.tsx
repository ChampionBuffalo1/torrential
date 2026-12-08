import { useState } from "react";
import type { Person, Range } from "../../api";
import { when } from "../../lib/format";
import { ROLES } from "../../lib/people";
import { Chip } from "../../ui/Chip";
import { Problem } from "../../ui/Problem";
import type { ActivityPerson } from "../../wire";
import type { Section } from "./ActivityPage";
import { duration } from "./duration";
import { Avatar, CARD, type Column, PersonButton, Table } from "./parts";
import { useActivity } from "./useActivity";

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

/** Screens as a cell has room for: `Safari, iPhone +2`. */
export function screensText(screens: string[]): string {
  if (screens.length === 0) return "—";
  const first = screens[0]!.replace(" on ", ", ");
  return screens.length > 1 ? `${first} +${screens.length - 1}` : first;
}

/** A person as the table lists them: who they are, and their figures once they come. */
type Row = { user: Person; figures: ActivityPerson | undefined };

/** A column the table sorts by: `rank` orders it, largest first. Hidden while watch time is off if `watched`. */
type Sorted = Column<Row> & { rank: (row: Row) => number | string; watched?: boolean };

const PERSON = 0;
const TIME = 1;

/** The trend as one number to sort by: new above any rise, none at all below any fall. */
function trendChange(figures: ActivityPerson | undefined, range: Range): number {
  if (!figures) return -Infinity;
  const { change } = trend(figures, range);
  return change === "new" ? Infinity : (change ?? -Infinity);
}

function TrendCell({ figures, range }: { figures: ActivityPerson; range: Range }) {
  const { change, bars } = trend(figures, range);
  const tone = typeof change !== "number" || change === 0 ? "text-pencil" : change > 0 ? "text-action" : "text-error";
  const most = Math.max(...bars);
  return (
    <span className="inline-flex items-center gap-2.5">
      <span aria-hidden="true" className="flex h-4.5 w-13.5 items-end gap-0.5">
        {bars.map((hours, day) => (
          <span
            key={day}
            className={`min-h-px flex-1 rounded-[1px] ${day === bars.length - 1 ? "bg-ink" : "bg-pencil/70"}`}
            style={{ height: `${most > 0 ? (hours / most) * 100 : 0}%` }}
          />
        ))}
      </span>
      <span className={tone}>{trendText(change)}</span>
    </span>
  );
}

function ShareBar({ share }: { share: number }) {
  return (
    <span className="inline-flex items-center gap-2">
      <span aria-hidden="true" className="h-1.25 w-16 rounded-full bg-white/10">
        <span className="block h-full rounded-full bg-action" style={{ width: `${share}%` }} />
      </span>
      <span className="text-soft">{share}%</span>
    </span>
  );
}

/** The People table, most watched first. The page wraps it in the `#people` anchor. */
export function PeopleTable({ person, range, show, pick, everyone }: Section) {
  const { value, problem } = useActivity(null, range);
  const [find, setFind] = useState("");
  const [chosen, setChosen] = useState<{ column: number; down: boolean } | null>(null);
  const watching = value?.watch_time ?? true;
  const sort = chosen ?? (watching ? { column: TIME, down: true } : { column: PERSON, down: false });
  const figures = new Map(value?.people.map((them) => [them.name, them] as const));
  const total = value?.people.reduce((all, them) => all + them.hours, 0) ?? 0;
  const share = ({ figures }: Row) => (figures && total > 0 ? Math.round((figures.hours / total) * 100) : 0);
  const columns: Sorted[] = [
    {
      head: "Person",
      rank: ({ user }) => user.name.toLowerCase(),
      cell: ({ user }) => (
        <span className="flex items-center gap-2.5">
          <Avatar name={user.name} />
          <PersonButton name={user.name} person={person} pick={pick} />
          {user.role === "admin" && <Chip>{ROLES.admin}</Chip>}
        </span>
      ),
    },
    {
      head: "Time watched",
      watched: true,
      numeric: true,
      rank: ({ figures }) => figures?.hours ?? 0,
      cell: ({ figures }) => (figures && figures.hours > 0 ? duration(figures.hours, show) : "—"),
    },
    { head: "Share", watched: true, rank: share, cell: (row) => <ShareBar share={share(row)} /> },
    {
      head: trendHead(range),
      watched: true,
      rank: ({ figures }) => trendChange(figures, range),
      cell: ({ figures }) => (figures ? <TrendCell figures={figures} range={range} /> : "—"),
    },
    {
      head: "Finished",
      numeric: true,
      rank: ({ figures }) => figures?.finished ?? 0,
      cell: ({ figures }) => figures?.finished ?? "—",
    },
    {
      head: "Screens",
      rank: ({ figures }) => figures?.screens.length ?? 0,
      cell: ({ figures }) =>
        figures ? <span title={figures.screens.join(", ") || undefined}>{screensText(figures.screens)}</span> : "—",
    },
    { head: "IPs", numeric: true, rank: ({ user }) => user.ips, cell: ({ user }) => user.ips || "—" },
    {
      head: "Last activity",
      rank: ({ user, figures }) => (user.seen_at === null ? -1 : (figures?.last ?? 0)),
      cell: ({ user, figures }) => (user.seen_at === null ? "Never" : figures ? when(figures.last) : "—"),
    },
  ];
  const rank = columns[sort.column]!.rank;
  const rows: Row[] = everyone.users
    .filter((user) => user.name.toLowerCase().includes(find.trim().toLowerCase()))
    .map((user) => ({ user, figures: figures.get(user.name) }))
    .sort((a, b) => {
      const [x, y] = [rank(a), rank(b)];
      const order = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
      return (sort.down ? -order : order) || a.user.name.localeCompare(b.user.name);
    });
  // A name sorts A to Z first, every figure largest first.
  const press = (column: number) =>
    setChosen(sort.column === column ? { column, down: !sort.down } : { column, down: column !== PERSON });
  const shown = columns.filter((column) => watching || !column.watched);
  const field =
    "min-h-9.5 rounded-lg bg-paper px-3 text-[0.8125rem] text-ink inset-ring inset-ring-white/10 focus:outline-2 focus:-outline-offset-1 focus:outline-action/70 pointer-coarse:min-h-11 tv:focus:outline-[0.1875rem] tv:focus:outline-ink";
  return (
    <section aria-labelledby="people-head" className={`flex flex-col gap-2.5 px-2 pt-4 pb-1.5 ${CARD}`}>
      <div className="flex flex-wrap items-center justify-between gap-2.5 px-3">
        <h2 id="people-head" className="text-sm font-medium text-ink">
          People
          {watching && sort.column === TIME && sort.down && (
            <span className="font-normal text-pencil"> · most watched first</span>
          )}
        </h2>
        <div className="flex flex-wrap gap-2 max-sm:w-full">
          <input
            type="search"
            aria-label="Find a person"
            placeholder="Find a person"
            value={find}
            onChange={(event) => setFind(event.target.value)}
            className={`${field} placeholder:text-pencil max-sm:flex-1`}
          />
          <select
            aria-label="Sort by"
            value={sort.column}
            onChange={(event) => press(Number(event.target.value))}
            className={`${field} [color-scheme:dark] sm:hidden`}
          >
            {shown.map((column) => (
              <option key={column.head} value={columns.indexOf(column)}>
                {column.head}
              </option>
            ))}
          </select>
        </div>
      </div>
      <div className="px-3 empty:hidden">
        <Problem problem={problem} />
      </div>
      {rows.length === 0 ? (
        <p className="px-3 pb-3 text-sm text-pencil">No one’s name has “{find.trim()}” in it.</p>
      ) : (
        <Table
          label="People"
          columns={shown}
          rows={rows}
          keyOf={({ user }) => user.id}
          sort={{
            by: columns[sort.column]!.head,
            down: sort.down,
            press: (head) => press(columns.findIndex((column) => column.head === head)),
          }}
        />
      )}
    </section>
  );
}
