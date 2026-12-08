import { expect, test } from "bun:test";
import type { Job, Storage } from "../../api";
import { counts, parts } from "./server";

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
