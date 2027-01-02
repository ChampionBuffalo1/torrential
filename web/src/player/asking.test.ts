import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import type { SubtitleSync } from "../wire";
import { Asking, type Listener, type Subject } from "./asking";

const realFetch = globalThis.fetch;
let urls: string[];
let answer: () => Response | Promise<Response>;
let page: EventTarget & { hidden: boolean };

const WHOLE = Array.from({ length: 64 }, () => 1);

function json(extra: Record<string, unknown> = {}): Response {
  return new Response(
    JSON.stringify({
      state: "synced",
      parts: [],
      heard_from: 0,
      heard_to: 700,
      more: false,
      drifts: false,
      ...extra,
    }),
  );
}

/** Lets the fetch of a request that is due answer. */
async function tick(ms: number): Promise<void> {
  jest.advanceTimersByTime(ms);
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

function make(options: { paused?: boolean; synced?: boolean; downloaded?: number[] } = {}) {
  const element = Object.assign(new EventTarget(), {
    currentTime: 100,
    paused: options.paused ?? false,
  }) as unknown as HTMLVideoElement;
  const synced = options.synced ?? true;
  const heard: Array<{ answer: SubtitleSync; at: number }> = [];
  const failures: boolean[] = [];
  const listener: Listener = {
    synced: () => synced,
    heard: (reply, at) => {
      heard.push({ answer: reply, at });
    },
    failed: (again) => void failures.push(again),
  };
  const subject: Subject = { id: "v", file: 0, source: { track: 1 }, audio: null };
  const room = { downloaded: options.downloaded ?? WHOLE, duration: 3600 };
  const asking = new Asking(element, subject, listener, room);
  return {
    element,
    heard,
    failures,
    asking,
    room,
  };
}

beforeEach(() => {
  jest.useFakeTimers();
  urls = [];
  answer = () => json();
  page = Object.assign(new EventTarget(), { hidden: false });
  (globalThis as { document?: unknown }).document = page;
  globalThis.fetch = ((input: RequestInfo | URL) => {
    urls.push(String(input));
    return answer();
  }) as unknown as typeof fetch;
});

afterEach(() => {
  jest.useRealTimers();
  globalThis.fetch = realFetch;
  delete (globalThis as { document?: unknown }).document;
});

test("nothing new means no request", async () => {
  const { element, asking, room } = make();
  await tick(0);
  expect(urls.length).toBe(1);
  for (let i = 0; i < 100; i++) element.dispatchEvent(new Event("timeupdate"));
  asking.arrived({ ...room, downloaded: [...room.downloaded] });
  await tick(600_000);
  expect(urls.length).toBe(1);
  asking.stop();
});

test("with more it asks again at once, one request at a time, also while paused", async () => {
  let resolveSecond: ((response: Response) => void) | undefined;
  let calls = 0;
  answer = () => {
    calls += 1;
    if (calls === 1) return json({ more: true });
    return new Promise<Response>((resolve) => {
      resolveSecond = resolve;
    });
  };
  const { element, asking } = make({ paused: true });
  await tick(0);
  expect(urls.length).toBe(2);
  element.dispatchEvent(new Event("timeupdate"));
  await tick(0);
  expect(urls.length).toBe(2);
  resolveSecond!(json({ more: false }));
  await tick(0);
  await tick(0);
  expect(urls.length).toBe(2);
  asking.stop();
});

test("a jump waits a second after the last seeking and ignores the running request's late answer", async () => {
  let resolveFirst: ((response: Response) => void) | undefined;
  let calls = 0;
  answer = () => {
    calls += 1;
    if (calls === 1)
      return new Promise<Response>((resolve) => {
        resolveFirst = resolve;
      });
    return json();
  };
  const { element, heard, asking } = make();
  await tick(0);
  expect(urls.length).toBe(1);
  element.dispatchEvent(new Event("seeking"));
  await tick(500);
  element.dispatchEvent(new Event("seeking"));
  await tick(999);
  expect(urls.length).toBe(1);
  await tick(1);
  expect(urls.length).toBe(2);
  await tick(0);
  expect(heard.length).toBe(1);
  resolveFirst!(json());
  await tick(0);
  await tick(0);
  expect(heard.length).toBe(1);
  asking.stop();
});

test("errors wait 15, 30, 60, 120, 120 seconds and timeupdate does not hurry them", async () => {
  answer = () => new Response(JSON.stringify({ error: { code: "internal", message: "no" } }), { status: 500 });
  const { element, asking, failures } = make();
  await tick(0);
  expect(urls.length).toBe(1);
  expect(failures).toEqual([true]);
  for (const wait of [15_000, 30_000, 60_000, 120_000, 120_000]) {
    const before = urls.length;
    await tick(wait - 1);
    element.dispatchEvent(new Event("timeupdate"));
    expect(urls.length).toBe(before);
    await tick(1);
    expect(urls.length).toBe(before + 1);
  }
  asking.stop();
});

test("a hidden page is not asked about until it shows", async () => {
  page.hidden = true;
  const { asking } = make();
  await tick(60_000);
  expect(urls.length).toBe(0);
  page.hidden = false;
  page.dispatchEvent(new Event("visibilitychange"));
  await tick(0);
  expect(urls.length).toBe(1);
  asking.stop();
});

test("after stop a late answer is not heard and nothing is asked", async () => {
  let resolveFirst: ((response: Response) => void) | undefined;
  answer = () =>
    new Promise<Response>((resolve) => {
      resolveFirst = resolve;
    });
  const { element, heard, asking } = make();
  await tick(0);
  expect(urls.length).toBe(1);
  asking.stop();
  resolveFirst!(json());
  await tick(0);
  await tick(0);
  expect(heard.length).toBe(0);
  element.dispatchEvent(new Event("timeupdate"));
  element.dispatchEvent(new Event("play"));
  element.dispatchEvent(new Event("seeking"));
  page.hidden = false;
  page.dispatchEvent(new Event("visibilitychange"));
  await tick(600_000);
  expect(urls.length).toBe(1);
});

test("neither unreadable nor a 404 not_found is asked about again", async () => {
  answer = () => json({ state: "unreadable", more: true });
  const first = make();
  await tick(0);
  for (let i = 0; i < 10; i++) first.element.dispatchEvent(new Event("timeupdate"));
  first.element.dispatchEvent(new Event("seeking"));
  await tick(600_000);
  expect(urls.length).toBe(1);
  first.asking.stop();

  urls.length = 0;
  answer = () => new Response(JSON.stringify({ error: { code: "not_found", message: "no" } }), { status: 404 });
  const second = make();
  await tick(0);
  for (let i = 0; i < 10; i++) second.element.dispatchEvent(new Event("timeupdate"));
  second.element.dispatchEvent(new Event("seeking"));
  await tick(600_000);
  expect(urls.length).toBe(1);
  expect(second.failures).toEqual([false]);
  second.asking.stop();
});

test("once enough has downloaded to tell a drift, it asks again, once and also while paused", async () => {
  answer = () => json({ drifts: null });
  // The viewer is at 100 s, and each of the 64 runs is 56 s long.
  const runs = (count: number) => WHOLE.map((_, i) => (i < count ? 1 : 0));
  const { asking, room } = make({ paused: true, downloaded: runs(5) });
  await tick(0);
  for (const [count, asked] of [
    [7, 1],
    [8, 2],
    [64, 2],
  ] as const) {
    asking.arrived({ ...room, downloaded: runs(count) });
    await tick(0);
    expect(urls.length).toBe(asked);
  }
  asking.stop();
});
