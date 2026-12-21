import { twelveHour } from "../../lib/format";
import type { WatchReport } from "../../wire";
import type { AnalyticsRange } from "./ranges";

export type WatchData = Extract<WatchReport, { tracking: "on" }>;
export type Bucket = WatchData["buckets"][number];

const WEEKDAY = new Intl.DateTimeFormat("en", { weekday: "short" });
const MONTH_DAY = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const WEEKDAY_DATE = new Intl.DateTimeFormat("en", { weekday: "short", month: "short", day: "numeric" });

function hourWords(date: Date): string {
  return twelveHour(date.getHours(), date.getMinutes()).replace(":00", "");
}

function sameDay(start: number, now: number): boolean {
  const a = new Date(start * 1000);
  const b = new Date(now * 1000);
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** A bucket's name when the big number shows it: `Today, 9 pm to now`, `Wed, Dec 16`, `Week of Sep 28`. */
export function bucketName(range: AnalyticsRange, start: number, last: boolean): string {
  const date = new Date(start * 1000);
  switch (range) {
    case "24h": {
      const day = sameDay(start, Date.now() / 1000) ? "Today" : "Yesterday";
      const to = last ? "now" : hourWords(new Date((start + 3600) * 1000));
      return `${day}, ${hourWords(date)} to ${to}`;
    }
    case "7d":
    case "30d":
      return WEEKDAY_DATE.format(date);
    case "90d":
      return `Week of ${MONTH_DAY.format(date)}`;
  }
}

/** The label under a bar: every sixth hour, every day, every week, or a week's start every three weeks. */
export function tickLabel(range: AnalyticsRange, start: number, index: number): string {
  const date = new Date(start * 1000);
  switch (range) {
    case "24h":
      return date.getHours() % 6 === 0 ? hourWords(date) : "";
    case "7d":
      return WEEKDAY.format(date);
    case "30d":
      return index % 7 === 1 ? MONTH_DAY.format(date) : "";
    case "90d":
      return index % 3 === 0 ? MONTH_DAY.format(date) : "";
  }
}

/** Round hour steps, smallest first, so every bar's top lands on a gridline. */
const STEPS = [0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000];

export type Axis = {
  /** The top gridline's value, in hours, which the tallest bar reaches at 100%. */
  limit: number;
  ticks: { hours: number; bottom: number }[];
};

/** At most four steps above zero, each a round number of hours that fits the tallest bar. */
export function axisTicks(buckets: Bucket[]): Axis {
  const highest = Math.max(0, ...buckets.map((bucket) => bucket.hours));
  const step = STEPS.find((candidate) => highest <= candidate * 3 + 1e-9) ?? STEPS[STEPS.length - 1]!;
  const count = Math.ceil(highest / step - 1e-9);
  const limit = count * step || 1;
  return {
    limit,
    ticks: Array.from({ length: count + 1 }, (_, index) => ({
      hours: index * step,
      bottom: ((index * step) / limit) * 100,
    })),
  };
}
