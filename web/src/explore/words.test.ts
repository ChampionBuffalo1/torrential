import { expect, test } from "bun:test";
import { DEFAULT_EXPLORE, type ExploreFilter } from "./query";
import {
  emptyBody,
  emptyExplore,
  emptyHeading,
  emptySearchCopy,
  exploreEndLine,
  exploreHeading,
  filterCount,
  filterCountWords,
  INCOGNITO_HOME,
} from "./words";

const filter = (change: Partial<ExploreFilter>): ExploreFilter => ({ ...DEFAULT_EXPLORE, ...change });

test("result headings match the approved strings", () => {
  expect(exploreHeading(DEFAULT_EXPLORE)).toBe("Popular films and shows");
  expect(exploreHeading(filter({ type: "movies", genre: "Sci-Fi", year: 2024, rating: 7 }))).toBe(
    "Sci-Fi films from 2024, rated 7 and up",
  );
  expect(exploreHeading(filter({ type: "shows", genre: "Drama", year: 2023, sort: "featured" }))).toBe(
    "Featured drama shows from 2023",
  );
  expect(exploreHeading(filter({ type: "movies", genre: "Western", year: 2026, rating: 8 }))).toBe(
    "Western films from 2026, rated 8 and up",
  );
});

test("result headings cover type, sort, genre case and rating without a year", () => {
  expect(exploreHeading(filter({ type: "all", genre: "Western", year: 2026, rating: 8 }))).toBe(
    "Western films and shows from 2026, rated 8 and up",
  );
  expect(exploreHeading(filter({ type: "movies", sort: "new" }))).toBe("New films");
  expect(exploreHeading(filter({ type: "shows" }))).toBe("Popular shows");
  expect(exploreHeading(filter({ type: "shows", sort: "featured" }))).toBe("Featured shows");
  expect(exploreHeading(filter({ type: "all", genre: "Action" }))).toBe("Action films and shows");
  expect(exploreHeading(filter({ type: "all", genre: "Action", sort: "new" }))).toBe("New action films and shows");
  expect(exploreHeading(filter({ type: "movies", genre: "Sci-Fi", rating: 7 }))).toBe("Sci-Fi films rated 7 and up");
  expect(exploreHeading(filter({ type: "all", year: 2024 }))).toBe("Films and shows from 2024");
  expect(exploreHeading(filter({ type: "shows", year: 2023, sort: "featured" }))).toBe("Featured shows from 2023");
});

test("the empty state copy matches the approved Western 2026 rated 8+ artboard", () => {
  const answer = emptyExplore(filter({ type: "movies", genre: "Western", year: 2026, rating: 8 }));
  expect(answer).toEqual({
    heading: "No westerns from 2026 rated 8 and up",
    body: "Nothing in Cinemeta’s Popular list fits all three filters. Remove one, or clear them all.",
    remove: { key: "rating", label: "Remove “Rated 8+”" },
    clear: "Clear all filters",
  });
});

test("the empty state builder follows sort, filter count, type and pluralization", () => {
  expect(emptyExplore(filter({ type: "shows", genre: "Drama", year: 2023, sort: "featured" }))).toEqual({
    heading: "No drama shows from 2023",
    body: "Nothing in Cinemeta’s Featured list fits both filters. Remove one, or clear them all.",
    remove: { key: "year", label: "Remove “2023”" },
    clear: "Clear all filters",
  });
  expect(emptyExplore(filter({ type: "all", genre: "Comedy", year: 2024, rating: 6, sort: "new" }))).toEqual({
    heading: "No comedies from 2024 rated 6 and up",
    body: "Nothing in Cinemeta’s New list fits all three filters. Remove one, or clear them all.",
    remove: { key: "rating", label: "Remove “Rated 6+”" },
    clear: "Clear all filters",
  });
  expect(emptyExplore(filter({ genre: "Action" }))).toEqual({
    heading: "No actions",
    body: "Nothing in Cinemeta’s Popular list fits this filter. Remove one, or clear them all.",
    remove: { key: "genre", label: "Remove “Action”" },
    clear: "Clear all filters",
  });
  expect(emptyHeading(filter({ type: "movies", genre: "Documentary", year: 2020 }))).toBe("No documentaries from 2020");
  expect(emptyHeading(filter({ type: "shows", rating: 7 }))).toBe("No shows rated 7 and up");
  expect(emptyHeading(filter({ type: "movies" }))).toBe("No films");
  expect(emptyBody(filter({ type: "movies", sort: "new" }))).toBe(
    "Nothing in Cinemeta’s New list came back. Try again, or clear the filters.",
  );
  expect(emptyExplore(filter({ type: "movies", sort: "new" })).remove).toBeNull();
});

test("the filter count and its words follow the genres, years and ratings set", () => {
  expect(filterCount(DEFAULT_EXPLORE)).toBe(0);
  expect(filterCount(filter({ type: "shows", sort: "new", genre: "Drama" }))).toBe(1);
  expect(filterCount(filter({ genre: "Drama", year: 2023 }))).toBe(2);
  expect(filterCount(filter({ genre: "Drama", year: 2023, rating: 8 }))).toBe(3);
  expect([filterCountWords(1), filterCountWords(2), filterCountWords(3)]).toEqual([
    "this filter",
    "both filters",
    "all three filters",
  ]);
});

test("the list end line says results are cut short when truncated or stale", () => {
  expect(exploreEndLine(false, false)).toBe("That’s everything for these filters.");
  expect(exploreEndLine(true, false)).toBe("Showing the first matches. Narrow the filters to see more.");
  expect(exploreEndLine(false, true)).toBe("Showing the first matches. Narrow the filters to see more.");
});

test("incognito keeps the Home wording and the search empty copy matches the gallery", () => {
  expect(INCOGNITO_HOME).toEqual({
    lead: "Incognito.",
    body: "Continue watching is hidden and nothing you play is remembered. Saved and discovery stay.",
  });
  expect(INCOGNITO_HOME.body).not.toContain("trending");
  expect(emptySearchCopy("Pioneer Two")).toEqual({
    title: "No film or show called “Pioneer Two”",
    body: "Cinemeta lists nothing by that name. Try fewer words, or search the torrent sites directly.",
    torrents: "Search torrents for “Pioneer Two”",
    explore: "Open Explore",
  });
});
