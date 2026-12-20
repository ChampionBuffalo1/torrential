import { afterEach, expect, setSystemTime, test } from "bun:test";
import {
  asApiError,
  ENGINE_UNREACHABLE,
  EngineError,
  explore,
  exploreOptions,
  signInPath,
  titlesBy,
  trending,
  watchTime,
} from "./api";
import { DEFAULT_EXPLORE, type ExploreFilter } from "./explore/query";

test("signing in comes back to the page and query that were asked for", () => {
  expect(signInPath("/title/tt0903747?season=3&sources=tt0903747:3:5")).toBe(
    "/login?next=%2Ftitle%2Ftt0903747%3Fseason%3D3%26sources%3Dtt0903747%3A3%3A5",
  );
  expect(new URL(signInPath("/watch/a%20b?file=2"), "http://x").searchParams.get("next")).toBe("/watch/a%20b?file=2");
});

const realFetch = globalThis.fetch;
const realZone = process.env.TZ;
afterEach(() => {
  globalThis.fetch = realFetch;
  if (realZone === undefined) delete process.env.TZ;
  else process.env.TZ = realZone;
  setSystemTime();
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

test("watch time asks for the person picked, and this browser's minutes east of UTC on the day", async () => {
  process.env.TZ = "America/New_York";
  setSystemTime(new Date("2026-12-08T20:00:00Z"));
  const ava = await asked("90d", "Ava Lee");
  expect([ava.get("range"), ava.get("person"), ava.get("offset")]).toEqual(["90d", "Ava Lee", "-300"]);
  setSystemTime(new Date("2026-07-08T20:00:00Z"));
  const everyone = await asked("7d", null);
  expect([everyone.has("person"), everyone.get("offset")]).toEqual([false, "-240"]);
});

const filter = (change: Partial<ExploreFilter> = {}): ExploreFilter => ({ ...DEFAULT_EXPLORE, ...change });

const emptyPage = { items: [], next_cursor: null, offline: false, stale: false, truncated: false };

function answering(body: unknown, status = 200): void {
  globalThis.fetch = (async () => new Response(JSON.stringify(body), { status })) as unknown as typeof fetch;
}

test("explore asks for the filter's non-default values and appends the cursor", async () => {
  const asked: string[] = [];
  globalThis.fetch = (async (input: string) => {
    asked.push(input);
    return new Response(JSON.stringify(emptyPage));
  }) as unknown as typeof fetch;
  await explore(filter({ type: "movies", genre: "Sci-Fi", year: 2024, rating: 7, sort: "featured" }), "abc+/=");
  await explore(DEFAULT_EXPLORE);
  expect(asked).toEqual([
    "/api/explore?type=movies&genre=Sci-Fi&year=2024&rating=7&sort=featured&cursor=abc%2B%2F%3D",
    "/api/explore",
  ]);
});

test("options and trending hit their routes and answer with the engine's JSON", async () => {
  const options = { online: true, genres: ["Action"], years: [2026, 1920], current_year: 2026 };
  const home = { movies: [], shows: [], offline: false, stale: false };
  const asked: string[] = [];
  globalThis.fetch = (async (input: string) => {
    asked.push(input);
    return new Response(JSON.stringify(input.endsWith("/options") ? options : home));
  }) as unknown as typeof fetch;
  expect(await exploreOptions()).toEqual(options);
  expect(await trending()).toEqual(home);
  expect(asked).toEqual(["/api/explore/options", "/api/home/trending"]);
});

test("titles by a creator asks /api/titles/by with the name and the title to leave out", async () => {
  const found = { titles: [{ id: "tt3006802", kind: "series" as const, name: "Outlander", year: 2014, rating: 8.3 }] };
  let asked = "";
  globalThis.fetch = (async (input: string) => {
    asked = input;
    return new Response(JSON.stringify(found));
  }) as unknown as typeof fetch;
  expect(await titlesBy("Ronald D. Moore", "tt32140872")).toEqual(found);
  const url = new URL(asked, "http://engine");
  expect(url.pathname).toBe("/api/titles/by");
  expect(Object.fromEntries(url.searchParams)).toEqual({ name: "Ronald D. Moore", not: "tt32140872" });
});

test("a refused explore request throws the engine's error and a network failure maps to unreachable", async () => {
  const failure = { code: "usage" as const, message: "Unknown genre", hint: "Use one of the genres." };
  answering({ error: failure }, 400);
  let caught: unknown;
  try {
    await explore(DEFAULT_EXPLORE);
  } catch (thrown) {
    caught = thrown;
  }
  expect(caught).toBeInstanceOf(EngineError);
  const engine = caught as EngineError;
  expect([engine.status, engine.error]).toEqual([400, failure]);
  expect(asApiError(caught)).toEqual(failure);

  globalThis.fetch = (async () => {
    throw new TypeError("fetch failed");
  }) as unknown as typeof fetch;
  let offline: unknown;
  try {
    await trending();
  } catch (thrown) {
    offline = thrown;
  }
  expect(asApiError(offline)).toMatchObject({ code: ENGINE_UNREACHABLE });
});
