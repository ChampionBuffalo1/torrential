import { expect, test } from "bun:test";
import { handShift, OWN, syncNote, timingAt, written, type Part } from "./autosync";

const a: Part = { from: 10, to: 20, shift: 1, speed: 1 };
const b: Part = { from: 40, to: 50, shift: 2, speed: 1 };
const c: Part = { from: 80, to: 90, shift: 3, speed: 1 };

test("The part that applies is the last one that started, or the first before any starts", () => {
  const parts = [a, b, c];
  expect(timingAt(parts, 5)).toBe(a);
  expect(timingAt(parts, 15)).toBe(a);
  expect(timingAt(parts, 30)).toBe(a);
  expect(timingAt(parts, 45)).toBe(b);
  expect(timingAt(parts, 100)).toBe(c);
  expect(timingAt([], 15)).toEqual(OWN);
});

test("A large hand shift counts on the timing it was made on, and not once the timing is corrected", () => {
  const hand = { shift: 1.5, on: OWN };
  expect(handShift(hand, OWN, 100)).toBe(1.5);
  expect(handShift(hand, { shift: 1.4, speed: 1 }, 100)).toBe(0);
  const at = 100;
  expect(written(at, OWN, 1.5)).toBe(at - 1.5);
});

test("A hand shift counts within 0.3 s of where it was made, and not further", () => {
  const on = { shift: -2.2, speed: 1 };
  const hand = { shift: 0.5, on };
  expect(handShift(hand, on, 100)).toBe(0.5);
  expect(handShift(hand, { shift: 5, speed: 1 }, 100)).toBe(0);
  expect(handShift(hand, on, 100)).toBe(0.5);
  expect(handShift(hand, { shift: -2.5, speed: 1 }, 100)).toBe(0.5);
});

test("A small hand shift counts on any timing up to 0.2 s", () => {
  const far = { shift: 99, speed: 2 };
  expect(handShift({ shift: 0.1 + 0.1, on: OWN }, far, 100)).toBe(0.1 + 0.1);
  expect(handShift({ shift: 0.1 + 0.1 + 0.1, on: OWN }, far, 100)).toBe(0);
});

test("The 0.3 s limit scales with the playback speed of the timing it was made on", () => {
  const on = { shift: 0, speed: 25 / 23.976 };
  const hand = { shift: 0.5, on };
  const now = { shift: 0, speed: 1 };
  expect(handShift(hand, now, 5)).toBe(0.5);
  expect(handShift(hand, now, 3000)).toBe(0);
});

test("A first timing always says Synced, however small the move", () => {
  const before = OWN;
  const base = { before, at: 100, first: true, jumped: false, handBefore: 0, handNow: 0 };
  const synced = { detail: null };
  expect(syncNote({ ...base, now: { shift: 0.2, speed: 1 } })).toEqual(synced);
  expect(syncNote({ ...base, now: { shift: -0.2, speed: 1 } })).toEqual(synced);
  expect(syncNote({ ...base, now: { shift: 0.4, speed: 1 } })).toEqual(synced);
  expect(syncNote({ ...base, now: { shift: -0.4, speed: 1 } })).toEqual(synced);
});

test("A later timing change needs 1 s to speak, and says how the lines now stand", () => {
  const base = { at: 100, first: false, jumped: false, handBefore: 0, handNow: 0 };
  expect(syncNote({ ...base, before: { shift: 0, speed: 1 }, now: { shift: 0.5, speed: 1 } })).toBeNull();
  expect(syncNote({ ...base, before: { shift: 0, speed: 1 }, now: { shift: 2.1, speed: 1 } })).toEqual({
    detail: "Now 2.1 s later",
  });
  expect(syncNote({ ...base, before: { shift: 0, speed: 1 }, now: { shift: -2.1, speed: 1 } })).toEqual({
    detail: "Now 2.1 s earlier",
  });
  expect(syncNote({ ...base, before: { shift: -2, speed: 1 }, now: { shift: 0, speed: 1 } })).toEqual({
    detail: "Now as written",
  });
});

test("A later change on a seek says nothing", () => {
  const note = syncNote({
    before: { shift: 0, speed: 1 },
    now: { shift: 2, speed: 1 },
    at: 100,
    first: false,
    jumped: true,
    handBefore: 0,
    handNow: 0,
  });
  expect(note).toBeNull();
});

test("A hand shift that stops counting always speaks, and wins over the later detail", () => {
  const stopped = { detail: "Your shift by hand no longer applies" };
  expect(
    syncNote({
      before: { shift: 0, speed: 1 },
      now: { shift: 0.1, speed: 1 },
      at: 100,
      first: false,
      jumped: true,
      handBefore: 0.5,
      handNow: 0,
    }),
  ).toEqual(stopped);
  expect(
    syncNote({
      before: { shift: 0, speed: 1 },
      now: { shift: 2.1, speed: 1 },
      at: 100,
      first: false,
      jumped: false,
      handBefore: 0.5,
      handNow: 0,
    }),
  ).toEqual(stopped);
});
