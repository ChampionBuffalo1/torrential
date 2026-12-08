import { expect, test } from "bun:test";
import { when } from "./last";

const NOW = new Date(2026, 11, 8, 21, 0);
const at = (date: Date) => date.getTime() / 1000;

test("a time today or yesterday reads with its clock time, and an older one as its date", () => {
  expect(when(at(new Date(2026, 11, 8, 8, 14)), NOW)).toStartWith("Today, ");
  expect(when(at(new Date(2026, 11, 7, 22, 31)), NOW)).toStartWith("Yesterday, ");
  expect(when(at(new Date(2026, 11, 5, 12, 0)), NOW)).toBe("Dec 5");
  expect(when(at(new Date(2025, 10, 28, 12, 0)), NOW)).toBe("Nov 28, 2025");
});
