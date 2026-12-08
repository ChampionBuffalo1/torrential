import { type ComponentProps, useState } from "react";
import { activity, type ApiError, type Range } from "../../api";
import { when } from "../../lib/format";
import { useLatest } from "../../lib/useLatest";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { Problem } from "../../ui/Problem";
import type { Activity, ActivityKind, ActivityRow } from "../../wire";
import type { Section } from "./ActivityPage";
import { CARD, type Column, PersonButton, Table } from "./parts";
import { RANGES } from "./ranges";
import { useActivity } from "./useActivity";

const KINDS: Record<ActivityKind, { name: string; tone: ComponentProps<typeof Chip>["tone"] }> = {
  play: { name: "Play", tone: "good" },
  download: { name: "Download", tone: "accent" },
  library: { name: "Library", tone: "plain" },
  sign_in: { name: "Sign-in", tone: "info" },
  account: { name: "Account", tone: "warn" },
};

/** The rows "Show older" added for one person and range, or why the last of them failed. */
type Older = { person: string | null; range: Range; rows: ActivityRow[]; more: boolean; problem: ApiError | null };
/** A row and its place in the list, which keys it: two rows can say the same in the same second. */
type Placed = ActivityRow & { place: number };
/** The page "Show older" is asking for: the rows before `before`. */
type Asking = { person: string | null; range: Range; before: number };

/** Last activity: each person's latest, or everything one person did. The page wraps it in the `#last-activity` anchor. */
export function LastActivity({ person, picked, range, pick }: Section) {
  const { value, problem } = useActivity(person, range);
  const [older, setOlder] = useState<Older | null>(null);
  const [asking, setAsking] = useState<Asking | null>(null);
  const ours = <T extends { person: string | null; range: Range }>(kept: T | null) =>
    kept?.person === person && kept.range === range ? kept : null;
  // A newer person or range stops the ask, so an answer always belongs to the person and range it was asked for.
  useLatest<Activity | null>(
    (signal) => {
      const asked = ours(asking);
      return asked ? activity({ person, range, before: asked.before }, signal) : Promise.resolve(null);
    },
    (page) => {
      if (!page) return;
      setOlder((kept) => ({
        person,
        range,
        rows: [...(ours(kept)?.rows ?? []), ...page.rows],
        more: page.more,
        problem: null,
      }));
      setAsking(null);
    },
    (failed) => {
      setOlder((kept) => ({ person, range, rows: ours(kept)?.rows ?? [], more: true, problem: failed }));
      setAsking(null);
    },
    [asking, person, range],
  );
  const added = ours(older);
  const rows = value ? [...value.rows, ...(added?.rows ?? [])] : [];
  const more = added ? added.more : (value?.more ?? false);
  const everyone = person === null;
  const columns: Column<Placed>[] = [
    { head: "When", cell: ({ at }) => <span className="text-soft">{when(at)}</span> },
    {
      head: "Person",
      person: true,
      label: "bare",
      cell: ({ name }) => <PersonButton name={name} person={person} pick={pick} />,
    },
    {
      head: "Type",
      label: "bare",
      cell: ({ kind }) => <Chip tone={KINDS[kind].tone}>{KINDS[kind].name}</Chip>,
    },
    { head: "What", label: "bare", cell: ({ what }) => <span className="text-ink">{what}</span> },
    { head: "Where", cell: (row) => row.where ?? "—" },
    { head: "IP", cell: (row) => <span className="font-mono text-xs">{row.ip ?? "—"}</span> },
  ];
  return (
    <section aria-labelledby="last-activity-head" className={`flex flex-col gap-2 px-2 pt-4 pb-1.5 ${CARD}`}>
      <div className="flex flex-wrap items-baseline justify-between gap-2.5 px-3">
        <h2 id="last-activity-head" className="text-sm font-medium text-ink">
          Last activity
        </h2>
        <span className="text-[0.8125rem] text-pencil">
          {everyone
            ? "Each person’s latest, newest first"
            : `Everything ${person} did in ${RANGES[range].last}, newest first`}
        </span>
      </div>
      <div className="px-3 empty:hidden">
        <Problem problem={problem ?? added?.problem ?? null} />
      </div>
      {value && rows.length === 0 && (
        <p className="px-3 pb-3 text-sm text-pencil">
          {everyone ? "No one has done anything yet." : `${person} did nothing in ${RANGES[range].last}.`}
        </p>
      )}
      {rows.length > 0 && (
        <Table
          label="Last activity"
          columns={columns}
          rows={rows.map((row, place) => ({ ...row, place }))}
          keyOf={({ place }) => place}
          picked={picked}
        />
      )}
      {more && (
        <div className="px-3 pb-2">
          <Button
            variant="quiet"
            onClick={() => setAsking({ person, range, before: rows.at(-1)!.at })}
            disabled={ours(asking) !== null}
          >
            {ours(asking) ? "Loading…" : "Show older"}
          </Button>
        </div>
      )}
    </section>
  );
}

/** The picked person's last activity in their card's `<dl>`: `<div>`s, each a `<dt>` and its `<dd>`. */
export function LastFacts({ person, picked, range }: Section) {
  const { value } = useActivity(person, range);
  const them = value?.people.find((someone) => someone.name === picked?.name);
  if (!picked || !them) return null;
  return (
    <div>
      <dt>Last activity</dt>
      <dd>{picked.seen_at === null ? "Never signed in" : when(them.last)}</dd>
    </div>
  );
}
