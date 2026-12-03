import type { Job } from "../api";
import { useUser } from "../lib/account";
import { bytes, percent, rate } from "../lib/format";
import { listed, STATE_WORDS, useJobs, waiting } from "../lib/jobs";
import { readable } from "../lib/release";
import { Link, watchPath } from "../router";
import { SHORT_ID } from "../wire";

const SHOWN = 6;
const ROW =
  "grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-6 gap-y-1.5 rounded-lg px-3 py-2.5 hover:bg-white/5";

function summary(job: Job): string {
  const { progress } = job;
  const waits = waiting(job);
  if (waits) return waits;
  const share = progress.size ? percent(progress.verified / progress.size) : null;
  switch (job.state) {
    case "downloading":
      return [share, rate(progress.down_rate)].filter(Boolean).join(" · ");
    case "done":
      return progress.size ? bytes(progress.size) : STATE_WORDS.done;
    case "paused":
      return [STATE_WORDS.paused, share].filter(Boolean).join(" · ");
    case "error":
    case "metadata":
    case "queued":
    case "checking":
      return STATE_WORDS[job.state];
  }
}

function Download({ job }: { job: Job }) {
  const name = readable(job.name ?? job.id.slice(0, SHORT_ID));
  return (
    <li>
      <Link href={watchPath(job.id)} className={ROW}>
        <div className="truncate text-base font-medium text-ink sm:text-sm">
          {name.title} <span className="font-normal text-pencil">{name.tags}</span>
        </div>
        <div
          className="text-sm text-soft tabular-nums data-failed:text-error"
          data-failed={job.state === "error" ? "" : undefined}
        >
          {summary(job)}
        </div>
      </Link>
    </li>
  );
}

/** The latest downloads, shown before a search. */
export function Recent() {
  const { jobs, link } = useJobs();
  const admin = useUser().role === "admin";
  const others = listed(jobs);

  if (others.length === 0) {
    return (
      <p className="max-w-[60ch] text-base text-pretty text-pencil sm:text-sm">
        {link === "connecting"
          ? "Connecting to the torrential engine."
          : "Search for something to watch. It plays here while it downloads."}
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-8">
      {others.length > 0 && (
        <section aria-labelledby="downloads" className="flex flex-col gap-1">
          <div className="flex items-baseline justify-between">
            <h2 id="downloads" className="text-sm font-medium text-pencil">
              Downloads
            </h2>
            {admin && others.length > SHOWN && (
              <Link href="/downloads" className="rounded-sm text-sm text-soft hover:text-ink">
                All {jobs.length}
              </Link>
            )}
          </div>
          <ul role="list" className="-mx-3">
            {others.slice(0, SHOWN).map((job) => (
              <Download key={job.id} job={job} />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}
