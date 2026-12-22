/** The ranges the analytics page offers. */
export type AnalyticsRange = "24h" | "7d" | "30d" | "90d";

/** How a range is worded on a range control and in the sentences around it. */
export type RangeWords = {
  /** The range control: `24 hours`, `7 days`, ... */
  label: string;
  /** After "In": `the last 30 days`. */
  last: string;
  /** After "on": `the 30 days before`. */
  before: string;
  /** What one bar of a chart covers: `hour`, `day`, `week`. */
  each: string;
};

export const RANGES: Record<AnalyticsRange, RangeWords> = {
  "24h": { label: "24 hours", last: "the last 24 hours", before: "the 24 hours before", each: "hour" },
  "7d": { label: "7 days", last: "the last 7 days", before: "the 7 days before", each: "day" },
  "30d": { label: "30 days", last: "the last 30 days", before: "the 30 days before", each: "day" },
  "90d": { label: "90 days", last: "the last 90 days", before: "the 90 days before", each: "week" },
};

/** Every range, in the order the range control lists them. */
export const RANGE_VALUES: AnalyticsRange[] = ["24h", "7d", "30d", "90d"];

export const RANGE_OPTIONS: { value: AnalyticsRange; label: string }[] = RANGE_VALUES.map((value) => ({
  value,
  label: RANGES[value].label,
}));

/** Watching opens on 30 days, and What was played on 7. */
export const DEFAULT_RANGE: AnalyticsRange = "30d";
export const DEFAULT_PLAYS: AnalyticsRange = "7d";

export function isAnalyticsRange(text: string): text is AnalyticsRange {
  return Object.hasOwn(RANGES, text);
}

/** A range from an address, or `fallback` when it is missing or not one the page offers. */
export function parseRange(text: string | null, fallback: AnalyticsRange): AnalyticsRange {
  return text !== null && isAnalyticsRange(text) ? text : fallback;
}

/** The state filter on Playing now. `all` is the default. */
export type PlayKind = "all" | "buffering" | "paused";

export const PLAY_KINDS: PlayKind[] = ["all", "buffering", "paused"];

export function isPlayKind(text: string): text is PlayKind {
  return (PLAY_KINDS as string[]).includes(text);
}

export function parsePlayKind(text: string | null): PlayKind {
  return text !== null && isPlayKind(text) ? text : "all";
}
