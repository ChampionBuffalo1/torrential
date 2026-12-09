import type { Range } from "../../api";

/** How the page words a range, everywhere it names one. */
export type RangeWords = {
  /** The range control: `7 days`, `Year`. */
  label: string;
  /** After "these": `7 days`, `year`. */
  short: string;
  /** What one bar of a chart covers: `day`, `week`, `month`. */
  each: string;
  /** After "in": `the last 7 days`, `the last year`. */
  last: string;
  /** What a range's figures are compared with: `the 7 days before`, `the year before`. */
  before: string;
};

/** Every range, in the order the range control lists them. */
export const RANGES: Record<Range, RangeWords> = {
  "7d": { label: "7 days", short: "7 days", each: "day", last: "the last 7 days", before: "the 7 days before" },
  "30d": { label: "30 days", short: "30 days", each: "day", last: "the last 30 days", before: "the 30 days before" },
  "90d": { label: "90 days", short: "90 days", each: "week", last: "the last 90 days", before: "the 90 days before" },
  year: { label: "Year", short: "year", each: "month", last: "the last year", before: "the year before" },
};

export function isRange(text: string): text is Range {
  return Object.hasOwn(RANGES, text);
}
