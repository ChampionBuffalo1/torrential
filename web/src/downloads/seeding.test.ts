import { expect, test } from "bun:test";
import type { Job } from "../api";
import { jobAction, seedingRate, seedingWords } from "./seeding";

function job(state: Job["state"], seeding: Job["seeding"] = null, up_rate = 0): Job {
  return { state, seeding, progress: { up_rate } } as Job;
}

test("a seeding download says its state and ratio once the engine has sampled it", () => {
  expect(seedingWords(job("done", { state: "active", ratio: 1.2 }))).toBe("Seeding · ratio 1.2");
  expect(seedingWords(job("done", { state: "active", ratio: undefined }))).toBe("Seeding");
  expect(seedingWords(job("done", { state: "waiting", ratio: null }))).toBe("Waiting to seed");
  expect(seedingWords(job("done", { state: "paused" }))).toBe("Seeding paused");
  expect(seedingWords(job("done"))).toBeNull();
  expect(seedingWords(job("downloading", { state: "active", ratio: 1.2 }))).toBeNull();
});

test("an active seed shows its upload rate only while it uploads and knows its ratio", () => {
  expect(seedingRate(job("done", { state: "active", ratio: 1.2 }, 102_400))).toBe("100 KiB/s up");
  expect(seedingRate(job("done", { state: "active", ratio: 1.2 }))).toBeNull();
  expect(seedingRate(job("done", { state: "active" }, 102_400))).toBeNull();
  expect(seedingRate(job("done", { state: "waiting" }, 102_400))).toBeNull();
  expect(seedingRate(job("done", { state: "paused" }, 102_400))).toBeNull();
  expect(seedingRate(job("done", null, 102_400))).toBeNull();
});

test("only a seeding done download offers pause and resume when done", () => {
  expect(jobAction(job("done", { state: "active" }))).toEqual({ act: "pause", label: "Pause" });
  expect(jobAction(job("done", { state: "waiting" }))).toEqual({ act: "pause", label: "Pause" });
  expect(jobAction(job("done", { state: "paused" }))).toEqual({ act: "resume", label: "Resume" });
  expect(jobAction(job("done"))).toBeNull();
  expect(jobAction(job("paused"))).toEqual({ act: "resume", label: "Resume" });
  expect(jobAction(job("error"))).toEqual({ act: "resume", label: "Retry" });
  expect(jobAction(job("downloading"))).toEqual({ act: "pause", label: "Pause" });
});
