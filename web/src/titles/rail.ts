import { GENRES } from "../explore/query";

/** A stable pseudo-random pick from a film's approved genres, keyed by its ID. */
export function filmRailGenre(id: string, genres: readonly string[]): string | null {
  const approved = genres.filter((genre) => GENRES.includes(genre));
  if (approved.length === 0) return null;
  return approved[hash(id) % approved.length] ?? null;
}

function hash(text: string): number {
  let value = 2166136261;
  for (let at = 0; at < text.length; at += 1) {
    value ^= text.charCodeAt(at);
    value = Math.imul(value, 16777619);
  }
  return value >>> 0;
}
