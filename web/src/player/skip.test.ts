import { expect, test } from "bun:test";
import { autoSkips, buttonShows, fitting, jump, jumpEnd, type Part, type PartKind, skippableAt } from "./skip";

const recap: Part = { kind: "recap", start: 0, end: 30 };
const intro: Part = { kind: "intro", start: 60, end: 120 };
const credits: Part = { kind: "credits", start: 540, end: 600 };
const none = new Set<PartKind>();

test("A time is in the recap, intro or credits that spans it, never in a cold open", () => {
  const parts = [recap, intro, credits];
  expect([0, 29.9, 30, 45, 60, 119, 120, 539, 550, 600].map((time) => skippableAt(parts, time)?.kind ?? null)).toEqual([
    "recap",
    "recap",
    null,
    null,
    "intro",
    "intro",
    null,
    null,
    "credits",
    null,
  ]);
});

test("Parts from another cut of the video are dropped", () => {
  const segments = { recap, intro: { start: 60, end: 700 }, credits: { start: 200, end: 260 } };
  expect(fitting(segments, 600)).toEqual([recap]);
  expect(fitting({ recap: null, intro, credits }, 600)).toEqual([intro, credits]);
  expect(fitting({ recap: null, intro: null, credits: null }, 600)).toEqual([]);
});

test("A recap and an intro go in one jump only when under 3 s apart", () => {
  const close: Part = { kind: "intro", start: 32, end: 90 };
  expect(jumpEnd(jump([recap, close, credits], recap))).toBe(90);
  expect(jumpEnd(jump([recap, intro, credits], recap))).toBe(30);
  const overlapping: Part = { kind: "intro", start: 0, end: 37 };
  const longer: Part = { kind: "recap", start: 0, end: 58 };
  expect(jumpEnd(jump([overlapping, longer], overlapping))).toBe(58);
  expect(jumpEnd(jump([recap, intro, credits], intro))).toBe(120);
  expect(jump([recap, intro, credits], credits)).toEqual([credits]);
});

test("Coming into a part skips it once, only in automatic mode, and not after Undo or a seek into it", () => {
  expect(autoSkips("auto", intro, none)).toBe(true);
  expect(autoSkips("button", intro, none)).toBe(false);
  expect(autoSkips("off", intro, none)).toBe(false);
  expect(autoSkips("auto", null, none)).toBe(false);
  expect(autoSkips("auto", intro, new Set(["intro"]))).toBe(false);
  expect(autoSkips("auto", recap, new Set(["intro"]))).toBe(true);
  expect(autoSkips("auto", credits, new Set(["intro"]))).toBe(true);
  expect(autoSkips("auto", credits, new Set(["credits"]))).toBe(false);
});

test("The button shows in button mode, and in automatic mode where the skip did not fire", () => {
  expect(buttonShows("button", intro, 70, none)).toBe(true);
  expect(buttonShows("button", intro, 119.5, none)).toBe(false);
  expect(buttonShows("off", intro, 70, none)).toBe(false);
  expect(buttonShows("auto", intro, 70, none)).toBe(false);
  expect(buttonShows("auto", intro, 70, new Set(["intro"]))).toBe(true);
  expect(buttonShows("button", null, 70, none)).toBe(false);
  expect(buttonShows("button", credits, 560, none)).toBe(true);
});
