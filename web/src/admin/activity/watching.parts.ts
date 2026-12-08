import type { Range } from "../../api";
import { count } from "../../lib/format";
import type { Bucket, Busiest, Kinds, TopTitle } from "../../wire";
import type { Show } from "./duration";
import { RANGES } from "./ranges";

const WEEKDAYS = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"];

/** Each kind, bottom of a bar first, with its colour. */
export const KINDS: { kind: keyof Kinds; name: string; color: string }[] = [
  { kind: "title", name: "Library", color: "var(--color-action)" },
  { kind: "link", name: "Magnet links", color: "var(--color-person-2)" },
  { kind: "incognito", name: "Incognito", color: "var(--color-person-3)" },
];
const OTHERS = "color-mix(in oklab, var(--color-pencil) 60%, transparent)";

/** One part of a bar of the chart. */
export type Part = { name: string; hours: number; color: string };

export function hours(kinds: Kinds): number {
  return kinds.title + kinds.link + kinds.incognito;
}

/** A bar's parts, bottom first: the kinds for everyone, or the person's time under everyone else's. */
export function stack(bucket: Bucket, person: string | null): Part[] {
  if (person === null) return KINDS.map(({ kind, name, color }) => ({ name, hours: bucket.hours[kind], color }));
  const mine = hours(bucket.hours);
  return [
    { name: person, hours: mine, color: "var(--color-action)" },
    { name: "Everyone else", hours: Math.max(0, (bucket.everyone ?? mine) - mine), color: OTHERS },
  ];
}

/** 1, 2 and 5 times each power of 10 from 1 to 100,000. */
const ROUND = [1, 10, 100, 1000, 10_000, 100_000].flatMap((power) => [1, 2, 5].map((n) => n * power));

/**
 * Steps between gridlines, in hours, smallest first, for each way of showing time. Each step serves
 * an axis up to `upTo` hours, so every label reads in one unit: minutes up to an hour, hours up to
 * a day, then whole days.
 */
const STEPS: Record<Show, { step: number; upTo: number }[]> = {
  auto: [
    ...[1, 2, 5, 10, 15, 30].map((minutes) => ({ step: minutes / 60, upTo: 1 })),
    ...[1, 2, 3, 6, 12].map((hours) => ({ step: hours, upTo: 24 })),
    ...ROUND.map((days) => ({ step: days * 24, upTo: Infinity })),
  ],
  m: ROUND.map((minutes) => ({ step: minutes / 60, upTo: Infinity })),
  h: [0.1, 0.2, 0.5, ...ROUND].map((step) => ({ step, upTo: Infinity })),
};
/** Slack for the float error in a step of minutes. */
const SLACK = 1e-9;

/** The chart's gridlines for bars up to `tallest` hours, 0 first: at most 5 round steps of the unit `show` labels them in. */
export function gridlines(tallest: number, show: Show): number[] {
  const steps = (step: number) => Math.max(1, Math.ceil(tallest / step - SLACK));
  const fits = ({ step, upTo }: { step: number; upTo: number }) =>
    steps(step) <= 5 && steps(step) * step <= upTo + SLACK;
  const { step } = STEPS[show].find(fits) ?? STEPS[show].at(-1)!;
  return Array.from({ length: steps(step) + 1 }, (_, i) => i * step);
}

/** What the section says in place of its panels when no one, or the person picked, watched in the range. */
export function nothingWatched(person: string | null, range: Range): string {
  const last = RANGES[range].last;
  return person === null ? `No one watched anything in ${last}.` : `${person} watched nothing in ${last}.`;
}

/** `9 pm`, `12 am`. */
export function clockHour(hour: number): string {
  const h = hour % 24;
  return `${h % 12 || 12} ${h < 12 ? "am" : "pm"}`;
}

/** `Fridays, 9–11 pm`, or `Sundays, 11 pm–1 am` when the two hours run past midnight. */
export function busiestText({ weekday, hour }: Busiest): string {
  const [from, to] = [clockHour(hour), clockHour(hour + 2)];
  const sameHalf = from.slice(-2) === to.slice(-2);
  return `${WEEKDAYS[weekday]}, ${sameHalf ? from.slice(0, -3) : from}–${to}`;
}

/** Under a title's name: `Series · 14 episodes · 5 people`, `Film`, `Magnet link · 2 people`. People are left out for one person. */
export function titleMeta(title: TopTitle, onePerson: boolean): string {
  const kind = { film: "Film", series: "Series", link: "Magnet link" }[title.kind];
  const parts = [kind];
  if (title.kind === "series") parts.push(count(title.episodes, "episode"));
  if (!onePerson) parts.push(`${title.people} ${title.people === 1 ? "person" : "people"}`);
  return parts.join(" · ");
}

/** Each kind's whole percent of `kinds`, rounded so the three add up to 100. */
export function kindShares(kinds: Kinds): Kinds {
  const all = hours(kinds);
  if (all === 0) return { title: 0, link: 0, incognito: 0 };
  const exact = [kinds.title, kinds.link, kinds.incognito].map((value) => (value / all) * 100);
  const floors = exact.map(Math.floor);
  let left = 100 - floors.reduce((sum, value) => sum + value, 0);
  const order = exact.map((value, i) => [value - floors[i]!, i] as const).sort((a, b) => b[0] - a[0]);
  for (const [, i] of order) {
    if (left-- <= 0) break;
    floors[i] = floors[i]! + 1;
  }
  return { title: floors[0]!, link: floors[1]!, incognito: floors[2]! };
}
