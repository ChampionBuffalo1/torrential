import type { CatalogItem, CatalogSort, CatalogType } from "../wire";
import { genreChipLabel, ratingChipLabel, yearChipLabel } from "./words";

/** The filters the Explore page keeps in its address. */
export interface ExploreFilter {
  type: CatalogType;
  genre: string | null;
  year: number | null;
  rating: 6 | 7 | 8 | null;
  sort: CatalogSort;
}

export const DEFAULT_EXPLORE: ExploreFilter = {
  type: "all",
  genre: null,
  year: null,
  rating: null,
  sort: "popular",
};

/** The fallback tiles while the popular sample loads, or if it fails. */
export const TOP_GENRES: readonly string[] = ["Action", "Comedy", "Drama", "Horror", "Sci-Fi"];
export const TOP_GENRE_COUNT = 5;

/** The ordered genre list accepted by the catalog and offered in the Genre filter. */
export const GENRES: readonly string[] = [
  "Action",
  "Adventure",
  "Animation",
  "Biography",
  "Comedy",
  "Crime",
  "Documentary",
  "Drama",
  "Family",
  "Fantasy",
  "History",
  "Horror",
  "Mystery",
  "Romance",
  "Sci-Fi",
  "Sport",
  "Thriller",
  "War",
  "Western",
];

const CANONICAL: ReadonlyMap<string, string> = new Map(GENRES.map((genre) => [genre.toLowerCase(), genre]));
const FIRST_YEAR = 1920;
const RATING_TEXT = /^[678]$/;

/** The filter an Explore address names. Missing or unknown values fall back to the defaults. */
export function parseExploreSearch(params: URLSearchParams): ExploreFilter {
  const type = params.get("type");
  const genre = params.get("genre");
  const year = params.get("year");
  const rating = params.get("rating");
  const sort = params.get("sort");
  const current = new Date().getFullYear();
  const parsedYear = year !== null && /^\d{4}$/.test(year) ? Number(year) : null;
  return {
    type: type === "movies" || type === "shows" ? type : "all",
    genre: genre === null ? null : (CANONICAL.get(genre.toLowerCase()) ?? null),
    year: parsedYear !== null && parsedYear >= FIRST_YEAR && parsedYear <= current ? parsedYear : null,
    rating: rating !== null && RATING_TEXT.test(rating) ? (Number(rating) as 6 | 7 | 8) : null,
    sort: sort === "featured" || sort === "new" ? sort : "popular",
  };
}

/** The query string of an Explore address, without its `?`, leaving out defaults. */
export function exploreSearch(filter: ExploreFilter): string {
  const params = new URLSearchParams();
  if (filter.type !== DEFAULT_EXPLORE.type) params.set("type", filter.type);
  if (filter.genre !== null) params.set("genre", filter.genre);
  if (filter.year !== null) params.set("year", String(filter.year));
  if (filter.rating !== null) params.set("rating", String(filter.rating));
  if (filter.sort !== DEFAULT_EXPLORE.sort) params.set("sort", filter.sort);
  return params.toString();
}

export function explorePath(filter: ExploreFilter): string {
  const search = exploreSearch(filter);
  return search ? `/explore?${search}` : "/explore";
}

export interface YearGroup {
  label: string;
  years: number[];
}

/** Years newest first, grouped into labelled decades such as `2020s`. */
export function groupYearsByDecade(years: readonly number[]): YearGroup[] {
  const sorted = [...new Set(years)].sort((a, b) => b - a);
  const groups: YearGroup[] = [];
  for (const year of sorted) {
    const label = `${Math.floor(year / 10) * 10}s`;
    const last = groups[groups.length - 1];
    if (last?.label === label) last.years.push(year);
    else groups.push({ label, years: [year] });
  }
  return groups;
}

/** `filter` with `change` applied. Clear a filter with `null`; a missing key leaves it as it was. */
export function patchExplore(filter: ExploreFilter, change: Partial<ExploreFilter>): ExploreFilter {
  return {
    type: change.type ?? filter.type,
    genre: change.genre === undefined ? filter.genre : change.genre,
    year: change.year === undefined ? filter.year : change.year,
    rating: change.rating === undefined ? filter.rating : change.rating,
    sort: change.sort ?? filter.sort,
  };
}

export function equalExplore(a: ExploreFilter, b: ExploreFilter): boolean {
  return a.type === b.type && a.genre === b.genre && a.year === b.year && a.rating === b.rating && a.sort === b.sort;
}

/** `filter` with its genre, year and rating cleared, keeping the chosen type and sort. */
export function clearExploreFilters(filter: ExploreFilter): ExploreFilter {
  return patchExplore(filter, { genre: null, year: null, rating: null });
}

/** The five most common approved genres in these titles, breaking ties by the approved order. */
export function topGenres(items: readonly CatalogItem[]): string[] {
  const counts = new Map<string, number>();
  for (const item of items) {
    for (const genre of new Set(item.genres)) {
      if (!GENRES.includes(genre)) continue;
      counts.set(genre, (counts.get(genre) ?? 0) + 1);
    }
  }
  const order = new Map(GENRES.map((genre, at) => [genre, at]));
  const ranked = [...counts.keys()].sort(
    (a, b) => (counts.get(b) ?? 0) - (counts.get(a) ?? 0) || (order.get(a) ?? 0) - (order.get(b) ?? 0),
  );
  const picked = ranked.slice(0, TOP_GENRE_COUNT);
  for (const fallback of TOP_GENRES) {
    if (picked.length >= TOP_GENRE_COUNT) break;
    if (!picked.includes(fallback)) picked.push(fallback);
  }
  return picked;
}

/** Picks each genre's first title whose ID is not already used by an earlier genre. */
export function pickGenreArt(
  genres: readonly string[],
  pages: ReadonlyMap<string, readonly CatalogItem[]>,
): Record<string, CatalogItem> {
  const used = new Set<string>();
  const art: Record<string, CatalogItem> = {};
  for (const genre of genres) {
    const pick = pages.get(genre)?.find((item) => !used.has(item.id));
    if (!pick) continue;
    used.add(pick.id);
    art[genre] = pick;
  }
  return art;
}

/** The canonical query string: equal filters share it, and it keys the Explore cache. */
export function exploreKey(filter: ExploreFilter): string {
  return exploreSearch(filter);
}

export type ChipKey = "genre" | "year" | "rating";

export interface ActiveChip {
  key: ChipKey;
  label: string;
  remove: (filter: ExploreFilter) => ExploreFilter;
}

/** The removable active filter chips, in display order: genre, year, rating. */
export function activeChips(filter: ExploreFilter): ActiveChip[] {
  const chips: ActiveChip[] = [];
  if (filter.genre !== null) {
    chips.push({
      key: "genre",
      label: genreChipLabel(filter.genre),
      remove: (current) => patchExplore(current, { genre: null }),
    });
  }
  if (filter.year !== null) {
    chips.push({
      key: "year",
      label: yearChipLabel(filter.year),
      remove: (current) => patchExplore(current, { year: null }),
    });
  }
  if (filter.rating !== null) {
    chips.push({
      key: "rating",
      label: ratingChipLabel(filter.rating),
      remove: (current) => patchExplore(current, { rating: null }),
    });
  }
  return chips;
}
