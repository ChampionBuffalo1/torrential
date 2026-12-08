import { useEffect, useState } from "react";
import { type ApiError, asApiError, type Range, request } from "../../api";
import { sentence } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import type { Activity, ActivityKind, ActivityRow } from "../../wire";
import type { Section } from "./ActivityPage";

const KINDS: Record<ActivityKind, string> = {
  play: "Play",
  download: "Download",
  library: "Library",
  sign_in: "Sign-in",
  account: "Account",
};
const SPANS: Record<Range, string> = { "7d": "7 days", "30d": "30 days", "90d": "90 days", year: "year" };

/** `GET /api/admin/activity`: everyone's figures, and each person's latest or `person`'s rows from `before`. */
export function fetchActivity(
  { person, range, before }: { person: string | null; range: Range; before?: number },
  signal?: AbortSignal,
): Promise<Activity> {
  const params = new URLSearchParams({ range, offset: String(-new Date().getTimezoneOffset()) });
  if (person !== null) params.set("person", person);
  if (before !== undefined) params.set("before", String(before));
  return request<Activity>(`/api/admin/activity?${params}`, { signal });
}

/** The activity for `person` over `range`, fetched again when either changes. */
export function useActivity(person: string | null, range: Range) {
  const [activity, setActivity] = useState<Activity | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  useEffect(() => {
    const stop = new AbortController();
    setActivity(null);
    setProblem(null);
    fetchActivity({ person, range }, stop.signal).then(setActivity, (thrown) => {
      if (!stop.signal.aborted) setProblem(asApiError(thrown));
    });
    return () => stop.abort();
  }, [person, range]);
  return { activity, setActivity, problem, setProblem };
}

const TIME = new Intl.DateTimeFormat("en", { hour: "numeric", minute: "2-digit" });
const DATE = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const DATED = new Intl.DateTimeFormat("en", { month: "short", day: "numeric", year: "numeric" });

/** When something happened, in this browser's time: `Today, 8:14 PM`, `Yesterday, 10:31 PM`, `Dec 5`, `Dec 5, 2024`. */
export function when(unixSeconds: number, now = new Date()): string {
  const at = new Date(unixSeconds * 1000);
  const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (at >= midnight) return `Today, ${TIME.format(at)}`;
  if (at >= yesterday) return `Yesterday, ${TIME.format(at)}`;
  return (at.getFullYear() === now.getFullYear() ? DATE : DATED).format(at);
}

export function Problem({ problem }: { problem: ApiError }) {
  return (
    <p role="alert" className="px-4 text-sm text-pretty text-error">
      {sentence(problem.message)}
      {problem.hint && <span className="text-pencil"> {sentence(problem.hint)}</span>}
    </p>
  );
}

function Row({ row, pick }: { row: ActivityRow; pick: (person: string) => void }) {
  const cell = "border-t border-white/6 px-3 py-2.5 whitespace-nowrap";
  return (
    <tr>
      <td className={`${cell} text-soft`}>{when(row.at)}</td>
      <td className={cell}>
        <button
          type="button"
          onClick={() => pick(row.name)}
          className="rounded font-medium text-ink hover:text-action pointer-coarse:py-2"
        >
          {row.name}
        </button>
      </td>
      <td className={cell}>
        <Chip tone={row.kind === "play" ? "good" : "plain"}>{KINDS[row.kind]}</Chip>
      </td>
      <td className={`${cell} min-w-60 whitespace-normal text-ink`}>{row.what}</td>
      <td className={`${cell} text-soft`}>{row.where ?? "—"}</td>
      <td className={`${cell} font-mono text-xs text-soft`}>{row.ip ?? "—"}</td>
    </tr>
  );
}

/** Last activity: each person's latest, or everything one person did. The page wraps it in the `#last-activity` anchor. */
export function LastActivity({ person, range, pick }: Section) {
  const { activity, setActivity, problem, setProblem } = useActivity(person, range);
  const [loading, setLoading] = useState(false);
  const older = () => {
    if (!activity || person === null) return;
    setLoading(true);
    fetchActivity({ person, range, before: activity.rows.at(-1)?.at }).then(
      (page) => {
        setLoading(false);
        setActivity({ ...page, rows: [...activity.rows, ...page.rows] });
      },
      (thrown) => {
        setLoading(false);
        setProblem(asApiError(thrown));
      },
    );
  };
  const rows = activity?.rows ?? [];
  const head = "border-b border-rule px-3 py-2 text-left font-medium whitespace-nowrap";
  return (
    <section
      aria-labelledby="last-activity-head"
      className="flex flex-col gap-2 rounded-xl border border-rule bg-raised px-2 pt-4 pb-1.5"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2.5 px-3">
        <h2 id="last-activity-head" className="text-sm font-medium text-ink">
          Last activity
        </h2>
        <span className="text-[0.8125rem] text-pencil">
          {person === null ? "Each person’s latest, newest first" : `Everything ${person} did, newest first`}
        </span>
      </div>
      {problem && <Problem problem={problem} />}
      {activity && rows.length === 0 && (
        <p className="px-3 pb-3 text-sm text-pencil">
          {person === null ? "No one has done anything yet." : `${person} did nothing in these ${SPANS[range]}.`}
        </p>
      )}
      {rows.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-190 border-collapse text-[0.8125rem] tabular-nums">
            <thead className="text-xs text-pencil">
              <tr>
                {["When", "Person", "Type", "What", "Where", "IP"].map((name) => (
                  <th key={name} scope="col" className={head}>
                    {name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, place) => (
                <Row key={`${row.at} ${row.kind} ${place}`} row={row} pick={pick} />
              ))}
            </tbody>
          </table>
        </div>
      )}
      {activity?.more && (
        <div className="px-3 pb-2">
          <Button variant="quiet" onClick={older} disabled={loading}>
            {loading ? "Loading…" : "Show older"}
          </Button>
        </div>
      )}
    </section>
  );
}

/** The picked person's last activity in their card's `<dl>`: `<div>`s, each a `<dt>` and its `<dd>`. */
export function LastFacts({ person, range }: Section) {
  const { activity } = useActivity(person, range);
  const them = activity?.people.find((someone) => someone.name === person);
  if (!them) return null;
  return (
    <div>
      <dt>Last activity</dt>
      <dd>{them.signed_in ? when(them.last) : "Never signed in"}</dd>
    </div>
  );
}
