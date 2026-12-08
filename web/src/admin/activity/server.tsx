import { type CSSProperties, useState } from "react";
import { type ApiError, type Job, type JobState, type Storage, storage } from "../../api";
import { bytes, count, percent, rate, sentence } from "../../lib/format";
import { listed, moving, STATE_WORDS, starter, useJobs, waiting } from "../../lib/jobs";
import { readable } from "../../lib/release";
import { useLatest } from "../../lib/useLatest";
import { Meter } from "../../ui/Meter";
import { SHORT_ID } from "../../wire";
import type { Section } from "./ActivityPage";
import { duration } from "./duration";

/** The order the Downloads header counts states in. */
const COUNTED: JobState[] = ["downloading", "checking", "metadata", "queued", "paused", "error", "done"];

/** `4 downloading · 1 finding peers · 63 done`, leaving out states no download is in. */
export function counts(jobs: Job[]): string {
  return COUNTED.map((state) => [state, jobs.filter((job) => job.state === state).length] as const)
    .filter(([, n]) => n > 0)
    .map(([state, n]) => `${n.toLocaleString("en")} ${STATE_WORDS[state].toLowerCase()}`)
    .join(" · ");
}

/** The plays folder, read again when a download comes, goes or changes state. */
function useStorage(changes: string): [Storage | null, ApiError | null] {
  const [shared, setShared] = useState<Storage | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  useLatest(
    storage,
    (read) => {
      setShared(read);
      setProblem(null);
    },
    setProblem,
    [changes],
  );
  return [shared, problem];
}

const CARD = "flex min-w-0 flex-col rounded-xl border border-rule bg-raised";
const HEAD = "px-3 py-2 font-normal whitespace-nowrap";
const CELL = "border-t border-white/6 px-3 py-2.5 text-soft";

function stateTone(job: Job): string {
  if (job.state === "error") return "text-error";
  return moving(job) ? "text-action" : "text-soft";
}

function DownloadRow({ job, by, pick, show }: { job: Job; by: string | null } & Pick<Section, "pick" | "show">) {
  const name = readable(job.name ?? `${job.id.slice(0, SHORT_ID)}, no name yet`);
  const { progress } = job;
  const fraction = progress.size ? progress.verified / progress.size : 0;
  const going = moving(job);
  const finding = going || job.state === "metadata";
  return (
    <tr>
      <td className={`${CELL} sticky left-0 bg-raised`}>
        <div className="max-w-65 truncate text-ink" title={job.name ?? undefined}>
          {name.title} <span className="text-pencil">{name.tags}</span>
        </div>
      </td>
      <td className={CELL}>
        {by ? (
          <button
            type="button"
            title={`Show only ${by}`}
            onClick={() => pick(by)}
            className="cursor-pointer rounded-sm hover:text-ink tv:focus:outline-solid"
          >
            {by}
          </button>
        ) : (
          "—"
        )}
      </td>
      <td className={CELL}>
        <span className={`rounded-full border border-current px-2 py-px text-xs whitespace-nowrap ${stateTone(job)}`}>
          {waiting(job) ?? STATE_WORDS[job.state]}
        </span>
      </td>
      <td className={CELL}>
        <div className="flex items-center gap-2">
          <div className="w-22">
            <Meter fraction={fraction} label={`${name.title} downloaded`} tone={going ? "action" : "muted"} />
          </div>
          <span className="w-9">{percent(fraction)}</span>
        </div>
      </td>
      <td className={`${CELL} whitespace-nowrap`}>{going ? rate(progress.down_rate) : "—"}</td>
      <td className={CELL}>{finding ? progress.peers.toLocaleString("en") : "—"}</td>
      <td className={CELL}>
        {job.state === "error" ? (
          <span className="block min-w-48 text-pretty text-error">{sentence(job.error.message)}</span>
        ) : going && progress.eta !== null ? (
          duration(progress.eta / 3600, show)
        ) : (
          "—"
        )}
      </td>
    </tr>
  );
}

function Downloads({
  jobs,
  loading,
  problem,
  startedBy,
  person,
  pick,
  show,
}: {
  jobs: Job[];
  loading: boolean;
  /** Why the list cannot be drawn: whose downloads these are did not load. */
  problem: ApiError | null;
  startedBy: (job: Job) => string | null;
} & Pick<Section, "person" | "pick" | "show">) {
  const going = jobs.filter((job) => job.state !== "done");
  return (
    <section aria-labelledby="server-downloads" className={`${CARD} flex-[999_1_40rem] gap-2 px-2 pt-4 pb-1.5`}>
      <div className="flex flex-wrap items-baseline justify-between gap-2.5 px-3">
        <h3 id="server-downloads" className="text-sm font-medium text-ink">
          Downloads
        </h3>
        <span className="text-[0.8125rem] text-pencil">{counts(jobs)}</span>
      </div>
      {loading ? null : problem ? (
        <p role="alert" className="px-3 pt-1 pb-3 text-sm text-error">
          {sentence(problem.message)}
        </p>
      ) : going.length > 0 ? (
        <div className="overflow-x-auto">
          <table className="w-full min-w-175 border-collapse text-left text-[0.8125rem] tabular-nums">
            <thead className="text-pencil">
              <tr>
                <th scope="col" className={`${HEAD} sticky left-0 bg-raised`}>
                  Name
                </th>
                <th scope="col" className={HEAD}>
                  Started by
                </th>
                <th scope="col" className={HEAD}>
                  State
                </th>
                <th scope="col" className={HEAD}>
                  Progress
                </th>
                <th scope="col" className={HEAD}>
                  Speed
                </th>
                <th scope="col" className={HEAD}>
                  Peers
                </th>
                <th scope="col" className={HEAD}>
                  Time left
                </th>
              </tr>
            </thead>
            <tbody>
              {going.map((job) => (
                <DownloadRow key={job.id} job={job} by={startedBy(job)} pick={pick} show={show} />
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <p className="px-3 pt-1 pb-3 text-sm text-pencil">
          {person ? `${person} has nothing downloading.` : "Nothing is downloading."}
        </p>
      )}
    </section>
  );
}

/** One part of the plays folder's bar: a person, everyone else, or incognito. */
interface Part {
  key: string;
  name: string;
  bytes: number;
  /** The Tailwind background the part is drawn in. */
  tone: string;
  picked: boolean;
}

/** The three people whose plays take the most, the picked person too, then everyone else and incognito. */
export function parts(shared: Storage, picked: string | null): Part[] {
  const ranked = shared.by_user
    .filter((share) => share.bytes > 0 || share.user === picked)
    .sort((a, b) => b.bytes - a.bytes);
  const shown = ranked.filter((share, place) => place < 3 || share.user === picked);
  const people = shown.map((share) => ({
    key: share.user,
    name: share.name,
    bytes: share.bytes,
    tone: share.user === picked ? "bg-action" : "bg-soft",
    picked: share.user === picked,
  }));
  const theirs = people.reduce((sum, part) => sum + part.bytes, 0);
  const rest = Math.max(0, shared.used - theirs - shared.incognito);
  return [
    ...people,
    { key: "rest", name: "Everyone else", bytes: rest, tone: "bg-pencil", picked: false },
    { key: "incognito", name: "Incognito", bytes: shared.incognito, tone: "bg-incognito", picked: false },
  ].filter((part) => part.bytes > 0 || part.picked);
}

function StorageCard({
  shared,
  problem,
  picked,
}: {
  shared: Storage | null;
  problem: ApiError | null;
  picked: string | null;
}) {
  const body = () => {
    if (problem) return <p className="text-sm text-error">{sentence(problem.message)}</p>;
    if (!shared) return null;
    if (shared.used === 0) return <p className="text-sm text-pencil">Nothing is in the plays folder yet.</p>;
    const { used, max, free, unplayed } = shared;
    const whole = Math.max(max ?? used, used, 1);
    const drawn = parts(shared, picked);
    return (
      <>
        <p className="text-[0.8125rem] text-soft">
          <b className="text-xl font-medium text-ink tabular-nums">{bytes(used)}</b>{" "}
          {max === null ? "in the plays folder, with no limit" : `of a ${bytes(max)} plays limit`}
          {free === null ? "" : ` · ${bytes(free)} free`}
        </p>
        <div
          role="img"
          aria-label={`The plays folder by person: ${drawn.map((part) => `${part.name} ${bytes(part.bytes)}`).join(", ")}`}
          className="flex h-2.5 gap-px overflow-hidden rounded-full bg-white/10"
        >
          {drawn.map((part) => (
            <div
              key={part.key}
              title={`${part.name} ${bytes(part.bytes)}`}
              className={`w-(--share) ${part.tone}`}
              style={{ "--share": `${(part.bytes / whole) * 100}%` } as CSSProperties}
            />
          ))}
        </div>
        <ul role="list" className="flex flex-col gap-1.5 text-[0.8125rem] tabular-nums">
          {drawn.map((part) => (
            <li
              key={part.key}
              className={`flex justify-between gap-3 ${part.picked ? "font-medium text-ink" : "text-soft"}`}
            >
              <span className="flex items-center gap-2">
                <span aria-hidden="true" className={`size-2.25 shrink-0 rounded-xs ${part.tone}`} />
                {part.name}
              </span>
              {bytes(part.bytes)}
            </li>
          ))}
        </ul>
        <p className="mt-1 border-t border-white/6 pt-2.5 text-[0.8125rem] text-pretty text-pencil">
          {unplayed.count > 0 ? (
            <>
              <span className="text-ink">{bytes(unplayed.bytes)}</span> in {count(unplayed.count, "download")} no one
              has played in 90 days.
            </>
          ) : (
            "Everything in the plays folder was played in the last 90 days."
          )}
        </p>
      </>
    );
  };
  return (
    <section aria-labelledby="server-storage" className={`${CARD} flex-[1_1_21.25rem] gap-2.5 px-5 py-4.5`}>
      <h3 id="server-storage" className="text-sm font-medium text-ink">
        Storage
      </h3>
      {body()}
    </section>
  );
}

/** Downloads and the plays folder. With a person picked, only the downloads they started, and their part of the folder. */
export function Server({ person, show, pick, everyone }: Section) {
  const { jobs: all, link } = useJobs();
  const listedJobs = listed(all);
  const [shared, problem] = useStorage(listedJobs.map((job) => `${job.id}:${job.state}`).join());
  const picked = everyone.users.find((user) => user.name.toLowerCase() === person?.toLowerCase()) ?? null;
  const startedBy = (job: Job) => everyone.users.find((user) => user.id === starter(job, shared))?.name ?? null;
  // Whose download each is arrives with the plays folder, so a picked person's list waits for it.
  const loading = link === "connecting" || (picked !== null && !shared && !problem);
  const jobs = picked ? listedJobs.filter((job) => starter(job, shared) === picked.id) : listedJobs;
  return (
    <section aria-labelledby="server-heading" className="flex flex-col gap-2.5">
      <h2 id="server-heading" className="text-sm font-medium text-ink">
        Server
      </h2>
      <div className="flex flex-wrap gap-2.5">
        <Downloads
          jobs={jobs}
          loading={loading}
          problem={picked && !shared ? problem : null}
          startedBy={startedBy}
          person={picked?.name ?? person}
          pick={pick}
          show={show}
        />
        <StorageCard shared={shared} problem={problem} picked={picked?.id ?? null} />
      </div>
    </section>
  );
}
