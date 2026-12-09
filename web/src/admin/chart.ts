import type { Range } from "../api";

const MONTH = new Intl.DateTimeFormat("en", { month: "short" });
const DAY = new Intl.DateTimeFormat("en", { weekday: "short" });
const MONTH_DAY = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const WEEKDAY = new Intl.DateTimeFormat("en", { weekday: "short", month: "short", day: "numeric" });
const MONTH_YEAR = new Intl.DateTimeFormat("en", { month: "long", year: "numeric" });

/** Under a bar: `Tue` in a week, `Sep 9` then the day alone until the month changes, or a year's month. */
export function axisLabel(range: Range, start: number, before: number | null): string {
  const date = new Date(start * 1000);
  if (range === "year") return MONTH.format(date);
  if (range === "7d") return DAY.format(date);
  const sameMonth = before !== null && new Date(before * 1000).getMonth() === date.getMonth();
  return sameMonth ? String(date.getDate()) : MONTH_DAY.format(date);
}

/** A bar's name in its tooltip: `Mon, Nov 11` for a day, `Week of Nov 11`, or `November 2026`. */
export function bucketName(range: Range, start: number): string {
  const date = new Date(start * 1000);
  if (range === "7d" || range === "30d") return WEEKDAY.format(date);
  return range === "90d" ? `Week of ${MONTH_DAY.format(date)}` : MONTH_YEAR.format(date);
}
