import { expect, test } from "bun:test";
import { INDEX_LIMIT_MS, type Recovery, type RecoveryEvent, recover, WATCHING } from "./recovery";

const NO_SOURCE = { code: "no_source", message: "no other source of The Simpsons S03E05 plays" };

/** The player waiting at 312.5 s with nothing buffered and no bytes arriving, unless `seen` says otherwise. */
function sample(now: number, seen: Partial<Extract<RecoveryEvent, { type: "sample" }>> = {}): RecoveryEvent {
  return { type: "sample", now, time: 312.5, waiting: true, ahead: 0.2, receiving: false, failed: false, ...seen };
}

function run(events: RecoveryEvent[], from: Recovery = WATCHING): Recovery[] {
  const states: Recovery[] = [];
  let state = from;
  for (const event of events) {
    state = recover(state, event);
    states.push(state);
  }
  return states;
}

test("a source that sends nothing for a minute while the video waits is replaced at the playhead", () => {
  expect(
    run([
      sample(0, { waiting: false, ahead: 30 }),
      sample(1000),
      sample(12_000),
      sample(60_999),
      sample(61_000, { time: 313 }),
    ]),
  ).toEqual([
    { kind: "watching" },
    { kind: "suspect", since: 1000 },
    { kind: "suspect", since: 1000 },
    { kind: "suspect", since: 1000 },
    { kind: "switching", at: 313, stalled: true },
  ]);
});

test("freezes within three minutes of each other add up", () => {
  const plays = { waiting: false, ahead: 5 };
  const last = (events: RecoveryEvent[]) => run(events).at(-1);
  const froze = [sample(0), sample(25_000, plays), sample(100_000), sample(125_000, { receiving: true })];
  expect(last(froze)).toEqual({ kind: "watching", froze: { for: 50_000, until: 125_000 } });
  expect(last([...froze, sample(200_000), sample(209_999)])).toEqual({ kind: "suspect", since: 150_000 });
  expect(last([...froze, sample(200_000), sample(210_000)])).toEqual({ kind: "switching", at: 312.5, stalled: true });
  expect(last([...froze, sample(305_000)])).toEqual({ kind: "suspect", since: 305_000 });
});

test("a video that plays, is paused, or has a second buffered is not suspected", () => {
  expect(
    run([sample(0, { waiting: false }), sample(1000, { ahead: 1 }), sample(2000, { waiting: false, ahead: 0 })]),
  ).toEqual([{ kind: "watching" }, { kind: "watching" }, { kind: "watching" }]);
});

test("a download that fails is replaced at once, buffered or not", () => {
  expect(run([sample(0, { failed: true, waiting: false, ahead: 20, time: 90 })])).toEqual([
    { kind: "switching", at: 90, stalled: false },
  ]);
  expect(run([sample(0), sample(3000, { failed: true })])).toEqual([
    { kind: "suspect", since: 0 },
    { kind: "switching", at: 312.5, stalled: false },
  ]);
});

test("a source that stalled and then fails gives way to any other", () => {
  const failed: Recovery = { kind: "switching", at: 312.5, stalled: false };
  expect(run([sample(1000, { failed: true })], { ...failed, stalled: true })).toEqual([failed]);
  expect(run([sample(1000, { failed: true })], { kind: "exhausted", error: NO_SOURCE, stalled: true })).toEqual([
    failed,
  ]);
  expect(run([sample(1000, { failed: true })], { kind: "exhausted", error: NO_SOURCE, stalled: false })).toEqual([
    { kind: "exhausted", error: NO_SOURCE, stalled: false },
  ]);
});

test("the engine's answer ends a switch", () => {
  const switching: Recovery = { kind: "switching", at: 312.5, stalled: true };
  expect(run([sample(60_000), { type: "playing" }], switching)).toEqual([switching, { kind: "watching" }]);
  expect(run([{ type: "failed", error: NO_SOURCE }], switching)).toEqual([
    { kind: "exhausted", error: NO_SOURCE, stalled: true },
  ]);
});

test("a source that plays on again ends the search for another", () => {
  const switching: Recovery = { kind: "switching", at: 312.5, stalled: true };
  expect(run([sample(1000), sample(2000, { waiting: false, ahead: 4 })], switching)).toEqual([
    switching,
    { kind: "watching" },
  ]);
});

test("with no other source, the player keeps waiting on this one until Retry, which looks at once", () => {
  const exhausted: Recovery = { kind: "exhausted", error: NO_SOURCE, stalled: true };
  expect(run([sample(1000), sample(90_000), { type: "retry", now: 91_000 }, sample(92_000)], exhausted)).toEqual([
    exhausted,
    exhausted,
    { kind: "suspect", since: 31_000 },
    { kind: "switching", at: 312.5, stalled: true },
  ]);
});

test("a source that comes back by itself ends the wait", () => {
  expect(run([sample(1000, { receiving: true })], { kind: "exhausted", error: NO_SOURCE, stalled: true })).toEqual([
    { kind: "watching" },
  ]);
});

test("answers and Retry outside their state change nothing", () => {
  expect(run([{ type: "playing" }, { type: "failed", error: NO_SOURCE }, { type: "retry", now: 0 }])).toEqual([
    { kind: "watching" },
    { kind: "watching" },
    { kind: "watching" },
  ]);
});

test("a source whose index never comes gives way to another, and is waited on when no other plays", () => {
  const late = (now: number, indexLate: number) => sample(now, { receiving: true, indexLate });
  const switching: Recovery = { kind: "switching", at: 312.5, stalled: false, index: true };
  const exhausted: Recovery = { kind: "exhausted", error: NO_SOURCE, stalled: false };
  expect(
    run([
      late(0, INDEX_LIMIT_MS - 1),
      late(1000, INDEX_LIMIT_MS),
      { type: "failed", error: NO_SOURCE },
      late(2000, INDEX_LIMIT_MS + 1000),
      late(3000, 0),
    ]),
  ).toEqual([WATCHING, switching, exhausted, exhausted, WATCHING]);
  expect(run([{ type: "retry", now: 0 }, late(1000, INDEX_LIMIT_MS)], exhausted).at(-1)).toEqual(switching);
});
