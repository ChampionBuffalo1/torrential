import type { Range } from "../api";

const NICE = [-2, -1, 0, 1, 2, 3].flatMap((power) => [1, 2, 2.5, 5].map((step) => step * 10 ** power));

/** Units between gridlines: 10, or the round step that draws 3 to 5 lines up to the tallest bar. */
export function gridStep(tallest: number): number {
  return (
    [10, ...NICE].find((step) => {
      const lines = Math.ceil(tallest / step);
      return lines >= 3 && lines <= 5;
    }) ?? 10
  );
}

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
