import { expect, test } from "bun:test";
import { OWN } from "../lib/storage";
import type { SubtitlePart } from "../wire";
import { follow, handShift, onDisk, partAt, worthAsking, written, type Asked, type Place } from "./syncing";

const a: SubtitlePart = { from: 100, to: 200, shift: 1, speed: 1 };
const b: SubtitlePart = { from: 300, to: 400, shift: 2, speed: 1 };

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

test("A part gives its timing at its edges and nearby, never far outside", () => {
  const parts = [a, b];
  expect(partAt(parts, 100)).toEqual({ shift: 1, speed: 1 });
  expect(partAt(parts, 200)).toEqual({ shift: 1, speed: 1 });
  expect(partAt(parts, 220)).toEqual({ shift: 1, speed: 1 });
  expect(partAt(parts, 230)).toEqual({ shift: 1, speed: 1 });
  expect(partAt(parts, 231)).toBeNull();
  expect(partAt(parts, 239)).toBeNull();
  expect(partAt(parts, 240)).toEqual({ shift: 2, speed: 1 });
  expect(partAt(parts, 40)).toEqual({ shift: 1, speed: 1 });
  expect(partAt(parts, 39)).toBeNull();
  expect(partAt(parts, 430)).toEqual({ shift: 2, speed: 1 });
  expect(partAt(parts, 431)).toBeNull();
});

test("A next part wins over one that just ended", () => {
  const c: SubtitlePart = { from: 240, to: 300, shift: 3, speed: 1 };
  expect(partAt([a, c], 210)?.shift).toBe(3);
});

test("A fresh sync replaces a large shift by hand but keeps a small one", () => {
  const parts = [a];
  expect(follow({ shift: 1.5, on: OWN }, parts, 150, false)).toEqual({
    shift: 0,
    on: { shift: 1, speed: 1 },
  });
  expect(follow({ shift: 0.2, on: OWN }, parts, 150, false)).toEqual({
    shift: 0.2,
    on: { shift: 1, speed: 1 },
  });
});

test("With no part near, follow keeps the same saved object", () => {
  const saved = { shift: 0.5, on: OWN };
  expect(follow(saved, [a], 500, true)).toBe(saved);
  expect(follow(null, [a], 500, true)).toBeNull();
});

test("A drift of 0.3 s keeps the saved object, and 0.4 s moves", () => {
  const saved = { shift: 0, on: OWN };
  const near = { from: 0, to: 400, shift: 0.3, speed: 1 };
  expect(follow(saved, [near], 100, true)).toBe(saved);
  const far = { from: 0, to: 400, shift: 0.4, speed: 1 };
  const moved = follow(saved, [far], 100, true);
  expect(moved).not.toBe(saved);
  expect(moved).toEqual({ shift: 0, on: { shift: 0.4, speed: 1 } });
});

test("A fix by hand followed by the same drift is not corrected twice", () => {
  const saved = { shift: 2, on: { shift: 0, speed: 1 } };
  const part = { from: 0, to: 400, shift: 2, speed: 1 };
  expect(follow(saved, [part], 100, true)).toEqual({ shift: 0, on: { shift: 2, speed: 1 } });
});

test("Nothing new does not ask, synced or not", () => {
  const last: Asked = { at: 100, near: 100, full: false, ahead: 0, synced: true, more: false, heardTo: 100 };
  const now: Place = { at: 100, near: 100, full: false, ahead: 0, duration: 400, synced: true, paused: false };
  expect(worthAsking(last, now)).toBe(false);
  const unsynced: Asked = { ...last, synced: false };
  expect(worthAsking(unsynced, { ...now, synced: false })).toBe(false);
  expect(worthAsking(null, now)).toBe(true);
});

test("Not synced, it asks again after 30 s more of video or a minute further on", () => {
  const last: Asked = { at: 100, near: 100, full: false, ahead: 0, synced: false, more: false, heardTo: 0 };
  const now: Place = { at: 100, near: 100, full: false, ahead: 0, duration: 400, synced: false, paused: false };
  expect(worthAsking(last, { ...now, near: 129.9 })).toBe(false);
  expect(worthAsking(last, { ...now, near: 130 })).toBe(true);
  expect(worthAsking(last, { ...now, at: 159.9 })).toBe(false);
  expect(worthAsking(last, { ...now, at: 160 })).toBe(true);
});

test("Not synced and paused, it asks when more sound arrives, down to the last of it", () => {
  const last: Asked = { at: 100, near: 100, full: false, ahead: 0, synced: false, more: false, heardTo: 0 };
  const now: Place = { at: 100, near: 110, full: false, ahead: 0, duration: 400, synced: false, paused: true };
  expect(worthAsking(last, now)).toBe(false);
  expect(worthAsking(last, { ...now, near: 130 })).toBe(true);
  expect(worthAsking(last, { ...now, full: true })).toBe(true);
  expect(worthAsking({ ...last, full: true }, { ...now, full: true })).toBe(false);
});

test("Synced, it asks again 2 minutes further on", () => {
  const last: Asked = { at: 100, near: 0, full: false, ahead: 0, synced: true, more: false, heardTo: 100 };
  const now: Place = { at: 100, near: 0, full: false, ahead: 0, duration: 400, synced: true, paused: false };
  expect(worthAsking(last, { ...now, at: 219.9 })).toBe(false);
  expect(worthAsking(last, { ...now, at: 220 })).toBe(true);
});

test("Synced, it asks when heard sound runs out and 30 s more arrived, unless it has heard to the end", () => {
  const last: Asked = { at: 100, near: 0, full: false, ahead: 0, synced: true, more: false, heardTo: 150 };
  const now: Place = { at: 100, near: 0, full: false, ahead: 29.9, duration: 1000, synced: true, paused: false };
  expect(worthAsking(last, now)).toBe(false);
  expect(worthAsking(last, { ...now, ahead: 30 })).toBe(true);
  const end: Place = { ...now, ahead: 30, duration: 175 };
  expect(worthAsking(last, end)).toBe(false);
  expect(worthAsking(last, { ...now, at: 30, ahead: 30 })).toBe(false);
  expect(worthAsking(last, { ...now, at: 30.1, ahead: 30 })).toBe(true);
});

test("More asks even when paused, and otherwise paused does not ask", () => {
  const last: Asked = { at: 100, near: 0, full: false, ahead: 0, synced: true, more: false, heardTo: 100 };
  const now: Place = { at: 100, near: 0, full: false, ahead: 0, duration: 400, synced: true, paused: true };
  expect(worthAsking({ ...last, more: true }, now)).toBe(true);
  expect(worthAsking(last, now)).toBe(false);
  expect(worthAsking({ ...last, synced: false }, { ...now, synced: true })).toBe(false);
});

test("Seconds on disk add the overlap with each run by its share", () => {
  const downloaded = [1, 0.5, 0, 1];
  expect(onDisk(downloaded, 400, 50, 150)).toBe(75);
  expect(onDisk(downloaded, 400, -100, 1000)).toBe(250);
  expect(onDisk([], 400, 0, 100)).toBe(0);
  expect(onDisk(downloaded, 0, 0, 100)).toBe(0);
});

test("A built-in subtitle with keepWritten stays at 0.5 s and moves at 0.6 s", () => {
  const near = { from: 100, to: 200, shift: 0.5, speed: 1 };
  expect(follow(null, [near], 100, true, true)).toBeNull();
  const far = { from: 100, to: 200, shift: 0.6, speed: 1 };
  expect(follow(null, [far], 100, true, true)).toEqual({ shift: 0, on: { shift: 0.6, speed: 1 } });
});
