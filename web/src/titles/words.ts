import type { Check, EpisodeInfo, Skip, TitleCard, TitlePage } from "../api";
import { sentence } from "../lib/format";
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
