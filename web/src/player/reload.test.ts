import { expect, test } from "bun:test";
import { type Failures, NO_FAILURES, onFatal, type Step } from "./reload";

/** The steps for fatal errors at each `[milliseconds, media]`, from `from`. */
function steps(errors: [number, boolean][], from: Failures = NO_FAILURES): Step["kind"][] {
  const taken: Step["kind"][] = [];
  let state = from;
  for (const [now, media] of errors) {
    const [next, step] = onFatal(state, { now, media });
    state = next;
    taken.push(step.kind);
  }
  return taken;
}

test("a media error is recovered by hls.js, and a second soon after reloads the stream", () => {
  expect(
    steps([
      [0, true],
      [5_000, true],
    ]),
  ).toEqual(["recover", "reload"]);
});

test("a network or parsing error reloads at once", () => {
  expect(onFatal(NO_FAILURES, { now: 1000, media: false })).toEqual([
    { recovered: false, reloads: [1000], last: 1000 },
    { kind: "reload", n: 1 },
  ]);
});

test("three reloads within two minutes, and the next error shows", () => {
  expect(
    steps([
      [0, true],
      [10_000, true],
      [20_000, false],
      [30_000, true],
      [40_000, false],
    ]),
  ).toEqual(["recover", "reload", "reload", "reload", "fail"]);
});

test("reloads count as the latest of them, numbered from one", () => {
  let state = NO_FAILURES;
  const numbers: number[] = [];
  for (const now of [0, 1000, 2000]) {
    const [next, step] = onFatal(state, { now, media: false });
    state = next;
    if (step.kind === "reload") numbers.push(step.n);
  }
  expect(numbers).toEqual([1, 2, 3]);
});

test("two minutes without a fatal error start over, so a later error recovers again", () => {
  expect(
    steps([
      [0, true],
      [10_000, true],
      [20_000, true],
      [30_000, true],
      [150_000, true],
      [155_000, true],
    ]),
  ).toEqual(["recover", "reload", "reload", "reload", "recover", "reload"]);
});

test("an error an hour later recovers like the first", () => {
  expect(
    steps([
      [0, false],
      [1000, false],
      [2000, false],
      [3_600_000, true],
      [3_601_000, false],
    ]),
  ).toEqual(["reload", "reload", "reload", "recover", "reload"]);
});

test("errors less than two minutes apart fail only when three reloads fall within two minutes", () => {
  expect(
    steps([
      [0, false],
      [90_000, false],
      [180_000, false],
      [270_000, false],
      [280_000, false],
      [290_000, false],
    ]),
  ).toEqual(["reload", "reload", "reload", "reload", "reload", "fail"]);
});
