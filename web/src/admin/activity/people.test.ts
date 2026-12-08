import { expect, test } from "bun:test";
import { screensText, trend, trendHead, trendText } from "./people";

/** 14 days of hours, oldest first: the first 7 each `before`, the last 7 each `after`, today `today`. */
function days(before: number, after: number, today = after): number[] {
  return [...Array<number>(7).fill(before), ...Array<number>(6).fill(after), today];
}

test("past 7 days, the trend is the last 7 days against the 7 before", () => {
  expect(trend({ days: days(1, 1.5), yesterday_so_far: 0 }, "30d").change).toBe(50);
  expect(trend({ days: days(2, 1), yesterday_so_far: 0 }, "90d").change).toBe(-50);
  expect(trend({ days: days(1, 1), yesterday_so_far: 0 }, "year").change).toBe(0);
  expect(trendHead("30d")).toBe("This week vs last");
});

test("with 7 days, the trend is today against yesterday up to this time", () => {
  expect(trend({ days: days(0, 0, 3), yesterday_so_far: 2 }, "7d").change).toBe(50);
  expect(trend({ days: days(5, 5, 1), yesterday_so_far: 4 }, "7d").change).toBe(-75);
  expect(trendHead("7d")).toBe("Today vs yesterday");
});

test("a trend with no earlier watch time is new, and with none at all is a dash", () => {
  expect(trend({ days: days(0, 1), yesterday_so_far: 0 }, "30d").change).toBe("new");
  expect(trend({ days: days(0, 0), yesterday_so_far: 0 }, "30d").change).toBeNull();
  expect(trend({ days: days(0, 0, 1), yesterday_so_far: 0 }, "7d").change).toBe("new");
});

test("the bars are the last 7 days, today last", () => {
  const hours = [0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7];
  expect(trend({ days: hours, yesterday_so_far: 0 }, "30d").bars).toEqual([1, 2, 3, 4, 5, 6, 7]);
});

test("a trend reads as an arrow and a percent", () => {
  expect(trendText(12)).toBe("▲ 12%");
  expect(trendText(-40)).toBe("▼ 40%");
  expect(trendText(0)).toBe("0%");
  expect(trendText("new")).toBe("new");
  expect(trendText(null)).toBe("—");
});

test("a person's screens fit a cell: the first, then how many more", () => {
  expect(screensText([])).toBe("—");
  expect(screensText(["Safari on iPhone"])).toBe("Safari, iPhone");
  expect(screensText(["Safari on iPhone", "Chrome on Linux", "LG TV"])).toBe("Safari, iPhone +2");
});
