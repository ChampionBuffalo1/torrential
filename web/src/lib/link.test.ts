import { expect, test } from "bun:test";
import { parseLink } from "./link";

const HASH = "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c";

test("a magnet link names its torrent, size, trackers and infohash", () => {
  const link = `magnet:?xt=urn:btih:${HASH.toUpperCase()}&dn=Big.Buck.Bunny.2008.1080p.BluRay.x264&xl=724566016&tr=udp%3A%2F%2Fa%3A1337&tr=udp%3A%2F%2Fb%3A80`;
  expect(parseLink(` ${link} `)).toEqual({
    kind: "magnet",
    hash: HASH,
    name: "Big.Buck.Bunny.2008.1080p.BluRay.x264",
    size: 724566016,
    trackers: 2,
  });
});

test("a magnet's base32 infohash reads as hex", () => {
  expect(parseLink("magnet:?xt=urn:btih:3WBFL3G4PSSV7MF37AJSHWDQMLNR63I4")).toEqual({
    kind: "magnet",
    hash: HASH,
    name: null,
    size: null,
    trackers: 0,
  });
});

test("a v2 magnet reads by its digest", () => {
  const digest = "a".repeat(64);
  expect(parseLink(`magnet:?xt=urn:btmh:1220${digest}&dn=Sintel`)).toEqual({
    kind: "magnet",
    hash: digest,
    name: "Sintel",
    size: null,
    trackers: 0,
  });
});

test("a bare infohash and a .torrent URL are links too", () => {
  expect(parseLink(HASH.toUpperCase())).toEqual({ kind: "infohash", hash: HASH });
  expect(parseLink("https://example.org/files/Sintel%202010.torrent?key=1")).toEqual({
    kind: "url",
    file: "Sintel 2010.torrent",
    host: "example.org",
  });
});

test("anything else is not a link", () => {
  for (const text of [
    "",
    "sintel",
    "magnet:?dn=Sintel",
    `magnet:?xt=urn:btih:${HASH.slice(1)}`,
    "ftp://example.org/a.torrent",
    "https://example.org/a.mkv",
    HASH.slice(1),
  ]) {
    expect([text, parseLink(text)]).toEqual([text, null]);
  }
});
