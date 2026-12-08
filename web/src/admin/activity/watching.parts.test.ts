import { expect, test } from "bun:test";
import { duration, type Show } from "./duration";
import { busiestText, gridlines, kindShares, nothingWatched, stack, titleMeta } from "./watching.parts";

test("an empty range says so in a sentence, for everyone or the person picked", () => {
  expect(nothingWatched(null, "30d")).toBe("No one watched anything in the last 30 days.");
  expect(nothingWatched("Ava", "year")).toBe("Ava watched nothing in the last year.");
});

test("the busiest two hours read as a weekday and a span of the clock", () => {
  expect(busiestText({ weekday: 4, hour: 21 })).toBe("Fridays, 9–11 pm");
  expect(busiestText({ weekday: 0, hour: 11 })).toBe("Mondays, 11 am–1 pm");
  expect(busiestText({ weekday: 6, hour: 23 })).toBe("Sundays, 11 pm–1 am");
  expect(busiestText({ weekday: 2, hour: 0 })).toBe("Wednesdays, 12–2 am");
});

test("a title says what it is, its episodes, and how many watched, unless one person is shown", () => {
  const series = { name: "Night Shift", kind: "series", episodes: 14, people: 5, hours: 3 } as const;
  expect(titleMeta(series, false)).toBe("Series · 14 episodes · 5 people");
  expect(titleMeta(series, true)).toBe("Series · 14 episodes");
  expect(titleMeta({ ...series, kind: "film", episodes: 0, people: 1 }, false)).toBe("Film · 1 person");
  expect(titleMeta({ ...series, kind: "link", episodes: 0, people: 2 }, false)).toBe("Magnet link · 2 people");
});

test("the kind split rounds to whole percents that add up to 100", () => {
  expect(kindShares({ title: 1, link: 1, incognito: 1 })).toEqual({ title: 34, link: 33, incognito: 33 });
  expect(kindShares({ title: 3, link: 1, incognito: 0 })).toEqual({ title: 75, link: 25, incognito: 0 });
  expect(kindShares({ title: 0, link: 0, incognito: 0 })).toEqual({ title: 0, link: 0, incognito: 0 });
});

test("a bar stacks the kinds for everyone, or the person under everyone else", () => {
  const bucket = { start: 0, hours: { title: 2, link: 1, incognito: 0.5 }, everyone: 5 };
  expect(stack(bucket, null).map(({ name, hours }) => [name, hours])).toEqual([
    ["Library", 2],
    ["Magnet links", 1],
    ["Incognito", 0.5],
  ]);
  expect(stack(bucket, "Ava").map(({ name, hours }) => [name, hours])).toEqual([
    ["Ava", 3.5],
    ["Everyone else", 1.5],
  ]);
});

/** The labels of the gridlines over 0. */
const labels = (tallest: number, show: Show) =>
  gridlines(tallest, show)
    .slice(1)
    .map((line) => duration(line, show));

test("gridlines step in whole minutes, hours or days, whichever the labels read in", () => {
  expect(labels(0.6, "auto")).toEqual(["10 m", "20 m", "30 m", "40 m"]);
  expect(labels(9.2, "auto")).toEqual(["2 h", "4 h", "6 h", "8 h", "10 h"]);
  expect(labels(30, "auto")).toEqual(["1 d", "2 d"]);
  expect(labels(200, "auto")).toEqual(["2 d", "4 d", "6 d", "8 d", "10 d"]);
  expect(labels(9.2, "m")).toEqual(["200 m", "400 m", "600 m"]);
  expect(labels(9.2, "h")).toEqual(["2 h", "4 h", "6 h", "8 h", "10 h"]);
  for (const show of ["auto", "m", "h"] as const) {
    for (const tallest of [0.05, 0.4, 1.2, 3, 9.2, 23, 26, 75, 200, 900, 4000]) {
      const lines = gridlines(tallest, show);
      expect(lines.length).toBeLessThanOrEqual(6);
      expect(lines.at(-1)!).toBeGreaterThanOrEqual(tallest);
      for (const label of labels(tallest, show)) expect(label).toMatch(/^[\d,.]+ [mhd]$/);
    }
  }
});
