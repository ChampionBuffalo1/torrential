import { expect, test } from "bun:test";
import { filmRailGenre } from "./rail";

test("a film's rail picks a stable approved genre from its own list", () => {
  const genres = ["Action", "Adventure", "Drama", "Musical"];
  expect(filmRailGenre("tt1", [])).toBeNull();
  expect(filmRailGenre("tt1", ["Musical"])).toBeNull();

  const picks = new Set<string | null>();
  for (let at = 0; at < 30; at += 1) {
    const id = `tt${at}`;
    const picked = filmRailGenre(id, genres);
    expect(picked).toBe(filmRailGenre(id, genres));
    expect(["Action", "Adventure", "Drama"]).toContain(picked);
    picks.add(picked);
  }
  expect(picks.size).toBeGreaterThan(1);
});
