import { expect, test } from "bun:test";
import { cardFacts } from "./words";

test("card facts show the year, that a title is a series, and its rating when it has one", () => {
  expect(cardFacts({ id: "tt1", kind: "film", name: "Arrival", year: 2016, rating: 7.9 })).toBe("2016 · ★ 7.9");
  expect(cardFacts({ id: "tt2", kind: "series", name: "Severance", year: 2022, rating: 8.7 })).toBe(
    "2022 · Series · ★ 8.7",
  );
  expect(cardFacts({ id: "tt3", kind: "film", name: "Unknown", year: null, rating: null })).toBe("");
  expect(cardFacts({ id: "tt4", kind: "film", name: "Young", year: 2027, rating: null })).toBe("2027");
});
