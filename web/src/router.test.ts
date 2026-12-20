import { expect, test } from "bun:test";
import { DEFAULT_EXPLORE } from "./explore/query";
import { adminPath, adminView, parseRoute, titlePath } from "./router";

const view = (path: string) => adminView(new URL(path, "http://torrential.test").searchParams);

test("the Activity page opens on everyone and 30 days", () => {
  expect(view("/admin")).toEqual({ person: null, range: "30d" });
  expect(adminPath({ person: null, range: "30d" })).toBe("/admin");
});

test("a person and a range in the address open the same view", () => {
  for (const shown of [
    { person: "Ava", range: "90d" },
    { person: null, range: "7d" },
    { person: "Ben Ng", range: "year" },
    { person: "Chloé&co", range: "30d" },
  ] as const) {
    expect(view(adminPath(shown))).toEqual(shown);
  }
  expect(adminPath({ person: "Ava", range: "90d" })).toBe("/admin?person=Ava&range=90d");
});

test("an older address's 4 and 12 weeks open 30 and 90 days, and an unknown range 30 days", () => {
  expect(view("/admin?range=4w").range).toBe("30d");
  expect(view("/admin?range=12w").range).toBe("90d");
  expect(view("/admin?range=year").range).toBe("year");
  expect(view("/admin?range=2w").range).toBe("30d");
  expect(view("/admin?person=").person).toBeNull();
});

test("a title path keeps its season and source", () => {
  expect(titlePath("tt0903747")).toBe("/title/tt0903747");
  expect(titlePath("tt0903747", {})).toBe("/title/tt0903747");
  expect(titlePath("tt0903747", { season: 3, sources: "tt0903747:3:5" })).toBe(
    "/title/tt0903747?season=3&sources=tt0903747%3A3%3A5",
  );
});

test("an explore address parses to its filter and an unknown subpath is missing", () => {
  expect(parseRoute("/explore")).toEqual({ page: "explore", filter: DEFAULT_EXPLORE });
  expect(parseRoute("/explore?type=shows&genre=sci-fi&year=2024&rating=7&sort=featured")).toEqual({
    page: "explore",
    filter: { type: "shows", genre: "Sci-Fi", year: { from: 2024, to: 2024 }, rating: 7, sort: "featured" },
  });
  expect(parseRoute("/explore?year=2020-2024")).toEqual({
    page: "explore",
    filter: { ...DEFAULT_EXPLORE, year: { from: 2020, to: 2024 } },
  });
  expect(parseRoute("/explore/movies")).toEqual({ page: "missing" });
});
