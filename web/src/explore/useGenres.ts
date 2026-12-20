import { useEffect, useState } from "react";
import { type CatalogItem, type CatalogPage, type CatalogType, explore } from "../api";
import { afterPaint } from "../lib/idle";
import { DEFAULT_EXPLORE, exploreKey, patchExplore, pickGenreArt, TOP_GENRES, topGenres } from "./query";
import { cachedExplore, firstExplorePage, warmExplore } from "./useExplore";

export interface GenreRow {
  genres: string[];
  art: Record<string, CatalogItem>;
}

const FALLBACK: GenreRow = { genres: [...TOP_GENRES], art: {} };
export const GENRE_SAMPLE_SIZE = 24;
const SAMPLE_PAGES = 2;

interface Pending {
  controller: AbortController;
  promise: Promise<GenreRow | null>;
  waiting: number;
}

const rows = new Map<CatalogType, GenreRow>();
const pending = new Map<CatalogType, Pending>();

async function loadGenreRow(type: CatalogType, signal: AbortSignal): Promise<GenreRow | null> {
  const filter = { ...DEFAULT_EXPLORE, type };
  const sample = new Map<string, CatalogItem>();
  const add = (page: CatalogPage) => {
    for (const item of page.items) if (!sample.has(item.id)) sample.set(item.id, item);
  };
  const cached = cachedExplore(exploreKey(filter));
  let cursor: string | null = null;
  let truncated = false;
  if (cached && cached.items.length > 0) {
    for (const item of cached.items.slice(0, GENRE_SAMPLE_SIZE)) sample.set(item.id, item);
    cursor = cached.nextCursor;
    truncated = cached.truncated;
  } else {
    const page = await firstExplorePage(filter, signal);
    if (signal.aborted) return null;
    add(page);
    cursor = page.next_cursor;
    truncated = page.truncated;
  }
  for (let pages = 1; sample.size < GENRE_SAMPLE_SIZE && pages < SAMPLE_PAGES && cursor !== null && !truncated;) {
    const page = await explore(filter, cursor, signal);
    if (signal.aborted) return null;
    add(page);
    cursor = page.next_cursor;
    truncated = page.truncated;
    pages += 1;
  }
  const genres = topGenres([...sample.values()]);
  const pagesByGenre = new Map<string, CatalogItem[]>();
  const results = await Promise.all(
    genres.map(async (genre) => {
      const genreFilter = patchExplore(DEFAULT_EXPLORE, { type, genre });
      try {
        const page = await firstExplorePage(genreFilter, signal);
        return { genre, genreFilter, page };
      } catch {
        return { genre, genreFilter, page: null };
      }
    }),
  );
  if (signal.aborted) return null;
  for (const result of results) {
    if (!result.page) continue;
    pagesByGenre.set(result.genre, result.page.items);
    if (cachedExplore(exploreKey(result.genreFilter)) === null) warmExplore(result.genreFilter, result.page);
  }
  return { genres, art: pickGenreArt(genres, pagesByGenre) };
}

function requestGenreRow(type: CatalogType, found: (row: GenreRow) => void): () => void {
  const cached = rows.get(type);
  if (cached) {
    found(cached);
    return () => {};
  }
  let entry = pending.get(type);
  if (!entry) {
    const controller = new AbortController();
    const promise = loadGenreRow(type, controller.signal)
      .then((row) => {
        if (row) rows.set(type, row);
        return row;
      })
      .catch(() => null)
      .finally(() => {
        if (pending.get(type)?.controller === controller) pending.delete(type);
      });
    entry = { controller, promise, waiting: 0 };
    pending.set(type, entry);
  }
  const asked = entry;
  asked.waiting += 1;
  let active = true;
  void asked.promise.then((row) => {
    if (active && row) found(row);
  });
  return () => {
    active = false;
    asked.waiting -= 1;
    if (asked.waiting === 0) {
      asked.controller.abort();
      if (pending.get(type) === asked) pending.delete(type);
    }
  };
}

/** The five most popular genres of this type, with distinct tile art, falling back to TOP_GENRES until loaded. */
export function useGenreRow(type: CatalogType, { enabled = true }: { enabled?: boolean } = {}): GenreRow {
  const [state, setState] = useState<{ type: CatalogType; row: GenreRow }>(() => ({
    type,
    row: rows.get(type) ?? FALLBACK,
  }));

  useEffect(() => {
    const reset = (row: GenreRow) =>
      setState((before) => (before.type === type && before.row === row ? before : { type, row }));
    if (!enabled) {
      reset(rows.get(type) ?? FALLBACK);
      return;
    }
    const cached = rows.get(type);
    if (cached) {
      reset(cached);
      return;
    }
    reset(FALLBACK);
    const stops: Array<() => void> = [];
    const cancel = afterPaint(() => {
      stops.push(requestGenreRow(type, (row) => setState({ type, row })));
    });
    return () => {
      cancel();
      for (const stop of stops) stop();
    };
  }, [type, enabled]);

  return state.type === type ? state.row : (rows.get(type) ?? FALLBACK);
}
