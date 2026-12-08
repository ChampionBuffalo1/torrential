import { type CSSProperties, useState } from "react";
import { type ApiError, type Job, type JobState, type Storage, storage } from "../../api";
import { bytes, count, percent, rate, sentence } from "../../lib/format";
import { listed, moving, STATE_WORDS, starter, useJobs, waiting } from "../../lib/jobs";
import { readable } from "../../lib/release";
import { useLatest } from "../../lib/useLatest";
import { Chip } from "../../ui/Chip";
import { Meter } from "../../ui/Meter";
import { Problem } from "../../ui/Problem";
import { SHORT_ID } from "../../wire";
import type { Section } from "./ActivityPage";
import { duration, type Show } from "./duration";
import { CARD, PersonButton, TH } from "./parts";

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

const PANEL = `${CARD} flex min-w-0 flex-col`;
const COLUMNS = ["Name", "Started by", "State", "Progress", "Speed", "Peers", "Time left"];
const CELL = "border-t border-white/6 px-3 py-2.5 text-soft";

/** What a download's row says, in the table or stacked. A part that does not apply is null. */
export interface RowText {
  state: string;
  tone: "good" | "bad" | "plain";
  fraction: number;
  /** Speed, peers and time left: `1.5 MB/s · 12 peers · 3 h left`, or null when none applies. */
  motion: string | null;
  speed: string | null;
  peers: number | null;
  left: string | null;
  error: string | null;
}

export function rowText(job: Job, show: Show): RowText {
  const { progress } = job;
  const going = moving(job);
  const speed = going ? rate(progress.down_rate) : null;
  const peers = going || job.state === "metadata" ? progress.peers : null;
  const left = going && progress.eta !== null ? duration(progress.eta / 3600, show) : null;
  const motion = [speed, peers === null ? null : count(peers, "peer"), left && `${left} left`].filter(Boolean);
  return {
    state: waiting(job) ?? STATE_WORDS[job.state],
    tone: job.state === "error" ? "bad" : going ? "good" : "plain",
    fraction: progress.size ? progress.verified / progress.size : 0,
    motion: motion.length > 0 ? motion.join(" · ") : null,
    speed,
    peers,
    left,
    error: job.state === "error" ? sentence(job.error.message) : null,
  };
}

function DownloadRow({
  job,
  by,
  person,
  pick,
  show,
}: { job: Job; by: string | null } & Pick<Section, "person" | "pick" | "show">) {
  const name = readable(job.name ?? `${job.id.slice(0, SHORT_ID)}, no name yet`);
  const text = rowText(job, show);
  return (
    <tr>
      <td className={`${CELL} sticky left-0 bg-raised`}>
        <div className="max-w-36 truncate text-ink sm:max-w-65" title={job.name ?? undefined}>
          {name.title} <span className="text-pencil">{name.tags}</span>
        </div>
      </td>
      <td className={CELL}>{by ? <PersonButton name={by} person={person} pick={pick} /> : "—"}</td>
      <td className={CELL}>
        <Chip tone={text.tone}>{text.state}</Chip>
      </td>
      <td className={CELL}>
        <div className="flex items-center gap-2">
          <div className="w-22">
            <Meter
              fraction={text.fraction}
              label={`${name.title} downloaded`}
              tone={text.tone === "good" ? "action" : "muted"}
            />
          </div>
          <span className="w-9">{percent(text.fraction)}</span>
        </div>
      </td>
      <td className={`${CELL} whitespace-nowrap`}>{text.speed ?? "—"}</td>
      <td className={CELL}>{text.peers?.toLocaleString("en") ?? "—"}</td>
      <td className={CELL}>
        {text.error ? <span className="block min-w-48 text-pretty text-error">{text.error}</span> : (text.left ?? "—")}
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
    <section aria-labelledby="server-downloads" className={`${PANEL} flex-[999_1_40rem] gap-2 px-2 pt-4 pb-1.5`}>
      <div className="flex flex-wrap items-baseline justify-between gap-2.5 px-3">
        <h3 id="server-downloads" className="text-sm font-medium text-ink">
          Downloads
        </h3>
        <span className="text-[0.8125rem] text-pencil">{counts(jobs)}</span>
      </div>
      {loading ? null : problem ? (
        <div className="px-3 pt-1 pb-3">
          <Problem problem={problem} />
        </div>
      ) : going.length > 0 ? (
        <div className="overflow-x-auto">
          <table className="w-full min-w-175 border-collapse text-left text-[0.8125rem] tabular-nums">
            <thead>
              <tr>
                {COLUMNS.map((column, at) => (
                  <th key={column} scope="col" className={at === 0 ? `${TH} sticky left-0 bg-raised` : TH}>
                    {column}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {going.map((job) => (
                <DownloadRow key={job.id} job={job} by={startedBy(job)} person={person} pick={pick} show={show} />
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

/** The three people whose plays take the most, the picked `user` too, then everyone else and incognito. */
export function parts(shared: Storage, user: string | null): Part[] {
  const ranked = shared.by_user
    .filter((share) => share.bytes > 0 || share.user === user)
    .sort((a, b) => b.bytes - a.bytes);
  const shown = ranked.filter((share, place) => place < 3 || share.user === user);
  const people = shown.map((share) => ({
    key: share.user,
    name: share.name,
    bytes: share.bytes,
    tone: share.user === user ? "bg-action" : "bg-soft",
    picked: share.user === user,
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
  user,
}: {
  shared: Storage | null;
  problem: ApiError | null;
  /** The picked person's user ID. */
  user: string | null;
}) {
  const body = () => {
    if (problem) return <Problem problem={problem} />;
    if (!shared) return null;
    if (shared.used === 0) return <p className="text-sm text-pencil">Nothing is in the plays folder yet.</p>;
    const { used, max, free, unplayed } = shared;
    const whole = Math.max(max ?? used, used, 1);
    const drawn = parts(shared, user);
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
    <section aria-labelledby="server-storage" className={`${PANEL} flex-[1_1_21.25rem] gap-2.5 px-5 py-4.5`}>
      <h3 id="server-storage" className="text-sm font-medium text-ink">
        Storage
      </h3>
      {body()}
    </section>
  );
}

/** Downloads and the plays folder. With a person picked, only the downloads they started, and their part of the folder. */
export function Server({ person, picked, show, pick, everyone }: Section) {
  const { jobs: all, link } = useJobs();
  const listedJobs = listed(all);
  const [shared, problem] = useStorage(listedJobs.map((job) => `${job.id}:${job.state}`).join());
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
          person={person}
          pick={pick}
          show={show}
        />
        <StorageCard shared={shared} problem={problem} user={picked?.id ?? null} />
      </div>
    </section>
  );
}
