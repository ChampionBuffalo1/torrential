import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type MediaInfo, mediaWithEnds, type OnlineSubtitle, onlineSubtitles, type PlayInfo } from "../api";
import type { SubtitleTrack } from "../wire";
import { languageCode, languageInPath, languageLabel, languageName } from "../lib/language";
import { fileName } from "../lib/release";
import { preferences, savePreferences } from "../lib/storage";

export type SubtitleSource =
  /** A subtitle file of the torrent. */
  | { kind: "file"; index: number }
  /** A text track inside the video file. */
  | { kind: "embedded"; stream: number }
  /** A subtitle the engine found on a subtitle site. */
  | { kind: "online"; id: string };

export interface SubtitleOption {
  /** Stable for one video file. Names the track in the offset memory. */
  key: string;
  label: string;
  detail: string | null;
  /** ISO 639-1, when the track's language is one the browser can name. */
  language: string | null;
  /** The track's own language tag, which tells regional forms apart. */
  tag: string | null;
  /** Online tracks made for this exact file fit its timing. Tracks of the torrent always do. */
  exact: boolean;
  /** Null for picture subtitles, which cannot be drawn as text. */
  source: SubtitleSource | null;
  /** How many lines it has, when that is too few to be the video's dialogue, such as one advert. */
  few?: number;
}

/** `only 1 line`, `only 4 lines` or `no lines`. */
export function fewText(lines: number): string {
  return lines === 0 ? "no lines" : `only ${lines} ${lines === 1 ? "line" : "lines"}`;
}

/** The track's number of lines when it is too few for a video of `duration` seconds. Forced tracks are short on purpose. */
export function fewLines(track: SubtitleTrack, duration: number | null): number | undefined {
  if (track.forced || track.lines === null || duration === null || duration < 600) return undefined;
  return track.lines < 10 ? track.lines : undefined;
}

function localOptions(play: PlayInfo, media: MediaInfo): SubtitleOption[] {
  const files = play.subtitles.map((file): SubtitleOption => {
    const language = languageInPath(file.path);
    return {
      key: `file:${file.index}`,
      label: language ? languageName(language) : fileName(file.path),
      detail: language ? fileName(file.path) : "A file in this torrent",
      language,
      tag: language,
      exact: true,
      source: { kind: "file", index: file.index },
    };
  });
  const embedded = media.subtitles.map((track): SubtitleOption => {
    const language = languageCode(track.language);
    const named = track.title && track.title !== (language && languageName(language)) ? track.title : null;
    const few = track.text ? fewLines(track, media.duration) : undefined;
    const notes = track.text
      ? ["In the video file", few === undefined ? null : fewText(few), named, track.forced ? "forced" : null]
      : ["Picture subtitles, not shown here"];
    return {
      key: `embedded:${track.stream}`,
      label: language ? languageName(language) : (track.title ?? `Track ${track.stream}`),
      detail: notes.filter(Boolean).join(" · "),
      language,
      tag: track.language,
      exact: true,
      source: track.text ? { kind: "embedded", stream: track.stream } : null,
      few,
    };
  });
  return [...files, ...embedded];
}

function onlineOption(subtitle: OnlineSubtitle): SubtitleOption {
  return {
    key: `online:${subtitle.id}`,
    label: languageLabel(subtitle.language),
    detail: subtitle.name,
    language: languageCode(subtitle.language),
    tag: subtitle.language,
    exact: subtitle.exact,
    source: { kind: "online", id: subtitle.id },
  };
}

/** How long the page waits to ask again while the engine has searched without the file's hash. */
const LOOK_AGAIN_MS = 10_000;

/** What the online lookup has found so far. */
export type OnlineLookup =
  | { kind: "looking" }
  /** Best first within each language, exact matches before the rest. */
  | { kind: "found"; options: SubtitleOption[] }
  | { kind: "nothing" }
  | { kind: "failed" };

/**
 * The engine's online subtitles for a file. Until it has searched with the file's hash, which it
 * can once both ends of the file have downloaded, it is asked again now and then.
 */
function useOnlineLookup(id: string, file: number): { lookup: OnlineLookup; ends: boolean } {
  const [lookup, setLookup] = useState<OnlineLookup>({ kind: "looking" });
  const [ends, setEnds] = useState(false);
  useEffect(() => {
    const stop = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ask = () =>
      onlineSubtitles(id, file, stop.signal)
        .then((found) => {
          const options = found.subtitles.map(onlineOption);
          // A stable sort keeps the engine's order within a language and within each kind of match.
          options.sort((a, b) => Number(b.exact) - Number(a.exact));
          setLookup(options.length ? { kind: "found", options } : { kind: "nothing" });
          if (found.hashed) setEnds(true);
          else timer = setTimeout(ask, LOOK_AGAIN_MS);
        })
        .catch(() => {
          if (!stop.signal.aborted) setLookup((before) => (before.kind === "found" ? before : { kind: "failed" }));
        });
    ask();
    return () => {
      stop.abort();
      clearTimeout(timer);
    };
  }, [id, file]);
  return { lookup, ends };
}

/** `media`, read again once both ends of the file are here if the number of lines of a track is not known. */
function useCounted(play: PlayInfo, media: MediaInfo, ends: boolean): MediaInfo {
  const [counted, setCounted] = useState<MediaInfo | null>(null);
  const unknown = media.subtitles.some((track) => track.text && track.lines === null);
  useEffect(() => {
    if (!ends || !unknown) return;
    const stop = new AbortController();
    mediaWithEnds(play.id, play.video.index, stop.signal)
      .then(setCounted)
      .catch(() => {});
    return () => stop.abort();
  }, [play.id, play.video.index, ends, unknown]);
  return counted ?? media;
}

/**
 * The exact match to show in place of `showing`, an online track timed for another release, or
 * null to keep it. A track whose key is in `kept` (picked from the menu, or synced) stays.
 */
export function upgrade(
  showing: SubtitleOption | null,
  kept: (string | null)[],
  found: SubtitleOption[],
): SubtitleOption | null {
  if (!showing || showing.exact || kept.includes(showing.key)) return null;
  return found.find((option) => option.exact && option.tag === showing.tag) ?? null;
}

/** Whether it can show the video's dialogue. */
const usable = (option: SubtitleOption) => option.source !== null && option.few === undefined;

function bestIn(options: SubtitleOption[], language: string): SubtitleOption | null {
  return options.find((option) => usable(option) && option.language === language) ?? null;
}

/**
 * The track to show by itself for someone who wants `language`: `showing`, unless it has too few lines, or
 * the best of `options`.
 */
export function byItself(
  showing: SubtitleOption | null,
  options: SubtitleOption[],
  language: string,
): SubtitleOption | null {
  return showing && showing.few === undefined ? showing : bestIn(options, language);
}

/**
 * The next track in C's cycle: off, the local tracks in order, then the English online tracks,
 * then off again.
 */
export function nextTrack(current: string | null, options: SubtitleOption[]): SubtitleOption | null | "none" {
  const playable = options.filter(
    (option) => usable(option) && (option.source!.kind !== "online" || option.language === "en"),
  );
  if (!playable.length) return "none";
  const index = current === null ? -1 : playable.findIndex((option) => option.key === current);
  if (index < 0) return playable[0]!;
  return playable[index + 1] ?? null;
}

export interface Subtitles {
  /** Tracks of the torrent: its subtitle files, then the video's own tracks. */
  local: SubtitleOption[];
  online: OnlineLookup;
  /** The track showing, or null for none. */
  chosen: SubtitleOption | null;
  /** The person picks a track, or turns subtitles off with null. Remembers the language. */
  choose: (key: string | null) => void;
  /**
   * Moves to the next subtitle in C's cycle: off, the local tracks, then the English online
   * tracks, then off again. Returns what is showing after, or `"none"` when there is nothing to
   * turn on.
   */
  cycle: () => SubtitleOption | null | "none";
}

/**
 * The subtitle tracks of one video and which one shows. The online lookup runs beside playback
 * and never holds it up. When the person has subtitles on in a language the torrent lacks, the
 * best online track in that language turns on by itself once it is found, and gives way to one
 * timed for this exact file when the engine finds that later. A track inside the video with too few
 * lines counts as lacking.
 */
export function useSubtitleTracks(play: PlayInfo, media: MediaInfo, synced: RefObject<string | null>): Subtitles {
  const { lookup: online, ends } = useOnlineLookup(play.id, play.video.index);
  const counted = useCounted(play, media, ends);
  const local = useMemo(() => localOptions(play, counted), [play, counted]);
  const found = online.kind === "found" ? online.options : null;
  const all = useMemo(() => [...local, ...(found ?? [])], [local, found]);

  const wanted = useRef(preferences().subtitles);
  const [key, setKey] = useState<string | null>(
    () => (wanted.current ? bestIn(local, wanted.current) : null)?.key ?? null,
  );
  /** The person has chosen in this session, so nothing turns on by itself any more. */
  const decided = useRef(false);
  /** The track the person last picked from the menu. */
  const picked = useRef<string | null>(null);

  useEffect(() => {
    const showing = all.find((option) => option.key === key) ?? null;
    const better = upgrade(showing, [picked.current, synced.current], found ?? []);
    if (better) setKey(better.key);
    else if (!decided.current && wanted.current) setKey(byItself(showing, all, wanted.current)?.key ?? null);
  }, [all, found, key]);

  const show = useCallback(
    (next: string | null) => {
      decided.current = true;
      setKey(next);
      const language = all.find((option) => option.key === next)?.language;
      if (next === null || language) {
        wanted.current = language ?? null;
        savePreferences({ subtitles: wanted.current });
      }
    },
    [all],
  );

  const choose = useCallback(
    (next: string | null) => {
      if (next) picked.current = next;
      show(next);
    },
    [show],
  );

  const cycle = useCallback((): SubtitleOption | null | "none" => {
    const next = nextTrack(key, all);
    if (next === "none") return "none";
    show(next?.key ?? null);
    return next;
  }, [key, all, show]);

  const chosen = all.find((option) => option.key === key) ?? null;
  return { local, online, chosen, choose, cycle };
}
