import { expect, test } from "bun:test";
import { axisLabel, bucketName, gridStep } from "./chart";

test("gridlines fall every 10 hours, or at a round step that draws 3 to 5 of them", () => {
  expect(gridStep(32)).toBe(10);
  expect(gridStep(48)).toBe(10);
  expect(gridStep(8)).toBe(2);
  expect(gridStep(0.4)).toBe(0.1);
  for (const tallest of [0.07, 0.4, 3, 8, 12, 55, 130, 900, 4000]) {
    const lines = Math.ceil(tallest / gridStep(tallest));
    expect(lines).toBeGreaterThanOrEqual(3);
    expect(lines).toBeLessThanOrEqual(5);
  }
});

/** A local midnight, as the route's buckets start in this browser's time zone. */
const at = (month: number, day: number) => new Date(2026, month - 1, day).getTime() / 1000;

test("7 and 30 days have a bar a day, 90 days a week, and a year a month", () => {
  expect(bucketName("7d", at(11, 11))).toBe("Wed, Nov 11");
  expect(bucketName("30d", at(11, 11))).toBe("Wed, Nov 11");
  expect(bucketName("90d", at(11, 9))).toBe("Week of Nov 9");
  expect(bucketName("year", at(11, 1))).toBe("November 2026");
});

test("axis labels name the weekday in a week, the month only when it changes, and the month in a year", () => {
  expect(axisLabel("7d", at(11, 10), null)).toBe("Tue");
  expect(axisLabel("30d", at(11, 30), null)).toBe("Nov 30");
  expect(axisLabel("30d", at(12, 1), at(11, 30))).toBe("Dec 1");
  expect(axisLabel("30d", at(12, 2), at(12, 1))).toBe("2");
  expect(axisLabel("90d", at(11, 9), at(11, 2))).toBe("9");
  expect(axisLabel("year", at(4, 1), at(3, 1))).toBe("Apr");
});
