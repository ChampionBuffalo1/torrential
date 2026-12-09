import { useState } from "react";
import type { Person, Range } from "../../api";
import { when } from "../../lib/format";
import { ROLES } from "../../lib/people";
import { Chip } from "../../ui/Chip";
import { Problem } from "../../ui/Problem";
import { Select } from "../../ui/Select";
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

/**
 * A column the table sorts by: `rank` orders it, and `ways` words its largest and smallest first for a
 * phone's Sort by. Hidden while watch time is off if `watched`.
 */
type Sorted = Column<Row> & { rank: (row: Row) => number | string; ways?: [string, string]; watched?: boolean };

/** The column sorted by, by its heading, and whether largest first. */
type Sort = { by: string; down: boolean };

const PERSON = "Person";
const TIME = "Time watched";

/** A name sorts A to Z first, every figure largest first. */
const downFirst = (by: string) => by !== PERSON;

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

export function PeopleTable({ person, range, show, pick, everyone }: Section) {
  const { value, problem } = useActivity(person, range);
  const [find, setFind] = useState("");
  const [chosen, setChosen] = useState<Sort | null>(null);
  const watching = value?.watch_time ?? true;
  const sort = chosen ?? (watching ? { by: TIME, down: true } : { by: PERSON, down: false });
  const figures = new Map(value?.people.map((them) => [them.name, them] as const));
  const total = value?.people.reduce((all, them) => all + them.hours, 0) ?? 0;
  const share = ({ figures }: Row) => (figures && total > 0 ? Math.round((figures.hours / total) * 100) : 0);
  const columns: Sorted[] = [
    {
      head: PERSON,
      rank: ({ user }) => user.name.toLowerCase(),
      ways: ["Z to A", "A to Z"],
      cell: ({ user }) => (
        <span className="flex items-center gap-2.5">
          <Avatar name={user.name} />
          <PersonButton name={user.name} person={person} pick={pick} />
          {user.role === "admin" && <Chip>{ROLES.admin}</Chip>}
        </span>
      ),
    },
    {
      head: TIME,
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
      wrap: true,
      rank: ({ figures }) => figures?.screens.length ?? 0,
      cell: ({ figures }) =>
        figures ? <span title={figures.screens.join(", ") || undefined}>{screensText(figures.screens)}</span> : "—",
    },
    { head: "IPs", numeric: true, rank: ({ user }) => user.ips, cell: ({ user }) => user.ips || "—" },
    {
      head: "Last activity",
      rank: ({ user, figures }) => (user.seen_at === null ? -1 : (figures?.last ?? 0)),
      ways: ["newest first", "oldest first"],
      cell: ({ user, figures }) => (user.seen_at === null ? "Never" : figures ? when(figures.last) : "—"),
    },
  ];
  const rank = columns.find((column) => column.head === sort.by)!.rank;
  const rows: Row[] = everyone.users
    .filter((user) => user.name.toLowerCase().includes(find.trim().toLowerCase()))
    .map((user) => ({ user, figures: figures.get(user.name) }))
    .sort((a, b) => {
      const [x, y] = [rank(a), rank(b)];
      const order = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
      return (sort.down ? -order : order) || a.user.name.localeCompare(b.user.name);
    });
  const press = (by: string) => setChosen(sort.by === by ? { by, down: !sort.down } : { by, down: downFirst(by) });
  const shown = columns.filter((column) => watching || !column.watched);
  const orders = shown.flatMap(({ head, ways = ["most first", "least first"] }) =>
    [downFirst(head), !downFirst(head)].map(
      (down) => [JSON.stringify({ by: head, down }), `${head}, ${ways[down ? 0 : 1]}`] as const,
    ),
  );
  return (
    <section aria-labelledby="people-head" className={`flex flex-col gap-2.5 px-2 pt-4 pb-1.5 ${CARD}`}>
      <div className="flex flex-wrap items-center justify-between gap-2.5 px-3">
        <h2 id="people-head" className="text-sm font-medium text-ink">
          People
          {watching && sort.by === TIME && sort.down && (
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
            className="min-h-9.5 rounded-lg bg-paper px-3 text-[0.8125rem] text-ink inset-ring inset-ring-white/10 placeholder:text-pencil focus:outline-2 focus:-outline-offset-1 focus:outline-action/70 pointer-coarse:min-h-11 max-sm:flex-1 tv:focus:outline-[0.1875rem] tv:focus:outline-ink"
          />
          <div className="sm:hidden">
            <Select
              label="Sort by"
              hideLabel
              value={JSON.stringify(sort)}
              options={orders}
              onChange={(order) => setChosen(JSON.parse(order) as Sort)}
            />
          </div>
        </div>
      </div>
      <div className="px-3 empty:hidden">
        <Problem problem={problem} />
      </div>
      {rows.length === 0 ? (
        <p className="px-3 pb-3 text-sm text-pencil">No one’s name has “{find.trim()}” in it.</p>
      ) : (
        <Table label="People" columns={shown} rows={rows} keyOf={({ user }) => user.id} sort={{ ...sort, press }} />
      )}
    </section>
  );
}
