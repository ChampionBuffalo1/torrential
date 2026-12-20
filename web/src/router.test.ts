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

test("an address's title path is unchanged without explore entry and appends from=explore only when asked", () => {
  expect(titlePath("tt0903747")).toBe("/title/tt0903747");
  expect(titlePath("tt0903747", {})).toBe("/title/tt0903747");
  expect(titlePath("tt0903747", { season: 3, sources: "tt0903747:3:5" })).toBe(
    "/title/tt0903747?season=3&sources=tt0903747%3A3%3A5",
  );
  expect(titlePath("tt0903747", { from: "explore" })).toBe("/title/tt0903747?from=explore");
  expect(titlePath("tt0903747", { season: 2, sources: "tt0903747:2:1", from: "explore" })).toBe(
    "/title/tt0903747?season=2&sources=tt0903747%3A2%3A1&from=explore",
  );
});

test("a title route opens the explore entry only for exactly from=explore", () => {
  const title = (href: string) => {
    const route = parseRoute(href);
    if (route.page !== "title") throw new Error(`not a title: ${href}`);
    return route;
  };
  expect(title("/title/tt0903747?from=explore").entry).toBe("explore");
  expect(title("/title/tt0903747?season=2&from=explore").entry).toBe("explore");
  expect(title("/title/tt0903747").entry).toBe("default");
  expect(title("/title/tt0903747?from=EXPLORE").entry).toBe("default");
  expect(title("/title/tt0903747?from=home").entry).toBe("default");
  expect(title("/title/tt0903747?from=explore2").entry).toBe("default");
});

test("an explore address parses to its filter and an unknown subpath is missing", () => {
  expect(parseRoute("/explore")).toEqual({ page: "explore", filter: DEFAULT_EXPLORE });
  expect(parseRoute("/explore?type=shows&genre=sci-fi&year=2024&rating=7&sort=featured")).toEqual({
    page: "explore",
    filter: { type: "shows", genre: "Sci-Fi", year: 2024, rating: 7, sort: "featured" },
  });
  expect(parseRoute("/explore/movies")).toEqual({ page: "missing" });
});
