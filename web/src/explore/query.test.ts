import { expect, test } from "bun:test";
import type { CatalogItem } from "../wire";
import {
  activeChips,
  DEFAULT_EXPLORE,
  equalExplore,
  exploreKey,
  explorePath,
  exploreSearch,
  FIRST_YEAR,
  GENRES,
  parseExploreSearch,
  parseYearRange,
  patchExplore,
  pickGenreArt,
  sameYearRange,
  TOP_GENRES,
  topGenres,
  type YearRange,
  yearRangeLabel,
  yearRangeParam,
  yearSpanOf,
  yearSpans,
} from "./query";

const title = (id: string, genres: string[]): CatalogItem => ({
  id,
  kind: "film",
  name: id,
  year: 2024,
  rating: 7,
  genres,
});

const parse = (path: string) => parseExploreSearch(new URL(path, "http://torrential.test").searchParams);
const year = (from: number, to = from): YearRange => ({ from, to });

test("the defaults name the bare explore page and the top genres keep their order", () => {
  expect(explorePath(DEFAULT_EXPLORE)).toBe("/explore");
  expect(exploreSearch(DEFAULT_EXPLORE)).toBe("");
  expect(TOP_GENRES).toEqual(["Action", "Comedy", "Drama", "Horror", "Sci-Fi"]);
  expect(GENRES).toEqual([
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
  ]);
});

test("years build five-year spans newest first, aligned to multiples of five and capped at the newest year", () => {
  const yearsList = Array.from({ length: 2026 - FIRST_YEAR + 1 }, (_, at) => 2026 - at);
  const spans = yearSpans(yearsList);
  expect(spans.slice(0, 3)).toEqual([
    { from: 2025, to: 2026, years: [2026, 2025] },
    { from: 2020, to: 2024, years: [2024, 2023, 2022, 2021, 2020] },
    { from: 2015, to: 2019, years: [2019, 2018, 2017, 2016, 2015] },
  ]);
  expect(spans[spans.length - 1]).toEqual({
    from: 1920,
    to: 1924,
    years: [1924, 1923, 1922, 1921, 1920],
  });
  expect(yearSpans([2026, 2025, 2024, 2020, 2019, 1920])).toEqual([
    { from: 2025, to: 2026, years: [2026, 2025] },
    { from: 2020, to: 2024, years: [2024, 2020] },
    { from: 2019, to: 2019, years: [2019] },
    { from: 1920, to: 1920, years: [1920] },
  ]);
  expect(yearSpans([])).toEqual([]);
  expect(yearSpanOf(spans, year(2013))).toEqual({ from: 2010, to: 2014, years: [2014, 2013, 2012, 2011, 2010] });
  expect(yearSpanOf(spans, year(2020, 2024))).toEqual({
    from: 2020,
    to: 2024,
    years: [2024, 2023, 2022, 2021, 2020],
  });
  expect(yearSpanOf(spans, null)).toBeNull();
});

test("year ranges parse and serialise single years and inclusive ranges", () => {
  expect(parseYearRange("2013", 2026)).toEqual(year(2013));
  expect(parseYearRange("2020-2024", 2026)).toEqual(year(2020, 2024));
  for (const bad of ["2024-2020", "1800-1900", "abc", "2020-", "-2020", "2020-24", "2024.5", "2027", ""]) {
    expect(parseYearRange(bad, 2026)).toBeNull();
  }
  expect(parseYearRange(null, 2026)).toBeNull();
  expect(yearRangeParam(year(2013))).toBe("2013");
  expect(yearRangeParam(year(2020, 2024))).toBe("2020-2024");
  expect(yearRangeLabel(null)).toBe("Any year");
  expect(yearRangeLabel(year(2013))).toBe("2013");
  expect(yearRangeLabel(year(2020, 2024))).toBe("2020–2024");
  expect(sameYearRange(year(2020, 2024), year(2020, 2024))).toBe(true);
  expect(sameYearRange(year(2020, 2024), year(2020))).toBe(false);
  expect(sameYearRange(null, null)).toBe(true);
  expect(sameYearRange(null, year(2020))).toBe(false);
});

test("the top genres rank approved genres by count, break ties by approved order, and fall back when sparse", () => {
  const items = [
    title("a", ["Sci-Fi", "Sci-Fi", "Thriller", "Reality-TV"]),
    title("b", ["Sci-Fi", "Action", "Reality-TV"]),
    title("c", ["Action", "Drama", "Thriller"]),
    title("d", ["Action", "Drama", "Crime"]),
    title("e", ["Drama", "Crime", "Thriller"]),
  ];
  expect(topGenres(items)).toEqual(["Action", "Drama", "Thriller", "Crime", "Sci-Fi"]);
  expect(topGenres([])).toEqual(["Action", "Comedy", "Drama", "Horror", "Sci-Fi"]);
  expect(topGenres([title("f", ["Horror", "Talk-Show"])])).toEqual(["Horror", "Action", "Comedy", "Drama", "Sci-Fi"]);
});

test("each genre picks the first title not already used by an earlier tile", () => {
  const shared = title("tt1", ["Action", "Sci-Fi"]);
  const pages = new Map([
    ["Action", [shared, title("tt2", ["Action"])]],
    ["Sci-Fi", [shared, title("tt3", ["Sci-Fi"])]],
    ["Drama", [shared]],
    ["Horror", []],
  ]);
  const art = pickGenreArt(["Action", "Sci-Fi", "Drama", "Comedy", "Horror"], pages);
  expect(Object.fromEntries(Object.entries(art).map(([genre, item]) => [genre, item.id]))).toEqual({
    Action: "tt1",
    "Sci-Fi": "tt3",
  });
  expect(pickGenreArt(["Action", "Drama"], pages)).toEqual({ Action: shared });
});

test("an explore path leaves out defaults and parses back to the same filter", () => {
  const filters = [
    DEFAULT_EXPLORE,
    { type: "movies", genre: "Sci-Fi", year: year(2024), rating: 7, sort: "popular" },
    { type: "shows", genre: "Drama", year: year(2020, 2024), rating: null, sort: "featured" },
    { type: "all", genre: null, year: null, rating: 8, sort: "new" },
  ] as const;
  expect(explorePath(filters[1])).toBe("/explore?type=movies&genre=Sci-Fi&year=2024&rating=7");
  expect(explorePath(filters[2])).toBe("/explore?type=shows&genre=Drama&year=2020-2024&sort=featured");
  expect(explorePath(filters[3])).toBe("/explore?rating=8&sort=new");
  for (const filter of filters) expect(parse(explorePath(filter))).toEqual(filter);
});

test("malformed explore values fall back to their defaults and genre names are canonicalized", () => {
  expect(parse("/explore?type=films&genre=Reality-TV&year=2024.5&rating=9&sort=top")).toEqual(DEFAULT_EXPLORE);
  expect(parse("/explore?genre=sci-fi&type=movies&sort=featured&rating=6")).toEqual({
    type: "movies",
    genre: "Sci-Fi",
    year: null,
    rating: 6,
    sort: "featured",
  });
  const current = new Date().getFullYear();
  expect(parse("/explore?year=2013").year).toEqual(year(2013));
  expect(parse("/explore?year=2020-2024").year).toEqual(year(2020, 2024));
  expect(parse(`/explore?year=${current}`).year).toEqual(year(current));
  expect(parse("/explore?year=1919").year).toBeNull();
  expect(parse("/explore?year=2024-2020").year).toBeNull();
  expect(parse("/explore?year=1800-1900").year).toBeNull();
  expect(parse(`/explore?year=${current + 1}`).year).toBeNull();
  expect(parse("/explore?rating=5").rating).toBeNull();
  expect(parse("/explore?rating=0").rating).toBeNull();
  expect(parse("/explore?rating=7.0").rating).toBeNull();
  expect(parse("/explore?rating=07").rating).toBeNull();
  expect(parse("/explore?type=all&sort=popular")).toEqual(DEFAULT_EXPLORE);
});

test("patching clears a filter with null, keeps unspecified fields and does not change the original", () => {
  const base = { type: "movies", genre: "Sci-Fi", year: year(2024), rating: 7, sort: "featured" } as const;
  const next = patchExplore(base, { genre: null, rating: 8 });
  expect(next).toEqual({ type: "movies", genre: null, year: year(2024), rating: 8, sort: "featured" });
  expect(base.genre).toBe("Sci-Fi");
  expect(patchExplore(base, {})).toEqual(base);
  expect(patchExplore(base, { type: "shows", sort: "new" })).toEqual({
    type: "shows",
    genre: "Sci-Fi",
    year: year(2024),
    rating: 7,
    sort: "new",
  });
});

test("two filters are equal only when every field matches, and share a cache key", () => {
  const one = { type: "shows", genre: "Drama", year: year(2023), rating: null, sort: "featured" } as const;
  expect(equalExplore(one, { ...one, year: year(2023) })).toBe(true);
  expect(equalExplore(one, { ...one, year: year(2022) })).toBe(false);
  expect(equalExplore(one, { ...one, year: year(2020, 2023) })).toBe(false);
  expect(exploreKey(one)).toBe(exploreKey({ ...one, year: year(2023) }));
  expect(exploreKey(one)).not.toBe(exploreKey(DEFAULT_EXPLORE));
  expect(exploreKey(DEFAULT_EXPLORE)).toBe("");
});

test("active chips list genre, year and rating in order and each removes only itself", () => {
  const filter = { type: "movies", genre: "Sci-Fi", year: year(2020, 2024), rating: 7, sort: "popular" } as const;
  const chips = activeChips(filter);
  expect(chips.map((chip) => [chip.key, chip.label])).toEqual([
    ["genre", "Sci-Fi"],
    ["year", "2020–2024"],
    ["rating", "Rated 7+"],
  ]);
  expect(chips.map((chip) => chip.remove(filter))).toEqual([
    { ...filter, genre: null },
    { ...filter, year: null },
    { ...filter, rating: null },
  ]);
  expect(activeChips(DEFAULT_EXPLORE)).toEqual([]);
});
