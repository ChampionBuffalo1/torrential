import type { Job } from "../api";
import { rate } from "../lib/format";

/** What a done download's seeding is doing, or null when it is not seeding. */
export function seedingWords(job: Job): string | null {
  if (job.state !== "done" || !job.seeding) return null;
  if (job.seeding.state === "waiting") return "Waiting to seed";
  if (job.seeding.state === "paused") return "Seeding paused";
  return job.seeding.ratio == null ? "Seeding" : `Seeding · ratio ${job.seeding.ratio.toFixed(1)}`;
}

/** The upload rate of an active seed, once the engine has reported its counters. */
export function seedingRate(job: Job): string | null {
  if (job.state !== "done" || job.seeding?.state !== "active" || job.seeding.ratio == null) return null;
  return job.progress.up_rate > 0 ? `${rate(job.progress.up_rate)} up` : null;
}

/** What the Pause or Resume button beside a download does, or null when it has none. */
export function jobAction(job: Job): { act: "pause" | "resume"; label: string } | null {
  if (job.state === "paused") return { act: "resume", label: "Resume" };
  if (job.state === "error") return { act: "resume", label: "Retry" };
  if (job.state === "done") {
    if (!job.seeding) return null;
    return job.seeding.state === "paused" ? { act: "resume", label: "Resume" } : { act: "pause", label: "Pause" };
  }
  return { act: "pause", label: "Pause" };
}
