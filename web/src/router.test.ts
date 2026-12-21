import { expect, test } from "bun:test";
import { DEFAULT_EXPLORE } from "./explore/query";
import {
  analyticsPath,
  analyticsView,
  parseRoute,
  playedPath,
  playedView,
  playingPath,
  playingView,
  screensPath,
  screensView,
  titlePath,
} from "./router";

const search = (path: string) => new URL(path, "http://torrential.test").searchParams;

test("the overview opens on 30 days and 7 days of plays", () => {
  expect(parseRoute("/admin")).toEqual({ page: "admin", range: "30d", plays: "7d" });
  expect(analyticsView(search("/admin"))).toEqual({ range: "30d", plays: "7d" });
  expect(analyticsPath({ range: "30d", plays: "7d" })).toBe("/admin");
});

test("each range on the overview is kept, and a bad one falls back", () => {
  expect(parseRoute("/admin?range=24h&plays=24h")).toEqual({ page: "admin", range: "24h", plays: "24h" });
  expect(parseRoute("/admin?range=7d")).toEqual({ page: "admin", range: "7d", plays: "7d" });
  expect(parseRoute("/admin?plays=90d")).toEqual({ page: "admin", range: "30d", plays: "90d" });
  expect(parseRoute("/admin?range=year&plays=4w")).toEqual({ page: "admin", range: "30d", plays: "7d" });
  expect(parseRoute("/admin?range=")).toEqual({ page: "admin", range: "30d", plays: "7d" });
  expect(analyticsPath({ range: "24h", plays: "24h" })).toBe("/admin?range=24h&plays=24h");
  expect(analyticsPath({ range: "7d", plays: "7d" })).toBe("/admin?range=7d");
});

test("Playing now keeps its search and state, falling back from a bad state", () => {
  expect(parseRoute("/admin/playing")).toEqual({ page: "playing", query: "", kind: "all" });
  expect(parseRoute("/admin/playing?q=Ava&kind=buffering")).toEqual({
    page: "playing",
    query: "Ava",
    kind: "buffering",
  });
  expect(playingView(search("/admin/playing?kind=paused"))).toEqual({ query: "", kind: "paused" });
  expect(playingView(search("/admin/playing?kind=stopped"))).toEqual({ query: "", kind: "all" });
  expect(playingView(search("/admin/playing?q="))).toEqual({ query: "", kind: "all" });
  expect(playingPath({ query: "Ava", kind: "paused" })).toBe("/admin/playing?q=Ava&kind=paused");
  expect(playingPath()).toBe("/admin/playing");
});

test("What was played keeps its range and search, open on 7 days", () => {
  expect(parseRoute("/admin/played")).toEqual({ page: "played", range: "7d", query: "" });
  expect(parseRoute("/admin/played?range=24h&q=dune")).toEqual({
    page: "played",
    range: "24h",
    query: "dune",
  });
  expect(playedView(search("/admin/played?range=30d"))).toEqual({ range: "30d", query: "" });
  expect(playedView(search("/admin/played?range=year"))).toEqual({ range: "7d", query: "" });
  expect(playedView(search("/admin/played?range="))).toEqual({ range: "7d", query: "" });
  expect(playedPath({ range: "24h", query: "dune" })).toBe("/admin/played?range=24h&q=dune");
  expect(playedPath()).toBe("/admin/played");
});

test("Signed in keeps its search, and an encoded space survives the round trip", () => {
  expect(parseRoute("/admin/screens")).toEqual({ page: "screens", query: "" });
  expect(parseRoute("/admin/screens?q=Chlo%C3%A9%20Ng")).toEqual({ page: "screens", query: "Chloé Ng" });
  expect(screensView(search("/admin/screens?q="))).toEqual({ query: "" });
  expect(screensPath("Ava Ng")).toBe("/admin/screens?q=Ava+Ng");
  expect(screensPath()).toBe("/admin/screens");
});

test("people stays on its old address and an unknown admin subpath is missing", () => {
  expect(parseRoute("/admin/people")).toEqual({ page: "people" });
  expect(parseRoute("/admin/notes")).toEqual({ page: "missing" });
  expect(parseRoute("/admin/playing/now")).toEqual({ page: "missing" });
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
    filter: { type: "shows", genre: "Sci-Fi", year: 2024, rating: 7, sort: "featured" },
  });
  expect(parseRoute("/explore/movies")).toEqual({ page: "missing" });
});
