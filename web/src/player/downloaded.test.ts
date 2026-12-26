import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import { BACKOFF_MS, INDEX_LATE_MS, watchIndex, watchPieces } from "./downloaded";

const realFetch = globalThis.fetch;
let asked: number;
let answer: () => Response;
let page: EventTarget & { hidden: boolean };

const ok = () => new Response(JSON.stringify({ pieces: "8", verified: 1 }));
const failing = (status: number) => () =>
  new Response(JSON.stringify({ error: { code: "not_found", message: "no" } }), { status });

/** Lets the fetch of a poll that is due answer. */
async function tick(ms: number): Promise<void> {
  jest.advanceTimersByTime(ms);
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

beforeEach(() => {
  jest.useFakeTimers();
  asked = 0;
  answer = ok;
  page = Object.assign(new EventTarget(), { hidden: false });
  (globalThis as { document?: unknown }).document = page;
  globalThis.fetch = (async () => {
    asked += 1;
    return answer();
  }) as unknown as typeof fetch;
});

afterEach(() => {
  jest.useRealTimers();
  globalThis.fetch = realFetch;
  delete (globalThis as { document?: unknown }).document;
});

test("the poll asks once a second", async () => {
  const stop = watchPieces("a", 0, () => {});
  await tick(0);
  await tick(1000);
  await tick(1000);
  expect(asked).toBe(3);
  stop();
});

test("a 404 stops the poll", async () => {
  answer = failing(404);
  const heard: unknown[] = [];
  const stop = watchPieces("b", 0, (own) => heard.push(own));
  await tick(0);
  await tick(60_000);
  expect(asked).toBe(1);
  expect(heard.at(-1)).toBeNull();
  stop();
});

test("other failures wait longer each time, up to the most, and an answer goes back to once a second", async () => {
  answer = failing(500);
  const stop = watchPieces("c", 0, () => {});
  await tick(0);
  for (const wait of [2000, 4000, 8000, 16_000, BACKOFF_MS, BACKOFF_MS]) {
    await tick(wait - 1);
    const before = asked;
    await tick(1);
    expect(asked).toBe(before + 1);
  }
  answer = ok;
  await tick(BACKOFF_MS);
  const before = asked;
  await tick(1000);
  expect(asked).toBe(before + 1);
  stop();
});

test("a hidden page is not asked about until it shows again", async () => {
  const stop = watchPieces("d", 0, () => {});
  await tick(0);
  page.hidden = true;
  await tick(1000);
  await tick(60_000);
  expect(asked).toBe(2);
  page.hidden = false;
  page.dispatchEvent(new Event("visibilitychange"));
  await tick(1000);
  expect(asked).toBe(3);
  stop();
});

test("the index is late only while the file's start is here and its end is not", async () => {
  const pieces = (map: string) => () => new Response(JSON.stringify({ pieces: map, verified: 1 }));
  let late = false;
  const stop = watchIndex("late", 0, (since) => (late = since !== null));
  const after = async (map: string) => {
    answer = pieces(map);
    for (let ms = 0; ms <= INDEX_LATE_MS + 1000; ms += 1000) await tick(1000);
    return late;
  };
  expect(await after("4000")).toBe(false);
  expect(await after("8000")).toBe(true);
  expect(await after("8008")).toBe(false);
  stop();
});
