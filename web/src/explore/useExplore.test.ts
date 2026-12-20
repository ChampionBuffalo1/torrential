import { expect, test } from "bun:test";
import type { ApiError, CatalogItem, CatalogPage } from "../api";
import { DEFAULT_EXPLORE, exploreKey, patchExplore } from "./query";
import {
  appendPage,
  cachedExplore,
  emptyData,
  EXPLORE_CACHE_LIMIT,
  exploreReducer,
  firstExplorePage,
  forgetExplore,
  initialExploreState,
  rememberExplore,
  shouldContinueEmpty,
  warmExplore,
} from "./useExplore";

const item = (id: string, name = id): CatalogItem => ({
  id,
  kind: "film",
  name,
  year: 2024,
  rating: 8,
  genres: ["Sci-Fi"],
});

const page = (items: CatalogItem[], next: string | null, extra: Partial<CatalogPage> = {}): CatalogPage => ({
  items,
  next_cursor: next,
  offline: false,
  stale: false,
  truncated: false,
  ...extra,
});

const failure: ApiError = { code: "fetch_failed", message: "Cinemeta did not answer", hint: null };

test("a first page fills the ready state and removes duplicates inside it", () => {
  const state = exploreReducer(initialExploreState(""), { type: "start", key: "" });
  const next = exploreReducer(state, {
    type: "ready",
    key: "",
    data: appendPage(emptyData(), page([item("tt1"), item("tt1"), item("tt2")], "c1"), null),
  });
  expect(next.status).toBe("ready");
  expect(next.items.map((entry) => entry.id)).toEqual(["tt1", "tt2"]);
  expect(next.nextCursor).toBe("c1");
  expect(next.error).toBeNull();
});

test("a later page appends without duplicates, advances the cursor, and keeps the earlier order", () => {
  const first = appendPage(emptyData(), page([item("tt1"), item("tt2")], "c1"), null);
  const next = appendPage(first, page([item("tt2"), item("tt3"), item("tt3"), item("tt4")], "c2"), "c1");
  expect(next.items.map((entry) => entry.id)).toEqual(["tt1", "tt2", "tt3", "tt4"]);
  expect(next.nextCursor).toBe("c2");
  expect(next.truncated).toBe(false);
});

test("a truncated page, a stalled cursor, or a repeated cursor ends the list", () => {
  expect(appendPage(emptyData(), page([item("tt1")], "c1", { truncated: true }), null)).toMatchObject({
    nextCursor: null,
    truncated: true,
  });
  expect(appendPage(emptyData(), page([item("tt1")], "same"), "same")).toMatchObject({
    nextCursor: null,
    truncated: true,
  });
  const first = appendPage(emptyData(), page([item("tt1")], "c1"), null);
  expect(appendPage(first, page([item("tt2")], "c1"), "c1")).toMatchObject({
    nextCursor: null,
    truncated: true,
  });
});

test("first pages for the same filter share one request and an aborting caller does not cancel the other", async () => {
  const realFetch = globalThis.fetch;
  const asked: string[] = [];
  let release = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  globalThis.fetch = (async (input: string) => {
    asked.push(input);
    await gate;
    return new Response(JSON.stringify(page([item("tt1")], null)));
  }) as unknown as typeof fetch;
  try {
    const first = new AbortController();
    const second = new AbortController();
    const filter = patchExplore(DEFAULT_EXPLORE, { type: "movies" });
    const aborted = firstExplorePage(filter, first.signal);
    const shared = firstExplorePage(filter, second.signal);
    first.abort();
    release();
    expect(await aborted.catch(() => null)).toBeNull();
    const result = await shared;
    expect(asked).toEqual(["/api/explore?type=movies"]);
    expect(result.items.map((entry) => entry.id)).toEqual(["tt1"]);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("empty pages with a cursor auto-continue until titles, the end, the cap, or the guard", () => {
  const empty = page([], "c2");
  expect(shouldContinueEmpty(empty, "c1", 0)).toBe(true);
  expect(shouldContinueEmpty(empty, "c1", 4)).toBe(false);
  expect(shouldContinueEmpty(page([item("tt1")], "c2"), "c1", 0)).toBe(false);
  expect(shouldContinueEmpty(page([], null), "c1", 0)).toBe(false);
  expect(shouldContinueEmpty(page([], "c2", { truncated: true }), "c1", 0)).toBe(false);
  expect(shouldContinueEmpty(page([], "c1"), "c1", 0)).toBe(false);
});

test("stale responses for another filter are ignored", () => {
  const ready = initialExploreState("type=movies", {
    ...emptyData(),
    items: [item("tt1")],
    nextCursor: "c1",
  });
  expect(
    exploreReducer(ready, { type: "ready", key: "type=shows", data: { ...emptyData(), items: [item("tt9")] } }),
  ).toBe(ready);
  expect(exploreReducer(ready, { type: "failed", key: "type=shows", error: failure, more: false })).toBe(ready);
  expect(exploreReducer(ready, { type: "more", key: "type=shows" })).toBe(ready);
});

test("changing filters resets to loading for the new key and leaves the old state behind", () => {
  const ready = initialExploreState("a", { ...emptyData(), items: [item("tt1")], nextCursor: "c1" });
  const reset = exploreReducer(ready, { type: "start", key: "b" });
  expect(reset).toMatchObject({ key: "b", status: "loading", items: [], nextCursor: null, error: null });
  expect(exploreReducer(reset, { type: "ready", key: "a", data: { ...emptyData(), items: [item("tt1")] } })).toBe(
    reset,
  );
});

test("retrying a failed list starts it again and clears the error", () => {
  const failed = exploreReducer(initialExploreState("x"), { type: "failed", key: "x", error: failure, more: false });
  expect(failed).toMatchObject({ status: "failed", error: failure });
  const retried = exploreReducer(failed, { type: "start", key: "x" });
  expect(retried).toMatchObject({ status: "loading", error: null, items: [] });
  const recovered = exploreReducer(retried, {
    type: "ready",
    key: "x",
    data: appendPage(emptyData(), page([item("tt1")], null), null),
  });
  expect(recovered).toMatchObject({ status: "ready", error: null });
  expect(recovered.items.map((entry) => entry.id)).toEqual(["tt1"]);
});

test("loading more keeps existing titles when it fails, and retrying clears the inline error", () => {
  const ready = initialExploreState("y", { ...emptyData(), items: [item("tt1")], nextCursor: "c1" });
  const loading = exploreReducer(ready, { type: "more", key: "y" });
  expect(loading.loadingMore).toBe(true);
  const failed = exploreReducer(loading, { type: "failed", key: "y", error: failure, more: true });
  expect(failed).toMatchObject({
    status: "ready",
    loadingMore: false,
    moreError: failure,
    nextCursor: "c1",
  });
  expect(failed.items.map((entry) => entry.id)).toEqual(["tt1"]);
  expect(exploreReducer(failed, { type: "more", key: "y" })).toMatchObject({ loadingMore: true, moreError: null });
  expect(exploreReducer(ready, { type: "more", key: "y" }).loadingMore).toBe(true);
  const ended = initialExploreState("z", { ...emptyData(), items: [item("tt1")] });
  expect(exploreReducer(ended, { type: "more", key: "z" })).toBe(ended);
});

test("a cached list comes back ready with its rows and cursor, and the cache stays bounded", () => {
  const key = "explore-test-cache-hit";
  const loaded = appendPage(emptyData(), page([item("tt1")], "c1"), null);
  rememberExplore(key, loaded);
  expect(initialExploreState(key, cachedExplore(key))).toMatchObject({
    status: "ready",
    items: loaded.items,
    nextCursor: "c1",
  });
  expect(cachedExplore("explore-test-missing")).toBeNull();

  const oldest = "explore-test-cache-0";
  for (let at = 0; at <= EXPLORE_CACHE_LIMIT; at += 1) {
    rememberExplore(`explore-test-cache-${at}`, { ...emptyData(), items: [item(`tt${at}`)] });
  }
  expect(cachedExplore(oldest)).toBeNull();
  expect(cachedExplore(`explore-test-cache-${EXPLORE_CACHE_LIMIT}`)).not.toBeNull();
  forgetExplore(`explore-test-cache-${EXPLORE_CACHE_LIMIT}`);
  expect(cachedExplore(`explore-test-cache-${EXPLORE_CACHE_LIMIT}`)).toBeNull();
});

test("warming a genre page seeds the cache, except an empty first page that still has a cursor", () => {
  const filter = patchExplore(DEFAULT_EXPLORE, { type: "movies", genre: "Action" });
  const key = exploreKey(filter);
  warmExplore(filter, page([item("tt1")], "c1"));
  expect(cachedExplore(key)?.items.map((entry) => entry.id)).toEqual(["tt1"]);
  expect(cachedExplore(key)?.nextCursor).toBe("c1");

  const emptyFilter = patchExplore(DEFAULT_EXPLORE, { type: "movies", genre: "Western" });
  warmExplore(emptyFilter, page([], "c1"));
  expect(cachedExplore(exploreKey(emptyFilter))).toBeNull();
  warmExplore(emptyFilter, page([], null));
  expect(cachedExplore(exploreKey(emptyFilter))).toMatchObject({ items: [], nextCursor: null });
});
