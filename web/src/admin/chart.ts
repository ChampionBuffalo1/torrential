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

/** A polyline's points in a 100 by 24 box, highest week at the top. */
export function sparkline(weeks: number[]): string {
  const values = weeks.length === 1 ? [weeks[0]!, weeks[0]!] : weeks;
  const most = Math.max(...values);
  return values
    .map(
      (value, i) =>
        `${((i * 100) / (values.length - 1)).toFixed(1)},${(22 - (most ? (value / most) * 20 : 0)).toFixed(1)}`,
    )
    .join(" ");
}

const MONTH = new Intl.DateTimeFormat("en", { month: "short" });
const MONTH_DAY = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const WEEKDAY = new Intl.DateTimeFormat("en", { weekday: "short", month: "short", day: "numeric" });
const MONTH_YEAR = new Intl.DateTimeFormat("en", { month: "long", year: "numeric" });

/** Under a bar: `Sep 9`, then the day alone until the month changes, or the month of a year's bar. */
export function axisLabel(range: Range, start: number, before: number | null): string {
  const date = new Date(start * 1000);
  if (range === "year") return MONTH.format(date);
  const sameMonth = before !== null && new Date(before * 1000).getMonth() === date.getMonth();
  return sameMonth ? String(date.getDate()) : MONTH_DAY.format(date);
}

/** A bar's name in its tooltip: `Mon, Nov 11`, `Week of Nov 11`, or `November 2026`. */
export function bucketName(range: Range, start: number): string {
  const date = new Date(start * 1000);
  if (range === "4w") return WEEKDAY.format(date);
  return range === "12w" ? `Week of ${MONTH_DAY.format(date)}` : MONTH_YEAR.format(date);
}

/** The unit a page shows watch time in, and how many of it make an hour. */
export type Unit = { name: "Days" | "Hours" | "Minutes"; short: string; per: number };
const UNITS: Unit[] = [
  { name: "Days", short: "d", per: 1 / 24 },
  { name: "Hours", short: "h", per: 1 },
  { name: "Minutes", short: "min", per: 60 },
];

/** The largest unit in which no figure but zero is under one. */
export function unitFor(hours: number[]): Unit {
  const least = Math.min(...hours.filter((value) => value > 0));
  if (least === Infinity) return UNITS[1]!;
  return UNITS.find((unit) => least * unit.per >= 1) ?? UNITS[2]!;
}

/** `hours` in `unit`: whole minutes, or days and hours to a tenth. */
export function amount(hours: number, unit: Unit): string {
  const value = hours * unit.per;
  if (value > 0 && value < 1) return `<1 ${unit.short}`;
  return `${unit.per === 60 ? Math.round(value).toLocaleString("en") : value.toFixed(1)} ${unit.short}`;
}
