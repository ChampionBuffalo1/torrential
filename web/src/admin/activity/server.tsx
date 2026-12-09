import { type CSSProperties, useState } from "react";
import { type ApiError, type Job, type JobState, type Storage, storage } from "../../api";
import { bytes, count, percent, rate, sentence } from "../../lib/format";
import { listed, moving, STATE_WORDS, starter, useJobs, waiting } from "../../lib/jobs";
import { type ReadableName, readable } from "../../lib/release";
import { useLatest } from "../../lib/useLatest";
import { Chip } from "../../ui/Chip";
import { Meter } from "../../ui/Meter";
import { Problem } from "../../ui/Problem";
import { SHORT_ID } from "../../wire";
import type { Section } from "./ActivityPage";
import { duration, type Show } from "./duration";
import { CARD, type Column, PersonButton, Table } from "./parts";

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
const PAD = "px-4 sm:px-3";

/** What a download's row says, in the table or stacked. A part that does not apply is null. */
export interface RowText {
  state: string;
  tone: "good" | "bad" | "warn" | "plain";
  fraction: number;
  speed: string | null;
  peers: number | null;
  left: string | null;
  error: string | null;
}

export function rowText(job: Job, show: Show): RowText {
  const { progress } = job;
  const going = moving(job);
  const tone = job.state === "error" ? "bad" : job.waiting_for ? "warn" : going ? "good" : "plain";
  return {
    state: waiting(job) ?? STATE_WORDS[job.state],
    tone,
    fraction: progress.size ? progress.verified / progress.size : 0,
    speed: going ? rate(progress.down_rate) : null,
    peers: going || job.state === "metadata" ? progress.peers : null,
    left: going && progress.eta !== null ? duration(progress.eta / 3600, show) : null,
    error: job.state === "error" ? sentence(job.error.message) : null,
  };
}

interface Download {
  job: Job;
  name: ReadableName;
  text: RowText;
  by: string | null;
}

/** A missing value: a dash in the table, nothing on a phone, where the value has no heading. */
const NONE = <span className="max-sm:hidden">—</span>;

function Downloads({
  jobs,
  loading,
  unknown,
  startedBy,
  person,
  picked,
  pick,
  show,
}: {
  jobs: Job[];
  loading: boolean;
  /** Whose downloads these are did not load, so the picked person's cannot be listed. Storage says why. */
  unknown: boolean;
  startedBy: (job: Job) => string | null;
} & Pick<Section, "person" | "picked" | "pick" | "show">) {
  const rows: Download[] = jobs
    .filter((job) => job.state !== "done")
    .map((job) => ({
      job,
      name: readable(job.name ?? `${job.id.slice(0, SHORT_ID)}, no name yet`),
      text: rowText(job, show),
      by: startedBy(job),
    }));
  const columns: Column<Download>[] = [
    {
      head: "Name",
      cell: ({ job, name }) => (
        <div className="text-ink sm:max-w-65 sm:truncate" title={job.name ?? undefined}>
          {name.title} <span className="text-pencil">{name.tags}</span>
        </div>
      ),
    },
    {
      head: "Started by",
      person: true,
      cell: ({ by }) => (by ? <PersonButton name={by} person={person} pick={pick} /> : "—"),
    },
    { head: "State", label: "bare", cell: ({ text }) => <Chip tone={text.tone}>{text.state}</Chip> },
    {
      head: "Progress",
      label: "bare",
      cell: ({ name, text }) => (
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
      ),
    },
    { head: "Speed", label: "bare", numeric: true, cell: ({ text }) => text.speed ?? NONE },
    {
      head: "Peers",
      label: "bare",
      numeric: true,
      cell: ({ text }) =>
        text.peers === null ? (
          NONE
        ) : (
          <>
            {text.peers.toLocaleString("en")}
            <span className="sm:hidden"> {text.peers === 1 ? "peer" : "peers"}</span>
          </>
        ),
    },
    {
      head: "Time left",
      label: "bare",
      cell: ({ text }) =>
        text.error ? (
          <span className="block text-pretty whitespace-normal text-error sm:min-w-48">{text.error}</span>
        ) : text.left ? (
          <>
            {text.left}
            <span className="sm:hidden"> left</span>
          </>
        ) : (
          NONE
        ),
    },
  ];
  return (
    <section aria-labelledby="server-downloads" className={`${PANEL} flex-[999_1_40rem] gap-2 pt-4 pb-1.5 sm:px-2`}>
      <div className={`flex flex-wrap items-baseline justify-between gap-2.5 ${PAD}`}>
        <h3 id="server-downloads" className="text-sm font-medium text-ink">
          Downloads
        </h3>
        <span className="text-[0.8125rem] text-pencil">{counts(jobs)}</span>
      </div>
      {loading ? null : unknown ? (
        <p className={`${PAD} pt-1 pb-3 text-sm text-pencil`}>Couldn’t tell which downloads {person} started.</p>
      ) : rows.length > 0 ? (
        <Table label="Downloads" columns={columns} rows={rows} keyOf={({ job }) => job.id} picked={picked} />
      ) : (
        <p className={`${PAD} pt-1 pb-3 text-sm text-pencil`}>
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
          unknown={picked !== null && !shared && problem !== null}
          startedBy={startedBy}
          person={person}
          picked={picked}
          pick={pick}
          show={show}
        />
        <StorageCard shared={shared} problem={problem} user={picked?.id ?? null} />
      </div>
    </section>
  );
}
