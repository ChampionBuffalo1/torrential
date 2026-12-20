import type { ChipKey, ExploreFilter } from "./query";

const SORT_NAMES: Record<ExploreFilter["sort"], string> = {
  popular: "Popular",
  featured: "Featured",
  new: "New",
};

const TYPE_NAMES: Record<ExploreFilter["type"], string> = {
  all: "films and shows",
  movies: "films",
  shows: "shows",
};

export function genreChipLabel(genre: string): string {
  return genre;
}

export function yearChipLabel(year: number): string {
  return String(year);
}

export function ratingChipLabel(rating: number): string {
  return `Rated ${rating}+`;
}

/** How many of genre, year and rating are set. Type and sort describe the kind of list, not a filter. */
export function filterCount(filter: ExploreFilter): number {
  return [filter.genre !== null, filter.year !== null, filter.rating !== null].filter(Boolean).length;
}

/** The filter count as words in the empty-state sentence. */
export function filterCountWords(count: number): string {
  if (count >= 3) return "all three filters";
  if (count === 2) return "both filters";
  return "this filter";
}

/** The heading above the results, such as `Sci-Fi films from 2024, rated 7 and up`. */
export function exploreHeading(filter: ExploreFilter, alwaysNameSort = false): string {
  const hasFilter = filter.genre !== null || filter.year !== null || filter.rating !== null;
  const prefix = alwaysNameSort || filter.sort !== "popular" || !hasFilter ? SORT_NAMES[filter.sort] : null;
  const type = TYPE_NAMES[filter.type];
  let lead: string;
  if (filter.genre !== null) {
    const genre = alwaysNameSort ? filter.genre : prefix ? filter.genre.toLowerCase() : filter.genre;
    lead = prefix ? `${prefix} ${genre} ${type}` : `${genre} ${type}`;
  } else {
    const words = prefix ? `${prefix} ${type}` : type;
    lead = words[0]!.toUpperCase() + words.slice(1);
  }
  const year = filter.year !== null ? ` from ${filter.year}` : "";
  const rating = filter.rating !== null ? `${filter.year !== null ? "," : ""} rated ${filter.rating} and up` : "";
  return `${lead}${year}${rating}`;
}

function pluralGenre(genre: string): string {
  const word = genre.toLowerCase();
  if (/[^aeiou]y$/.test(word)) return `${word.slice(0, -1)}ies`;
  if (/(s|x|z|ch|sh)$/.test(word)) return `${word}es`;
  return `${word}s`;
}

/** The empty-state heading, such as `No westerns from 2026 rated 8 and up`. */
export function emptyHeading(filter: ExploreFilter): string {
  const noun =
    filter.genre !== null
      ? filter.type === "shows"
        ? `${filter.genre.toLowerCase()} shows`
        : pluralGenre(filter.genre)
      : filter.type === "all"
        ? "films or shows"
        : filter.type === "movies"
          ? "films"
          : "shows";
  const year = filter.year !== null ? `from ${filter.year}` : null;
  const rating = filter.rating !== null ? `rated ${filter.rating} and up` : null;
  return `No ${[noun, year, rating].filter(Boolean).join(" ")}`;
}

/** The empty-state sentence for the sort and the number of filters set. */
export function emptyBody(filter: ExploreFilter): string {
  const list = SORT_NAMES[filter.sort];
  const count = filterCount(filter);
  if (count === 0) return `Nothing in Cinemeta’s ${list} list came back. Try again, or clear the filters.`;
  return `Nothing in Cinemeta’s ${list} list fits ${filterCountWords(count)}. Remove one, or clear them all.`;
}

/** The button that removes the last filter set: rating, then year, then genre. */
export function emptyRemove(filter: ExploreFilter): { key: ChipKey; label: string } | null {
  const chip =
    filter.rating !== null
      ? { key: "rating" as const, label: ratingChipLabel(filter.rating) }
      : filter.year !== null
        ? { key: "year" as const, label: yearChipLabel(filter.year) }
        : filter.genre !== null
          ? { key: "genre" as const, label: genreChipLabel(filter.genre) }
          : null;
  return chip ? { key: chip.key, label: `Remove “${chip.label}”` } : null;
}

export interface ExploreEmptyCopy {
  heading: string;
  body: string;
  /** The remove button's words and the filter it clears, or null when no filter is set. */
  remove: { key: ChipKey; label: string } | null;
  clear: string;
}

export function emptyExplore(filter: ExploreFilter): ExploreEmptyCopy {
  return {
    heading: emptyHeading(filter),
    body: emptyBody(filter),
    remove: emptyRemove(filter),
    clear: "Clear all filters",
  };
}

/** The line under a list with no next page; a truncated or stale list may have more titles. */
export function exploreEndLine(truncated: boolean, stale: boolean): string {
  if (truncated || stale) return "Showing the first matches. Narrow the filters to see more.";
  return "That’s everything for these filters.";
}

/** The Home artboard's incognito notice. */
export const INCOGNITO_HOME = {
  lead: "Incognito.",
  body: "Continue watching is hidden and nothing you play is remembered. Saved and discovery stay.",
} as const;

export interface SearchEmptyCopy {
  title: string;
  body: string;
  torrents: string;
  explore: string;
}

/** The words Home shows when a title search finds nothing. */
export function emptySearchCopy(query: string): SearchEmptyCopy {
  return {
    title: `No film or show called “${query}”`,
    body: "Cinemeta lists nothing by that name. Try fewer words, or search the torrent sites directly.",
    torrents: `Search torrents for “${query}”`,
    explore: "Open Explore",
  };
}
