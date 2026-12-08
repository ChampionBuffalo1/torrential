import { afterEach, expect, test } from "bun:test";
import { watchTime } from "../../api";
import { busiestText, kindShares, nothingWatched, titleMeta } from "./watching.parts";

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

/** The query of the one request `watchTime` sends. */
async function asked(...args: Parameters<typeof watchTime>): Promise<URLSearchParams> {
  let url = "";
  globalThis.fetch = (async (input: string) => {
    url = input;
    return new Response(JSON.stringify({ tracking: "off" }));
  }) as typeof fetch;
  await watchTime(...args);
  return new URL(url, "http://engine").searchParams;
}

test("the person picked reaches the request, and everyone sends none", async () => {
  const ava = await asked("90d", "Ava Lee");
  expect([ava.get("range"), ava.get("person")]).toEqual(["90d", "Ava Lee"]);
  expect(ava.get("offset")).toBe(String(-new Date().getTimezoneOffset()));
  expect((await asked("7d", null)).has("person")).toBe(false);
});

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
