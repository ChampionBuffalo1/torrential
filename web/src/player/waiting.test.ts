import { expect, test } from "bun:test";
import { readOr, readWhileSending } from "./waiting";

const OTHER = { id: "other" };
const LIMITS = { read: 20, replaced: 200, tries: 300, silent: 150, look: 5 };
const after = <T>(ms: number, value: T) => new Promise<T>((resolve) => setTimeout(() => resolve(value), ms));
const clock = () => {
  const start = performance.now();
  return () => performance.now() - start;
};
const signal = () => new AbortController().signal;

test("a source that still sends data is never replaced, however long it takes to read", async () => {
  let looked = false;
  const another = async () => ((looked = true), OTHER);
  expect(await readOr(after(260, "first"), () => false, another, signal(), clock(), LIMITS)).toEqual({
    media: "first",
  });
  expect(looked).toBe(false);
});

test("the first source plays on when there is no other, or when it is ready before the other", async () => {
  const silent = () => true;
  const none = () => after(10, null);
  expect(await readOr(after(80, "first"), silent, none, signal(), clock(), LIMITS)).toEqual({ media: "first" });
  const broken = () => Promise.reject(new Error("no engine"));
  expect(await readOr(after(80, "first"), silent, broken, signal(), clock(), LIMITS)).toEqual({ media: "first" });
  let given: AbortSignal | null = null;
  const slow = (stop: AbortSignal) => ((given = stop), after(200, OTHER));
  expect(await readOr(after(60, "first"), silent, slow, signal(), clock(), LIMITS)).toEqual({ media: "first" });
  expect(given!.aborted).toBe(true);
});

test("another source plays when the first is silent, or fails while the other is looked for", async () => {
  const another = () => after(40, OTHER);
  expect(await readOr(after(500, "first"), () => true, another, signal(), clock(), LIMITS)).toEqual({
    another: OTHER,
  });
  const fails = after(30, null).then(() => Promise.reject(new Error("cannot read it")));
  expect(await readOr(fails, () => true, another, signal(), clock(), LIMITS)).toEqual({ another: OTHER });
});

test("the look for another source ends in time, and the first goes on", async () => {
  const endless = (stop: AbortSignal) =>
    new Promise<string>((_, reject) => stop.addEventListener("abort", () => reject(new Error("stopped"))));
  const asked = clock();
  expect(await readOr(after(400, "first"), () => true, endless, signal(), asked, LIMITS)).toEqual({ media: "first" });
});

test("a source with no other to turn to fails once it is silent for long, and not while it sends", async () => {
  const forever = new Promise<string>(() => {});
  await expect(readWhileSending(forever, () => true, LIMITS)).rejects.toThrow("stopped sending");
  expect(await readWhileSending(after(250, "first"), () => false, LIMITS)).toEqual({ media: "first" });
});
