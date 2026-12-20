import type { Check, EpisodeInfo, Season, Skip, TitleCard, TitlePage } from "../api";
import { count, day, dayMonth, minutes, sentence } from "../lib/format";
import { episodeOf } from "../lib/video";

/** A film or series card's facts: year, that it is a series, and its IMDb rating when it has one. */
export function cardFacts(card: TitleCard): string {
  return [
    card.year,
    card.kind === "series" ? "Series" : null,
    card.rating !== null ? `★ ${card.rating.toFixed(1)}` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** `S3 E5`. */
export function episodeCode(episode: { season: number; episode: number }): string {
  return `S${episode.season} E${episode.episode}`;
}

export function episodeName(episode: EpisodeInfo): string {
  return episode.name ?? `Episode ${episode.episode}`;
}

/** What the details block calls the countries: `Country` for one, `Countries` for more. */
export function placesLabel(places: readonly string[]): string {
  return places.length === 1 ? "Country" : "Countries";
}

const DAY_SECONDS = 86_400;
const FINALE_AFTER = 14 * DAY_SECONDS;
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"] as const;

type SeriesPage = Pick<TitlePage, "seasons" | "status">;

function utcDay(unixSeconds: number): number {
  return Math.floor(unixSeconds / DAY_SECONDS);
}

function utcYear(unixSeconds: number): number {
  return new Date(unixSeconds * 1000).getUTCFullYear();
}

/** The regular seasons that list at least one episode. */
function regularSeasons(page: Pick<TitlePage, "seasons">): Season[] {
  return page.seasons.filter((season) => season.number > 0 && season.episodes.length > 0);
}

function seasonEpisodes(page: Pick<TitlePage, "seasons">, number: number): EpisodeInfo[] {
  return page.seasons.find((season) => season.number === number)?.episodes ?? [];
}

/** Every listed episode of the season has aired, and no announced episode can still join it. */
function seasonDone(page: SeriesPage, number: number, now: number): boolean {
  if (number <= 0) return false;
  const episodes = seasonEpisodes(page, number);
  if (episodes.length === 0) return false;
  const aired: number[] = [];
  for (const episode of episodes) {
    if (!episode.has_aired || episode.aired === null) return false;
    aired.push(episode.aired);
  }
  if (regularSeasons(page).some((season) => season.number > number)) return true;
  if (page.status === "ended") return true;
  return now - Math.max(...aired) >= FINALE_AFTER;
}

/** `8 episodes · 29 May to 10 Jul 2026`, for the season's header. */
export function seasonSpan(season: Pick<Season, "episodes">): string {
  const episodes = season.episodes;
  const dates = episodes.map((episode) => episode.aired).filter((date): date is number => date !== null);
  const head = count(episodes.length, "episode");
  if (dates.length === 0) return head;
  const first = Math.min(...dates);
  const last = Math.max(...dates);
  if (episodes.length === 1 || utcDay(first) === utcDay(last)) return `${head} · ${day(first)}`;
  if (dates.length < episodes.length) return `${head} · from ${day(first)}`;
  const start = utcYear(first) === utcYear(last) ? dayMonth(first) : day(first);
  return `${head} · ${start} to ${day(last)}`;
}

/** The highest-numbered episode of a done season, never in the specials. */
export function finaleOf(page: SeriesPage, season: number, now = Date.now() / 1000): number | null {
  if (season <= 0 || !seasonDone(page, season, now)) return null;
  return Math.max(...seasonEpisodes(page, season).map((episode) => episode.episode));
}

/** `season 1 complete`, or when the next dated episode airs, or nothing. */
export function statusNote(page: SeriesPage, now = Date.now() / 1000): string | null {
  const regular = regularSeasons(page);
  if (regular.length === 0) return null;
  const latest = Math.max(...regular.map((season) => season.number));
  if (seasonDone(page, latest, now)) return `season ${latest} complete`;
  const upcoming = regular
    .flatMap((season) => season.episodes)
    .flatMap((episode) => (episode.aired !== null && !episode.has_aired ? [episode.aired] : []))
    .sort((a, b) => a - b);
  const next = upcoming[0];
  return next === undefined ? null : `next episode ${day(next)}`;
}

/** How the latest season aired: `Weekly, Fridays`, `All at once`, or nothing. */
export function cadence(page: Pick<TitlePage, "seasons">): string | null {
  const regular = regularSeasons(page);
  if (regular.length === 0) return null;
  const latest = Math.max(...regular.map((season) => season.number));
  const dates = (regular.find((season) => season.number === latest)?.episodes ?? []).flatMap((episode) =>
    episode.has_aired && episode.aired !== null ? [episode.aired] : [],
  );
  const days = [...new Set(dates.map(utcDay))].sort((a, b) => a - b);
  for (let at = 0; at + 2 < days.length; at += 1) {
    const first = days[at];
    const second = days[at + 1];
    const third = days[at + 2];
    if (first === undefined || second === undefined || third === undefined) continue;
    if (second - first === 7 && third - second === 7) {
      const weekday = WEEKDAYS[new Date(first * DAY_SECONDS * 1000).getUTCDay()];
      return `Weekly, ${weekday}s`;
    }
  }
  if (days.length === 1 && dates.length > 1) return "All at once";
  return null;
}

/** `8 · about 1h`: the counted episodes and the series' running time. */
export function episodeTotal(page: Pick<TitlePage, "seasons" | "runtime_min">): string {
  const total = page.seasons
    .filter((season) => season.number > 0)
    .reduce((sum, season) => sum + season.episodes.length, 0);
  return page.runtime_min ? `${total} · about ${minutes(page.runtime_min)}` : String(total);
}

export function seasonName(number: number): string {
  return number === 0 ? "Specials" : `Season ${number}`;
}

export function findEpisode(page: Pick<TitlePage, "seasons">, video: string): EpisodeInfo | null {
  const wanted = episodeOf(video);
  if (!wanted) return null;
  return (
    page.seasons.find((s) => s.number === wanted.season)?.episodes.find((e) => e.episode === wanted.episode) ?? null
  );
}

/**
 * The episodes that play one after another: the aired episodes of the regular seasons, or of the
 * specials for a special.
 */
export function playingOrder(page: Pick<TitlePage, "seasons">, specials: boolean): EpisodeInfo[] {
  return page.seasons
    .filter((season) => (season.number === 0) === specials)
    .flatMap((season) => season.episodes)
    .filter((episode) => episode.has_aired);
}

/** What the engine is checking about the source it tries. */
export const CHECKS: Record<Check, string> = {
  file_list: "Asking peers for its list of files.",
  start: "Starting the download.",
  first_bytes: "Waiting for the first pieces of video.",
};

/** Why a source was passed over, as a sentence. */
export function skipText(skip: Skip): string {
  return sentence(skip.text);
}
