import { afterEach, expect, setSystemTime, test } from "bun:test";
import { signInPath, watchTime } from "./api";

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
