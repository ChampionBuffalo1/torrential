import type { Release, Resolution, SearchResult } from "../api";
import { bytes } from "./format";
import { languageName } from "./language";

const VIDEO_FILE = /\.(mkv|mp4|m4v|mov|webm|avi|ts|m2ts|wmv|mpg|mpeg|ogv)$/i;
/** Where a release name stops being the title: a year, an episode, or a resolution. */
const TAGS = /(?<=[\s.(\[-])(?:(?:19|20)\d{2}(?=[\s.)\]]|$)|S\d{1,2}(?:E\d{1,3})?\b|\d{3,4}p\b|4k\b|uhd\b|complete\b)/i;
const CLOSING: Record<string, string> = { "(": ")", "[": "]" };

export interface ReadableName {
  /** The words before the first tag: `Night of the Living Dead`. */
  title: string;
  /** The tags that follow: `1968 1080p BluRay x264-GROUP`. Empty when the name has none. */
  tags: string;
}

/** Splits a release or file name into the title a person reads and the tags that describe the encode. */
export function readable(name: string): ReadableName {
  const base = name.replace(VIDEO_FILE, "");
  // Scene names use dots or underscores for spaces. A name that already has spaces keeps its punctuation.
  const spaced = /\s/.test(base) ? base : base.replace(/[._]+/g, " ");
  const cut = TAGS.exec(spaced);
  if (!cut || cut.index === 0) return { title: spaced.trim(), tags: "" };
  const before = spaced.slice(0, cut.index);
  const title = before.replace(/[\s.([\-]+$/, "");
  // A year in brackets, as in `Sintel (2010)`, opens in the title and closes in the tags.
  const closing = CLOSING[before.trimEnd().at(-1) ?? ""];
  const after = spaced.slice(cut.index);
  const tags = (closing ? after.replace(closing, "") : after).replace(/^[\s)\]]+|[\s([]+$/g, "");
  return title ? { title, tags } : { title: spaced.trim(), tags: "" };
}

/** A release the player can try: tagged as video, or untagged but named like one. */
export function isVideo(release: Release): boolean {
  if (release.category) return release.category === "video";
  return release.quality.resolution !== null || release.quality.codec !== null;
}

export const RESOLUTIONS: Record<Resolution, string> = { sd: "SD", "720p": "720p", "1080p": "1080p", "2160p": "4K" };

/** The languages a source's name says it has, such as `Malayalam` or `Hindi, Tamil and more`. Null when it does not say. */
export function spokenIn({ spoken }: Pick<Release, "spoken">): string | null {
  if (!spoken || (spoken.languages.length === 0 && !spoken.several)) return null;
  const names = spoken.languages.map(languageName);
  if (names.length === 0) return "Several languages";
  return names.join(", ") + (spoken.several && names.length === 1 ? " and more" : "");
}

export function languageChosen(result: SearchResult | null): boolean {
  const query = result?.query;
  if (typeof query !== "object" || query === null) return false;
  const profile = (query as { profile?: unknown }).profile;
  if (typeof profile !== "object" || profile === null) return false;
  const preferences = (profile as { preferences?: unknown }).preferences;
  if (typeof preferences !== "object" || preferences === null) return false;
  const language = (preferences as { language?: unknown }).language;
  return typeof language === "string" && language.length > 0;
}

/** What tells one source of a title from another in a few words: `Malayalam · 1080p`, or its size when its name says neither. */
export function sourceName(release: Release): string {
  const { resolution } = release.quality;
  const facts = [spokenIn(release), resolution && RESOLUTIONS[resolution]].filter(Boolean);
  if (facts.length === 0 && release.size !== null) facts.push(bytes(release.size));
  return facts.join(" · ") || readable(release.name).title;
}

export function isVideoFile(path: string): boolean {
  return VIDEO_FILE.test(path) && !path.split("/").some((part) => /^sample/i.test(part));
}

export function fileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** How far a seed count can be trusted: counted from the swarm just now, listed by the sites, or listed but silent when
 * counted. */
export type SeedKind = "counted" | "reported" | "silent";

/** A release's seeders and how they were learned. A dash when nobody knows. */
export function seedCount(release: Release): { kind: SeedKind; count: string } {
  const live =
    release.live?.from === "trackers" ? release.live.seeders : release.live?.from === "dht" ? release.live.peers : null;
  if (live !== null) return { kind: "counted", count: live.toLocaleString("en") };
  const count = release.seeders === null ? "–" : release.seeders.toLocaleString("en");
  if (release.live?.from === "unreachable") return { kind: "silent", count };
  return { kind: "reported", count };
}

/** Where a release's seed counts come from, one per line. */
export function seedSources(release: Release): string {
  const live = (() => {
    switch (release.live?.from) {
      case "trackers":
        return `${release.live.seeders} live from its trackers`;
      case "dht":
        return `${release.live.peers} peers live on the DHT`;
      case "unreachable":
        return "No tracker or DHT answered just now";
      default:
        return null;
    }
  })();
  const reported = (release.seeds ?? []).map((c) => `${c.seeders} by ${c.indexer}`);
  const lines = [live, ...reported].filter((line) => line !== null);
  return lines.length ? lines.join("\n") : "Seeders: peers that have the whole torrent";
}
