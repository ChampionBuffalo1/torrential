import { expect, test } from "bun:test";
import type { EpisodeInfo, Season } from "../api";
import { cadence, cardFacts, episodeTotal, finaleOf, placesLabel, seasonSpan, statusNote } from "./words";

test("card facts show the year, that a title is a series, and its rating when it has one", () => {
  expect(cardFacts({ id: "tt1", kind: "film", name: "Arrival", year: 2016, rating: 7.9 })).toBe("2016 · ★ 7.9");
  expect(cardFacts({ id: "tt2", kind: "series", name: "Severance", year: 2022, rating: 8.7 })).toBe(
    "2022 · Series · ★ 8.7",
  );
  expect(cardFacts({ id: "tt3", kind: "film", name: "Unknown", year: null, rating: null })).toBe("");
  expect(cardFacts({ id: "tt4", kind: "film", name: "Young", year: 2027, rating: null })).toBe("2027");
});

test("the country row is singular for one place and plural otherwise", () => {
  expect(placesLabel(["United States"])).toBe("Country");
  expect(placesLabel(["United Kingdom", "France", "United States"])).toBe("Countries");
});

/** A Cinemeta air date in UTC, at the 08:00 the saved responses use. */
const at = (month: number, day: number, year = 2026): number => Date.UTC(year, month - 1, day, 8) / 1000;

function episode(season: number, number: number, aired: number | null, now: number): EpisodeInfo {
  return {
    name: `Episode ${number}`,
    aired,
    has_aired: aired !== null && aired <= now,
    overview: null,
    thumbnail: false,
    season,
    episode: number,
  };
}

function seasonOf(number: number, dates: Array<number | null>, now: number): Season {
  return { number, episodes: dates.map((aired, index) => episode(number, index + 1, aired, now)) };
}

const STAR_CITY_NOW = at(12, 20);
const STAR_CITY_DATES = [at(5, 29), at(5, 29), at(6, 5), at(6, 12), at(6, 19), at(6, 26), at(7, 3), at(7, 10)];
const starCity = {
  seasons: [seasonOf(1, STAR_CITY_DATES, STAR_CITY_NOW)],
  status: "continuing" as const,
  runtime_min: 60,
};

test("Star City's finished first season shows its span, finale, cadence, total and complete note", () => {
  expect(seasonSpan(starCity.seasons[0]!)).toBe("8 episodes · 29 May to 10 Jul 2026");
  expect(finaleOf(starCity, 1, STAR_CITY_NOW)).toBe(8);
  expect(statusNote(starCity, STAR_CITY_NOW)).toBe("season 1 complete");
  expect(cadence(starCity)).toBe("Weekly, Fridays");
  expect(episodeTotal(starCity)).toBe("8 · about 1h");
});

test("a continuing season is done 14 days after its last episode, or at once when ended", () => {
  const last = at(6, 1);
  const episodes = seasonOf(1, [last], last + 30 * 86_400);
  const continuing = { seasons: [episodes], status: "continuing" as const };
  expect(finaleOf(continuing, 1, last + 13 * 86_400)).toBeNull();
  expect(statusNote(continuing, last + 13 * 86_400)).toBeNull();
  expect(finaleOf(continuing, 1, last + 14 * 86_400)).toBe(1);
  expect(statusNote(continuing, last + 14 * 86_400)).toBe("season 1 complete");

  const ended = { seasons: [episodes], status: "ended" as const };
  expect(finaleOf(ended, 1, last + 86_400)).toBe(1);
  expect(statusNote(ended, last + 86_400)).toBe("season 1 complete");
});

test("an announced-only season has no finale, and the next dated episode is noted", () => {
  const now = at(7, 20);
  const page = {
    seasons: [seasonOf(1, STAR_CITY_DATES, now), seasonOf(2, [at(8, 1)], now)],
    status: "continuing" as const,
  };
  expect(finaleOf(page, 1, now)).toBe(8);
  expect(finaleOf(page, 2, now)).toBeNull();
  expect(statusNote(page, now)).toBe("next episode 1 Aug 2026");
});

test("the season subtitle covers one episode, one date, undated episodes and the year boundary", () => {
  const single = { number: 1, episodes: [episode(1, 1, at(5, 29), 0)] };
  expect(seasonSpan(single)).toBe("1 episode · 29 May 2026");
  const sameDate = { number: 1, episodes: [episode(1, 1, at(5, 29), 0), episode(1, 2, at(5, 29), 0)] };
  expect(seasonSpan(sameDate)).toBe("2 episodes · 29 May 2026");
  const undated = {
    number: 1,
    episodes: [episode(1, 1, at(5, 29), 0), episode(1, 2, at(6, 5), 0), episode(1, 3, null, 0)],
  };
  expect(seasonSpan(undated)).toBe("3 episodes · from 29 May 2026");
  const sameDateUndated = {
    number: 1,
    episodes: [episode(1, 1, at(5, 29), 0), episode(1, 2, at(5, 29), 0), episode(1, 3, null, 0)],
  };
  expect(seasonSpan(sameDateUndated)).toBe("3 episodes · from 29 May 2026");
  const none = { number: 1, episodes: [episode(1, 1, null, 0), episode(1, 2, null, 0)] };
  expect(seasonSpan(none)).toBe("2 episodes");
  const acrossYears = {
    number: 1,
    episodes: [episode(1, 1, at(12, 30, 2025), 0), episode(1, 2, at(1, 6, 2026), 0)],
  };
  expect(seasonSpan(acrossYears)).toBe("2 episodes · 30 Dec 2025 to 6 Jan 2026");
});

test("the cadence names a weekly weekday, says all at once for one date, and is hidden otherwise", () => {
  const now = at(12, 20);
  expect(cadence({ seasons: [seasonOf(1, [at(5, 1), at(5, 8), at(5, 15)], now)] })).toBe("Weekly, Fridays");
  expect(cadence({ seasons: [seasonOf(1, [at(5, 1), at(5, 1)], now)] })).toBe("All at once");
  expect(cadence({ seasons: [seasonOf(1, [at(5, 1), at(5, 4)], now)] })).toBeNull();
});

test("the episode total counts regular episodes and adds the runtime when there is one", () => {
  const now = at(12, 20);
  const base = {
    seasons: [seasonOf(0, [at(1, 1)], now), seasonOf(1, [at(5, 29), at(6, 5)], now)],
    runtime_min: 45,
  };
  expect(episodeTotal(base)).toBe("2 · about 45m");
  expect(episodeTotal({ ...base, runtime_min: null })).toBe("2");
  expect(episodeTotal({ ...base, seasons: [seasonOf(0, [at(1, 1)], now), seasonOf(1, [], now)] })).toBeNull();
});

test("specials are never a finale and do not make a regular season done", () => {
  const now = at(12, 20);
  const page = {
    seasons: [seasonOf(0, [at(1, 1)], now), seasonOf(1, [at(12, 15)], now)],
    status: "continuing" as const,
  };
  expect(finaleOf(page, 0, now)).toBeNull();
  expect(finaleOf(page, 1, now)).toBeNull();
  expect(finaleOf(page, 1, at(12, 29))).toBe(1);
});
