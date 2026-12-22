import { describe, expect, test } from "bun:test";
import type { Release, SearchResult } from "../api";
import { languageChosen, readable, seedCount, seedSources } from "./release";

describe("readable", () => {
  test("a scene name reads as its title over its tags", () => {
    expect(readable("Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GROUP.mkv")).toEqual({
      title: "Night of the Living Dead",
      tags: "1968 1080p BluRay x264-GROUP",
    });
  });

  test("a year in parentheses keeps neither parenthesis", () => {
    expect(readable("Sintel (2010)")).toEqual({ title: "Sintel", tags: "2010" });
    expect(readable("Night of the Living Dead (1968) [1080p]")).toEqual({
      title: "Night of the Living Dead",
      tags: "1968 [1080p]",
    });
  });

  test("a title that ends in a period before its tags drops the period", () => {
    expect(readable("Sintel. 2010.1080p")).toEqual({ title: "Sintel", tags: "2010.1080p" });
  });

  test("a name with no tags is all title", () => {
    expect(readable("sintel")).toEqual({ title: "sintel", tags: "" });
  });
});

describe("seeds", () => {
  const release = (extra: Partial<Release>): Release => ({
    id: "37db31ee991d224c2a03f14d9b61e8d6763490f2",
    name: "Avengers Endgame.2019.1080p.HDRip.X264.AC3-EVO",
    size: null,
    seeders: 1,
    leechers: null,
    published: null,
    category: "video",
    quality: { resolution: "1080p", codec: "h264", hdr: false },
    flags: [],
    sources: ["knaben", "apibay"],
    magnet: null,
    torrent_url: null,
    info_url: null,
    seeds: [
      { indexer: "kickasstorrents", seeders: 1105 },
      { indexer: "apibay", seeders: 1 },
    ],
    ...extra,
  });

  test("a live count is counted, and an indexer's count is reported", () => {
    expect(seedCount(release({ live: { from: "trackers", seeders: 12, leechers: 3 }, seeders: 12 }))).toEqual({
      kind: "counted",
      count: "12",
    });
    expect(seedCount(release({ live: { from: "dht", peers: 40 }, seeders: 40 }))).toEqual({
      kind: "counted",
      count: "40",
    });
    expect(seedCount(release({ seeders: 1105 }))).toEqual({ kind: "reported", count: "1,105" });
    expect(seedCount(release({ live: { from: "unreachable" }, seeders: 9 }))).toEqual({ kind: "silent", count: "9" });
    expect(seedCount(release({ seeds: undefined, seeders: 7 }))).toEqual({ kind: "reported", count: "7" });
    expect(seedCount(release({ seeds: undefined, seeders: null }))).toEqual({ kind: "reported", count: "–" });
  });

  test("each count names where it came from", () => {
    expect(seedSources(release({ live: { from: "trackers", seeders: 1, leechers: 0 } }))).toBe(
      "1 live from its trackers\n1105 by kickasstorrents\n1 by apibay",
    );
  });
});

describe("languageChosen", () => {
  const result = (query: unknown): SearchResult => ({
    query,
    releases: [],
    total: 0,
    hidden_adult: 0,
    sources: [],
    elapsed_ms: 0,
  });

  test("a language preference is reported when set", () => {
    expect(languageChosen(result({ profile: { preferences: { language: "ml" } } }))).toBe(true);
  });

  test("no language preference is reported when unset", () => {
    expect(languageChosen(result({ profile: { preferences: {} } }))).toBe(false);
    expect(languageChosen(result({}))).toBe(false);
  });

  test("a null result has no language preference", () => {
    expect(languageChosen(null)).toBe(false);
  });
});
