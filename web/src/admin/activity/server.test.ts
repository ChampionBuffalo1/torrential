import { expect, test } from "bun:test";
import type { Job, Storage } from "../../api";
import { counts, parts, rowText } from "./server";

const GIB = 1024 ** 3;

function folder(people: [string, number][], incognito: number, unclaimed = 0): Storage {
  const by_user = people.map(([name, gib]) => ({ user: name.toLowerCase(), name, bytes: gib * GIB }));
  const used = by_user.reduce((sum, share) => sum + share.bytes, 0) + incognito * GIB + unclaimed * GIB;
  return {
    used,
    max: 3500 * GIB,
    free: 600 * GIB,
    folder: "/plays",
    by_user,
    incognito: incognito * GIB,
    unplayed: { bytes: 0, count: 0 },
    played_by: {},
  };
}

const named = (drawn: ReturnType<typeof parts>) => drawn.map((part) => [part.name, part.bytes / GIB, part.picked]);

test("the bar shows the three people whose plays take the most, then everyone else and incognito", () => {
  const shared = folder(
    [
      ["Ava", 1000],
      ["Ben", 640],
      ["Chloe", 420],
      ["Dev", 300],
      ["Hiro", 0],
    ],
    120,
    10,
  );
  expect(named(parts(shared, null))).toEqual([
    ["Ava", 1000, false],
    ["Ben", 640, false],
    ["Chloe", 420, false],
    ["Everyone else", 310, false],
    ["Incognito", 120, false],
  ]);
});

test("a picked person outside the top three gets their own part, and one with nothing still shows", () => {
  const shared = folder(
    [
      ["Ava", 1000],
      ["Ben", 640],
      ["Chloe", 420],
      ["Dev", 300],
      ["Hiro", 0],
    ],
    0,
  );
  expect(named(parts(shared, "dev"))).toEqual([
    ["Ava", 1000, false],
    ["Ben", 640, false],
    ["Chloe", 420, false],
    ["Dev", 300, true],
  ]);
  expect(named(parts(shared, "hiro")).at(-2)).toEqual(["Hiro", 0, true]);
});

test("the Downloads header counts each state a download is in, in a fixed order", () => {
  const jobs = ["done", "downloading", "error", "downloading", "metadata", "done", "done"].map(
    (state) => ({ state }) as Job,
  );
  expect(counts(jobs)).toBe("2 downloading · 1 finding peers · 1 failed · 3 done");
  expect(counts([])).toBe("");
});

const MIB = 1024 ** 2;

function job(state: string, more: object = {}): Job {
  const progress = { size: 4 * GIB, verified: GIB, down_rate: 1.5 * MIB, peers: 12, eta: 5400 };
  return { state, progress, waiting_for: null, ...more } as unknown as Job;
}

test("a downloading row says its speed, peers and time left", () => {
  const text = rowText(job("downloading"), "auto");
  expect(text).toEqual({
    state: "Downloading",
    tone: "good",
    fraction: 0.25,
    speed: "1.5 MiB/s",
    peers: 12,
    left: "1 h 30 m",
    error: null,
  });
});

test("a row waiting for its interface, finding peers or failed says only what applies", () => {
  const waiting = rowText(job("downloading", { waiting_for: "wg0" }), "auto");
  expect(waiting).toMatchObject({ state: "Waiting for wg0", tone: "warn", speed: null, peers: null, left: null });
  expect(rowText(job("metadata"), "auto")).toMatchObject({
    state: "Finding peers",
    speed: null,
    peers: 12,
    left: null,
  });
  const failed = rowText(job("error", { error: { message: "disk is full" } }), "auto");
  expect(failed).toMatchObject({ state: "Failed", tone: "bad", speed: null, left: null, error: "Disk is full." });
});
