import { type CSSProperties, useEffect, useState } from "react";
import { type ApiError, asApiError, change, type Job, type Storage, storage } from "../api";
import { setTitle } from "../lib/brand";
import { bytes, count, percent, rate, sentence, span } from "../lib/format";
import { listed, STATE_WORDS, useJobs, waiting } from "../lib/jobs";
import { readable } from "../lib/release";
import { downloadsPath, Link, watchPath } from "../router";
import { Button, buttonClass } from "../ui/Button";
import { Header } from "../ui/Header";
import { Meter } from "../ui/Meter";
import { stayed } from "./stayed";
import { SHORT_ID } from "../wire";

function facts(job: Job): string {
  const { progress } = job;
  const size = progress.size;
  const have =
    size === null ? null : job.state === "done" ? bytes(size) : `${bytes(progress.verified)} of ${bytes(size)}`;
  const moving = job.state === "downloading" && !job.waiting_for;
  return [
    waiting(job) ?? STATE_WORDS[job.state],
    have,
    moving ? rate(progress.down_rate) : null,
    moving ? count(progress.peers, "peer") : null,
    moving && progress.eta !== null ? `${span(progress.eta)} left` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

type Action = "pause" | "resume" | "remove";

/** Someone with an account, in their colour, with the bytes of the plays they started. */
interface Person {
  id: string;
  name: string;
  color: string;
  bytes: number;
}

/** Each person's colour comes from the order they were added, and wraps after four. */
function people(shared: Storage | null): Person[] {
  return (shared?.by_user ?? []).map((share, at) => ({
    id: share.user,
    name: share.name,
    color: `var(--color-person-${(at % 4) + 1})`,
    bytes: share.bytes,
  }));
}

/** Shared storage, read again when the downloads listed change and every few seconds as they grow. */
function useStorage(ids: string): Storage | null {
  const [shared, setShared] = useState<Storage | null>(null);
  useEffect(() => {
    const stop = new AbortController();
    const read = () => void storage(stop.signal).then(setShared, () => {});
    read();
    const every = setInterval(read, 5000);
    return () => {
      clearInterval(every);
      stop.abort();
    };
  }, [ids]);
  return shared;
}

function Dot({ color, className = "size-2 rounded-xs" }: { color: string; className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={`shrink-0 bg-(--dot) ${className}`}
      style={{ "--dot": color } as CSSProperties}
    />
  );
}

function StoragePanel({ shared, everyone }: { shared: Storage; everyone: Person[] }) {
  const [help, setHelp] = useState(false);
  const { used, max, free } = shared;
  const whole = Math.max(max ?? used, 1);
  const parts = [...everyone];
  if (shared.incognito > 0) {
    parts.push({ id: "incognito", name: "Incognito", color: "var(--color-pencil)", bytes: shared.incognito });
  }
  return (
    <section
      aria-labelledby="storage"
      className="mt-3 flex flex-col gap-3 rounded-xl border border-rule bg-raised px-4.5 py-4 text-sm"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="storage" className="font-medium text-ink">
          Shared storage
        </h2>
        <p className="tabular-nums">
          <span className="text-ink">{bytes(used)}</span>
          {max === null ? " · no limit" : ` of ${bytes(max)}${free === null ? "" : ` · ${bytes(free)} free`}`}
        </p>
      </div>
      <div
        role="img"
        aria-label="Storage used by each person"
        className="flex h-2 gap-0.5 overflow-hidden rounded-full bg-white/10"
      >
        {parts
          .filter((part) => part.bytes > 0)
          .map((part) => (
            <div
              key={part.id}
              className="w-(--share) bg-(--dot)"
              style={{ "--share": `${(part.bytes / whole) * 100}%`, "--dot": part.color } as CSSProperties}
            />
          ))}
      </div>
      <div className="flex flex-wrap justify-between gap-x-5 gap-y-2 text-[0.8125rem] tabular-nums">
        <ul role="list" className="flex flex-wrap gap-x-5 gap-y-2">
          {parts.map((part) => (
            <li key={part.id} className="flex items-center gap-1.5">
              <Dot color={part.color} />
              {part.name} {bytes(part.bytes)}
            </li>
          ))}
        </ul>
        <p className="relative text-pencil">
          All in {shared.folder} ·{" "}
          <button
            type="button"
            aria-expanded={help}
            onClick={() => setHelp(!help)}
            onBlur={() => setHelp(false)}
            onKeyDown={(event) => event.key === "Escape" && setHelp(false)}
            className="cursor-pointer text-action hover:text-ink"
          >
            Set in config.yaml
          </button>
          {help && (
            <span
              role="status"
              className="absolute top-full right-0 z-20 mt-2 w-64 animate-pop rounded-xl border border-white/10 bg-raised/97 p-3 text-soft shadow-[0_12px_32px_rgba(0,0,0,0.45)] motion-reduce:animate-none"
            >
              The limit is <code className="font-mono text-ink">plays.max</code> in config.yaml, such as 2TiB or none.
              torrential reads it when it starts.
            </span>
          )}
        </p>
      </div>
    </section>
  );
}

/** Who started a download, and in its title who else watched it. */
function Badge({ ids, everyone }: { ids: string[]; everyone: Person[] }) {
  const [first, ...others] = ids
    .map((id) => everyone.find((person) => person.id === id))
    .filter((p) => p !== undefined);
  if (!first) return null;
  return (
    <span
      title={others.length > 0 ? `Also watched by ${others.map((person) => person.name).join(", ")}` : undefined}
      className="flex shrink-0 items-center gap-1.25 rounded-full border border-rule py-px pr-2 pl-1.5 text-xs text-soft"
    >
      <Dot color={first.color} className="size-1.75 rounded-full" />
      {first.name}
    </span>
  );
}

function Row({
  job,
  players,
  everyone,
  onFailed,
  onStayed,
}: {
  job: Job;
  players: string[];
  everyone: Person[];
  onFailed: (error: ApiError) => void;
  onStayed: (said: string | null) => void;
}) {
  const [busy, setBusy] = useState<Action | null>(null);
  const name = readable(job.name ?? job.id.slice(0, SHORT_ID));
  const { progress } = job;
  const fraction = job.state === "done" ? 1 : progress.size ? progress.verified / progress.size : 0;
  const stopped = job.state === "paused" || job.state === "error";
  const act = (action: Action) => {
    setBusy(action);
    change(action, [job.id])
      .then(([removed]) => action === "remove" && removed && onStayed(stayed(name.title, removed)))
      .catch((thrown) => onFailed(asApiError(thrown)))
      .finally(() => setBusy(null));
  };

  return (
    <li className="grid grid-cols-1 items-center gap-x-6 gap-y-2 py-4 sm:grid-cols-[minmax(0,1fr)_--spacing(78)]">
      <div className="flex min-w-0 flex-col gap-2">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="truncate text-base font-medium text-ink sm:text-sm" title={job.name ?? undefined}>
            {name.title} <span className="font-normal text-pencil">{name.tags}</span>
          </div>
          <Badge ids={players} everyone={everyone} />
        </div>
        <Meter
          fraction={fraction}
          label="Downloaded"
          tone={job.state === "downloading" || job.state === "done" ? "action" : "muted"}
        />
        <div className="flex flex-col gap-0.5 text-sm tabular-nums">
          <p className="truncate text-pencil">
            {facts(job)}
            {job.state !== "done" && progress.size ? ` · ${percent(fraction)}` : ""}
          </p>
          {job.state === "error" && (
            <p className="text-pretty text-error">
              {sentence(job.error.message)}
              {job.error.hint && <span className="text-pencil"> {sentence(job.error.hint)}</span>}
            </p>
          )}
        </div>
      </div>
      <div className="flex items-center gap-1 whitespace-nowrap sm:justify-end">
        <Link href={watchPath(job.id)} className={buttonClass({})}>
          Watch
        </Link>
        {job.state !== "done" &&
          (stopped ? (
            <Button variant="quiet" disabled={busy !== null} onClick={() => act("resume")}>
              {job.state === "error" ? "Retry" : "Resume"}
            </Button>
          ) : (
            <Button variant="quiet" disabled={busy !== null} onClick={() => act("pause")}>
              Pause
            </Button>
          ))}
        <Button
          variant="quiet"
          disabled={busy !== null}
          title="Takes it off this list and deletes its files."
          onClick={() => act("remove")}
        >
          Remove
        </Button>
      </div>
    </li>
  );
}

export function DownloadsPage({ user }: { user: string | null }) {
  const { jobs: all, link } = useJobs();
  const downloads = listed(all);
  const shared = useStorage(downloads.map((job) => job.id).join());
  const persons = people(shared);
  const playersOf = (job: Job) => shared?.played_by[job.id] ?? [];
  const startedBy = (person: Person) => downloads.filter((job) => playersOf(job)[0] === person.id);
  const chosen = persons.find((person) => person.name.toLowerCase() === user?.toLowerCase());
  const jobs = chosen ? startedBy(chosen) : downloads;
  const [problem, setProblem] = useState<ApiError | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  useEffect(() => {
    setTitle("Downloads", true);
  }, []);

  return (
    <div className="mx-auto flex min-h-dvh max-w-4xl flex-col px-page pb-16">
      <Header current="downloads" />
      <main className="flex flex-col gap-2 pt-[min(3vh,--spacing(6))]">
        <h1 className="text-lg font-medium text-ink">Downloads</h1>
        {shared && <StoragePanel shared={shared} everyone={persons} />}
        {persons.length > 0 && (
          <nav aria-label="Whose downloads" className="flex flex-wrap gap-1.5 pt-3">
            {[{ name: "Everyone", path: downloadsPath(), count: downloads.length, current: !chosen }]
              .concat(
                persons.map((person) => ({
                  name: person.name,
                  path: downloadsPath(person.name),
                  count: startedBy(person).length,
                  current: person === chosen,
                })),
              )
              .map((tab) => (
                <Link
                  key={tab.path}
                  href={tab.path}
                  replace
                  aria-current={tab.current ? "page" : undefined}
                  className="rounded-lg px-3 py-1.5 text-sm text-soft inset-ring inset-ring-rule hover:text-ink aria-[current=page]:bg-ink aria-[current=page]:font-medium aria-[current=page]:text-paper aria-[current=page]:inset-ring-0"
                >
                  {tab.name} · {tab.count}
                </Link>
              ))}
          </nav>
        )}
        {problem && (
          <p role="alert" className="text-sm text-pretty text-error">
            {sentence(problem.message)}
            {problem.hint && <span className="text-pencil"> {sentence(problem.hint)}</span>}
          </p>
        )}
        {notice && (
          <p role="status" className="text-sm text-pretty text-pencil">
            {notice}
          </p>
        )}
        {jobs.length > 0 ? (
          <ul role="list" className="divide-y divide-white/8">
            {jobs.map((job) => (
              <Row
                key={job.id}
                job={job}
                players={playersOf(job)}
                everyone={persons}
                onFailed={setProblem}
                onStayed={setNotice}
              />
            ))}
          </ul>
        ) : (
          <p className="max-w-[60ch] pt-4 text-base text-pretty text-pencil sm:text-sm">
            {link === "connecting"
              ? "Connecting to the torrential engine."
              : chosen
                ? `${chosen.name} has started no download.`
                : "Nothing has been downloaded yet. What you watch shows up here."}
          </p>
        )}
      </main>
    </div>
  );
}
