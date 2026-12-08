import type { Range } from "../../api";
import type { Busiest, Kinds, TopTitle } from "../../wire";

/** What each bar of the chart is. */
export const EACH: Record<Range, string> = { "7d": "day", "30d": "day", "90d": "week", year: "month" };
/** The time a range's figures are compared with. */
export const BEFORE: Record<Range, string> = {
  "7d": "the 7 days before",
  "30d": "the 30 days before",
  "90d": "the 90 days before",
  year: "the year before",
};
const LAST: Record<Range, string> = {
  "7d": "the last 7 days",
  "30d": "the last 30 days",
  "90d": "the last 90 days",
  year: "the last year",
};
const WEEKDAYS = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"];

export function hours(kinds: Kinds): number {
  return kinds.title + kinds.link + kinds.incognito;
}

/** What the section says in place of its panels when no one, or the person picked, watched in the range. */
export function nothingWatched(person: string | null, range: Range): string {
  return person === null
    ? `No one watched anything in ${LAST[range]}.`
    : `${person} watched nothing in ${LAST[range]}.`;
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
  if (title.kind === "series") parts.push(`${title.episodes} ${title.episodes === 1 ? "episode" : "episodes"}`);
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
