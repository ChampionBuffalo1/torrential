import { useEffect, useState, useSyncExternalStore } from "react";
import { type ApiError, type Job, type JobEvent, type JobState, type Storage, storage, watchJobs } from "../api";
import { latest } from "./useLatest";

export interface JobsView {
  /** `lost` while the engine cannot be reached. The browser keeps trying, and a snapshot follows when it answers. */
  link: "connecting" | "live" | "lost";
  /** Newest first. */
  jobs: Job[];
}

// One event stream for the whole app, open while any component reads jobs.
let view: JobsView = { link: "connecting", jobs: [] };
let stop: (() => void) | null = null;
const listeners = new Set<() => void>();

function publish(next: JobsView): void {
  view = next;
  listeners.forEach((listener) => listener());
}

function newestFirst(jobs: Job[]): Job[] {
  return [...jobs].sort((a, b) => b.added_at - a.added_at || a.id.localeCompare(b.id));
}

function apply(event: JobEvent): void {
  switch (event.event) {
    case "snapshot":
      return publish({ link: "live", jobs: newestFirst(event.jobs) });
    case "job": {
      const others = view.jobs.filter((job) => job.id !== event.job.id);
      return publish({ link: "live", jobs: newestFirst([...others, event.job]) });
    }
    case "removed":
      return publish({ link: "live", jobs: view.jobs.filter((job) => job.id !== event.id) });
    case "heartbeat":
      if (view.link !== "live") publish({ ...view, link: "live" });
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  stop ??= watchJobs(apply, (connected) => {
    // An open stream is live once its snapshot arrives, which `apply` records.
    if (!connected && view.link !== "lost") publish({ ...view, link: "lost" });
  });
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      stop?.();
      stop = null;
      view = { ...view, link: "connecting" };
    }
  };
}

export function useJobs(): JobsView {
  return useSyncExternalStore(subscribe, () => view);
}

function find(id: string | null): Job | null {
  if (!id) return null;
  return view.jobs.find((job) => job.id === id) ?? view.jobs.find((job) => job.id.startsWith(id)) ?? null;
}

/**
 * The download with this ID, or whose ID starts with it. A job keeps its object until an event
 * changes it, so news about other downloads renders nothing here.
 */
export function useJob(id: string | null): Job | null {
  return useSyncExternalStore(subscribe, () => find(id));
}

/** What `useJob` gives, outside of a render. Only news while a component reads jobs. */
export const jobNow = find;

/** Whether a download is here, or some of it comes in. */
export function sending({ state, progress }: Job): boolean {
  return state === "done" || state === "checking" || progress.down_rate > 0;
}

/** What each state of a download is called on a page. */
export const STATE_WORDS: Record<JobState, string> = {
  queued: "Queued",
  metadata: "Finding peers",
  checking: "Checking files",
  downloading: "Downloading",
  paused: "Paused",
  done: "Done",
  error: "Failed",
};

/** Why a download that needs peers gets none: the network interface torrents are bound to is down. */
export function waiting(job: Job): string | null {
  return job.waiting_for ? `Waiting for ${job.waiting_for}` : null;
}

/** A download fetching pieces now: downloading, and not waiting for its network interface. */
export function moving(job: Job): boolean {
  return job.state === "downloading" && !job.waiting_for;
}

/** The user ID of whoever started `job`, the first to play it, as `shared` records. */
export function starter(job: Job, shared: Storage | null): string | null {
  return shared?.played_by[job.id]?.[0] ?? null;
}

/** How often the plays folder is read again while a download grows it. */
const GROWING_EVERY = 5000;

/**
 * The plays folder, read once the first list of downloads arrives, again when a listed one comes, goes or
 * changes state, and every few seconds while one of them is moving. The last read stays until the next one answers. A change of
 * `again` reads it again too.
 */
export function useStorage(again = 0): [Storage | null, ApiError | null] {
  const { link, jobs: all } = useJobs();
  const [shared, setShared] = useState<Storage | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  const arrived = link !== "connecting";
  const jobs = listed(all);
  const changes = jobs.map((job) => `${job.id}:${job.state}`).join();
  const growing = jobs.some(moving);
  useEffect(() => {
    if (!arrived) return;
    const answered = (read: Storage) => {
      setShared(read);
      setProblem(null);
    };
    let stop = latest(storage, answered, setProblem);
    if (!growing) return stop;
    const every = setInterval(() => {
      stop();
      stop = latest(storage, answered, setProblem);
    }, GROWING_EVERY);
    return () => {
      clearInterval(every);
      stop();
    };
  }, [arrived, changes, growing, again]);
  return [shared, problem];
}

/** The downloads the Downloads page shows: not those started from a link or in incognito. */
export function listed(jobs: Job[]): Job[] {
  return jobs.filter((job) => !job.unlisted);
}

export function isActive(job: Job): boolean {
  return job.state === "downloading" || job.state === "metadata" || job.state === "checking" || job.state === "queued";
}
