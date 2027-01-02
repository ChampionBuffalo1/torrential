import { MinusIcon, PlusIcon } from "@heroicons/react/16/solid";
import { PlayIcon } from "@heroicons/react/24/solid";
import {
  memo,
  type PointerEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  type ApiError,
  artUrl,
  type AudioTrack,
  type MediaInfo,
  mediaErrorCode,
  type PlayInfo,
  played,
  type Release,
  type TorrentFile,
} from "../api";
import { useFeatures } from "../lib/account";
import { clock } from "../lib/format";
import { languageCode } from "../lib/language";
import { sourceName } from "../lib/release";
import {
  preferences,
  saveAutoSyncUndone,
  saveHandShift,
  savePreferences,
  savedHandShift,
  type SkipMode,
  type SubtitleStyle,
} from "../lib/storage";
import { isIncognito } from "../lib/incognito";
import { isTv } from "../lib/tv";
import { videoOf } from "../lib/video";
import { episodeCode, episodeName } from "../titles/words";
import { SAVE_EVERY_MS } from "../wire";
import { Button } from "../ui/Button";
import { ControlButton } from "../ui/ControlButton";
import { PlayerActions } from "./actions";
import { defaultAudio } from "./audio";
import { attended } from "./autoplay";
import { watchBeats } from "./beats";
import {
  Buffering,
  Ended,
  type Heading,
  NextStatus,
  type NextUp,
  PlayingReadout,
  Problem,
  SkipButton,
  SkippedNote,
  OfferNote,
  SyncedNote,
  SwitchingAudio,
  TopBar,
  UpNextCard,
} from "./Chrome";
import { Controls } from "./Controls";
import { IndexContext, type PlayerParts, PlayerContext, Scrub } from "./context";
import { CueTrack } from "./cues";
import { EpisodesPanel } from "./EpisodesPanel";
import { FeedbackLayer } from "./FeedbackLayer";
import { FeedbackStore } from "./feedback";
import { FilesPanel } from "./FilesPanel";
import { type Command, command } from "./keys";
import type { SearchState } from "../search/useSearch";
import { Listening, syncSource, useAutoSync } from "./autosync";
import { useOffer } from "./offer";
import { plan, startingAudio } from "./plan";
import { SeekBar } from "./SeekBar";
import { audioLabel, Settings, type SettingsPage } from "./Settings";
import { offsetText } from "./syncing";
import { Shortcuts } from "./Shortcuts";
import { fitting, type Part, useSegments, useSkipping } from "./skip";
import { SourcesPanel } from "./SourcesPanel";
import { DirectSource, HlsSource, type Source, type SourceState } from "./source";
import { Unsaved } from "./saving";
import { Stats } from "./Stats";
import { SubtitleLayer } from "./SubtitleLayer";
import { useAirPlay, useMediaSession, useWakeLock } from "./system";
import { type SubtitleOption, useSubtitleTracks } from "./tracks";
import { type Show, useUpNext } from "./upNext";
import { useVideo, VideoStore } from "./video";

/** The controls hide after this long without input while the video plays. */
const IDLE_MS = 2500;
/** A stored position this early is not worth resuming. */
/** A click waits this long for a second one before it plays or pauses, so a double click only toggles fullscreen. */
const DOUBLE_MS = 220;
/** Scroll-wheel distance for one 5% step of volume. */
const WHEEL_STEP = 60;
const HINT_MS = 12000;
const NO_OPTIONS: SubtitleOption[] = [];
/** A stream that has not opened in this long waits for the keyframe index of its file. */
const OPENS_WITHIN_MS = 3000;
const NO_PARTS: Part[] = [];
/** What N and P say when nothing plays after or before, as `[after, before]`. */
const ENDS = {
  episode: ["This is the last episode", "This is the first episode"],
  film: ["Nothing plays after this film", "Nothing plays before this film"],
  torrent: ["This is the last video of the torrent", "This is the first video of the torrent"],
} as const;

/** Where a video starts, and where the place it stopped is kept. */
export interface Memory {
  /** Seconds. */
  start: number;
  /** Starting at `start` picks up an earlier visit, which the player says, with a way to start over. */
  resumed: boolean;
  /** Where the video is. `starts` when it started or resumed here since the last save, which takes the place from other screens. */
  save: (time: number, duration: number | null, starts: boolean, playing: boolean) => void;
  forget: () => void;
}

/** A video before or after this one. */
export interface Neighbor {
  name: string;
  go: () => void;
}

/** What the player plays, as the page that opens it says: a file of a torrent, a film, or an episode. */
export interface Shown {
  kind: "torrent" | "film" | "episode";
  /** A film or an episode, such as `tt0903747:3:5`, which a cast plays by title. Null for a file of a torrent. */
  video: string | null;
  heading: Heading;
  /** What the system's media controls say plays. */
  nowPlaying: { title: string; album: string };
  /** The videos N and P move to, and the one the end of the video counts down to. */
  previous: Neighbor | null;
  next: Neighbor | null;
  /** The torrent's videos, which the files panel lists when there are several. Empty for a title. */
  videos: TorrentFile[];
  /** For an episode: the show's episodes, which the Episodes panel lists, and the next one's card. */
  show: Show | null;
  memory: Memory;
  /** Shown before the first frame. */
  cover: ReactNode;
  /** A picture to show until the source's own first frame, such as the last frame of the source it replaces. */
  poster: string | null;
  /** More layers over the picture, which can use the player's context. */
  overlay: ReactNode;
  /** Another source is being found, which the overlay says, so the wait says nothing about this one's swarm. */
  replacing: boolean;
  /** The languages to hear it in, best first. */
  hears: string[];
  /** The person paused the source before this one, so this one waits for them. */
  held: boolean;
  /** Leaves a switch to another source, which Back does before it leaves the player. Null when none is under way. */
  cancel: (() => void) | null;
  /** Hears that this source cannot go on. */
  onStuck: ((error: ApiError) => void) | null;
}

/** The sources a title's player can switch to. */
export interface Sources {
  state: SearchState;
  current: Release;
  /** The IDs a list may give it. */
  playing: string[];
  /** The ID of the source being switched to. */
  switching: string | null;
  /** The list opens, so the sources are to be found. */
  onOpen: () => void;
  onChoose: (release: Release) => void;
  /** The person chose the audio track in this language, which the next source keeps to. */
  onLanguage: (code: string) => void;
}

export interface PlaybackProps {
  play: PlayInfo;
  media: MediaInfo;
  /** Asks the engine for the video again, from the start of the session. */
  onReload: () => void;
  onBack: () => void;
  shown: Shown;
  /** Null for a file of a torrent. */
  sources: Sources | null;
}

/** Safari on iPhone fills the screen only with its own player, which this opens. */
type IPhoneVideo = HTMLVideoElement & { webkitEnterFullscreen?: () => void };
type Lockable = ScreenOrientation & { lock?: (orientation: "landscape") => Promise<void> };

/** A phone turns sideways for a wide picture once it fills the screen. Browsers that cannot hold the turn refuse, which changes nothing. */
function turnSideways(video: HTMLVideoElement): void {
  if (!matchMedia("(pointer: coarse)").matches || video.videoWidth <= video.videoHeight) return;
  (screen.orientation as Lockable).lock?.("landscape").catch(() => {});
}

/** Whether the player fills the screen, and the way to switch, or null where the browser has none. */
function useFullscreen(target: RefObject<HTMLElement | null>, video: HTMLVideoElement): [boolean, (() => void) | null] {
  const [active, setActive] = useState(
    () => document.fullscreenElement !== null && document.fullscreenElement === target.current,
  );
  useEffect(() => {
    const changed = () => setActive(document.fullscreenElement === target.current);
    document.addEventListener("fullscreenchange", changed);
    return () => document.removeEventListener("fullscreenchange", changed);
  }, [target]);
  const toggle = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (document.fullscreenEnabled)
      void target.current?.requestFullscreen().then(
        () => turnSideways(video),
        () => {},
      );
    else {
      try {
        (video as IPhoneVideo).webkitEnterFullscreen?.();
      } catch {
        // Safari refuses until the video's size is known. The next press works.
      }
    }
  }, [target, video]);
  return [active, document.fullscreenEnabled || "webkitEnterFullscreen" in video ? toggle : null];
}

/** True for `IDLE_MS` after each `wake`. `sleep` ends it at once. */
function useAwake(): [boolean, () => void, () => void] {
  const [awake, setAwake] = useState(true);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const wake = useCallback(() => {
    setAwake(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setAwake(false), IDLE_MS);
  }, []);
  const sleep = useCallback(() => {
    clearTimeout(timer.current);
    setAwake(false);
  }, []);
  useEffect(() => {
    wake();
    return () => clearTimeout(timer.current);
  }, [wake]);
  return [awake, wake, sleep];
}

/**
 * The player once the engine has said what is in the file: the picture, and everything drawn over
 * it. Another source of the same video takes over the same element, which keeps the screen full and
 * the browser's leave to play sound. Memoized, because the page above renders with every report of
 * the download's progress.
 */
export const Playback = memo(function Playback(props: PlaybackProps) {
  const frame = useRef<HTMLDivElement>(null);
  const [element, setElement] = useState<HTMLVideoElement | null>(null);
  return (
    <div ref={frame} className="relative size-full overflow-hidden bg-black select-none">
      <video
        ref={setElement}
        playsInline
        poster={props.shown.poster ?? undefined}
        className="absolute inset-0 size-full"
      />
      {element && (
        <Stage key={`${props.play.id}:${props.play.video.index}`} element={element} frame={frame} {...props} />
      )}
    </div>
  );
});

function Stage({
  element,
  frame,
  play,
  media,
  onReload,
  onBack,
  shown,
  sources,
}: PlaybackProps & { element: HTMLVideoElement; frame: RefObject<HTMLDivElement | null> }) {
  const { cast: castEnabled } = useFeatures();
  const { id, video: file } = play;
  const parts = useMemo<PlayerParts>(
    () => ({ element, video: new VideoStore(element), feedback: new FeedbackStore(), scrub: new Scrub() }),
    [element],
  );
  const { video, feedback, scrub } = parts;
  const paused = useVideo(video, (state) => state.paused);
  const started = useVideo(video, (state) => state.started);
  const ended = useVideo(video, (state) => state.ended);
  const waiting = useVideo(video, (state) => state.waiting);
  const speed = useVideo(video, (state) => state.speed);
  const ownDuration = useVideo(video, (state) => state.duration);
  const duration = media.duration ?? ownDuration;
  const scrubbing = useSyncExternalStore(scrub.subscribe, scrub.active);
  const [fullscreen, toggleFullscreen] = useFullscreen(frame, element);
  const [awake, wake, sleep] = useAwake();

  const { memory } = shown;
  /** The last time played, which a new source starts from and the position memory stores. */
  const lastTime = useRef(memory.start);
  const [resumeNotice, setResumeNotice] = useState(memory.resumed);

  const timeline = useRef({ duration, fps: media.video?.fps ?? null, chapters: media.chapters });
  timeline.current = { duration, fps: media.video?.fps ?? null, chapters: media.chapters };
  const actions = useMemo(
    () => new PlayerActions(element, feedback, scrub, () => timeline.current),
    [element, feedback, scrub],
  );

  const [audio, setAudio] = useState<number | null>(() => startingAudio(media, shown.hears));
  const [switchingAudio, setSwitchingAudio] = useState(false);
  const hear = (track: AudioTrack) => {
    setAudio(track.stream);
    const language = languageCode(track.language);
    if (language) sources?.onLanguage(language);
    feedback.note(`Audio: ${audioLabel(track)}`);
  };
  const [directWorks, setDirectWorks] = useState(true);
  const how = useMemo(() => plan(media, audio, directWorks), [media, audio, directWorks]);
  const heard = audio ?? defaultAudio(media.audio)?.stream ?? null;
  const switchingTo = media.audio.find((track) => track.stream === heard);
  /** What a new source starts with. A change of track later goes to the source itself. */
  const heardAtStart = useRef(heard);
  heardAtStart.current = heard;
  const source = useRef<Source | null>(null);
  const [sourceState, setSourceState] = useState<SourceState>({ kind: "streaming" });
  /** Counts Try agains. Each builds the source anew, since a phone that locked can leave the old one dead. */
  const [attempt, setAttempt] = useState(0);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  /** The browser refused to start without a click. */
  const [needsClick, setNeedsClick] = useState(false);
  /** The source waits for the person, who paused the one before it. */
  const held = useRef(shown.held);
  const howKind = how.kind;
  const videoMode = how.kind === "hls" ? how.video : null;
  const player = how.kind === "hls" ? how.player : null;
  useEffect(() => {
    if (howKind === "blocked") return;
    const start = lastTime.current;
    const made =
      howKind === "direct"
        ? new DirectSource(element, file.url, start, setSourceState)
        : new HlsSource(
            element,
            {
              id,
              file: file.index,
              duration: media.duration,
              video: videoMode!,
              audio: heardAtStart.current ?? undefined,
              start,
              player: player!,
            },
            setSourceState,
            () => feedback.note("The audio track did not start in time"),
            setSwitchingAudio,
          );
    const remembered = preferences();
    element.volume = remembered.volume;
    element.muted = remembered.muted;
    element.defaultPlaybackRate = element.playbackRate = remembered.speed;
    if (held.current) setNeedsClick(true);
    else {
      element.play().then(
        () => setNeedsClick(false),
        (refused: DOMException) => setNeedsClick(refused.name === "NotAllowedError"),
      );
    }
    held.current = false;
    source.current = made;
    return () => {
      source.current = null;
      made.destroy();
    };
  }, [element, howKind, videoMode, player, id, file.index, file.url, media.duration, attempt, feedback]);
  // Another audio track is another rendition of the same stream: the picture plays on.
  useEffect(() => source.current?.hear(heard ?? undefined), [heard]);

  const opening = sourceState.kind === "streaming" && sourceState.opening === true;
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!opening) return;
    const timer = setTimeout(() => setSlow(true), OPENS_WITHIN_MS);
    return () => {
      clearTimeout(timer);
      setSlow(false);
    };
  }, [opening]);
  const late = sourceState.kind === "streaming" && sourceState.indexLate === true;
  const index = late ? "late" : opening && slow ? "waiting" : null;

  // A file the browser said it could read, but could not: let the engine repackage it.
  const failure = sourceState.kind === "failed" ? sourceState.error : null;
  const converts = media.ffmpeg === "ready";
  // A phone that locked mid-play comes back with a dead stream. Coming back to the page tries again by itself.
  useEffect(() => {
    if (!failure) return;
    const back = () => !document.hidden && retry();
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, [failure, retry]);
  /** The browser said it reads this file and does not, and the engine can repackage it. */
  const convertible =
    howKind === "direct" && converts && [mediaErrorCode(3), mediaErrorCode(4)].some((code) => code === failure?.code);
  useEffect(() => {
    if (!convertible) return;
    setDirectWorks(false);
    // The failure was the file's own. Kept, it would count against the repackaged one before that starts.
    setSourceState({ kind: "streaming" });
  }, [convertible]);
  const { onStuck } = shown;
  useEffect(() => {
    if (failure && !convertible) onStuck?.(failure);
  }, [failure, convertible, onStuck]);

  // Where playback is, remembered for the next visit while it plays here. The engine keeps a title's place for the
  // screen that started or resumed it last, and counts watch time from these saves.
  const [unsaved] = useState(() => new Unsaved());
  const [tab] = useState(() => Math.random().toString(36).slice(2, 10));
  const remember = useCallback(
    (seen: boolean) => {
      const save = unsaved.take({ seen });
      if (!save) return;
      const [position, playing] = [lastTime.current, !element.paused && !element.ended];
      if (shown.kind === "torrent" || isIncognito()) void played({ ref: id, position, playing, tab }).catch(() => {});
      if (!isIncognito()) memory.save(position, duration || null, save.starts, playing);
    },
    [unsaved, memory, duration, element, shown.kind, id, tab],
  );
  useEffect(() => {
    const follow = () => {
      if (!video.snapshot().started) return;
      lastTime.current = element.ended && duration ? duration : element.currentTime;
      unsaved.moved(!element.paused || element.ended);
    };
    const now = () => remember(!document.hidden);
    // The page was in view until it hid, so where it got to is still worth saving.
    const hide = () => remember(true);
    const resume = () => {
      unsaved.resume();
      now();
    };
    const stop = new AbortController();
    element.addEventListener("play", resume, { signal: stop.signal });
    for (const name of ["timeupdate", "ended"]) element.addEventListener(name, follow, { signal: stop.signal });
    for (const name of ["pause", "ended"]) element.addEventListener(name, now, { signal: stop.signal });
    document.addEventListener("visibilitychange", () => document.hidden && hide(), { signal: stop.signal });
    addEventListener("pagehide", hide, { signal: stop.signal });
    const timer = setInterval(now, SAVE_EVERY_MS);
    return () => {
      stop.abort();
      clearInterval(timer);
      now();
    };
  }, [element, video, duration, unsaved, remember]);
  // What the admin's live view shows of this tab: its state now, where it is, and closed as the player goes.
  const beatVideo = shown.video ?? id;
  useEffect(
    () =>
      watchBeats(element, {
        video: beatVideo,
        tab,
        position: () => lastTime.current,
        duration: () => timeline.current.duration || null,
      }),
    [element, tab, beatVideo],
  );
  useEffect(() => {
    if (!resumeNotice) return;
    const timer = setTimeout(() => setResumeNotice(false), 8000);
    return () => clearTimeout(timer);
  }, [resumeNotice]);

  // Subtitles: which track, its cues, its timing, and its look.
  const synced = useRef<string | null>(null);
  const subtitles = useSubtitleTracks(play, media, synced);
  const { chosen } = subtitles;
  const [track, setTrack] = useState<CueTrack | null>(null);
  const chosenKey = chosen?.key ?? null;
  const chosenSource = chosen?.source ?? null;
  const listenTo = syncSource(chosenSource);
  const { sync: autoSync, syncer, note: syncedNote, driftedAt } = useAutoSync(element, id, file.index, chosen);
  synced.current = autoSync.on && autoSync.sure ? chosenKey : null;
  useEffect(() => {
    if (!chosenSource) return setTrack(null);
    const made = new CueTrack(element, id, file.index, chosenSource, (lines) => subtitles.count(chosenKey!, lines));
    setTrack(made);
    return () => made.destroy();
    // The key stands for the source, which is a new object on every render.
  }, [element, id, file.index, chosenKey]);

  const shiftSubtitles = useCallback(
    (seconds: number) => {
      if (!chosenKey) {
        feedback.note("Subtitles are off");
        return 0;
      }
      const next = autoSync.shiftBy(seconds);
      feedback.note(next === 0 ? "Subtitles: original timing" : `Subtitles ${offsetText(next)}`);
      return next;
    },
    [chosenKey, feedback, autoSync],
  );
  const settingsSync = useMemo(() => ({ ...autoSync, shiftBy: shiftSubtitles }), [autoSync, shiftSubtitles]);
  const undoSync = useCallback(() => {
    autoSync.undo();
    feedback.note("Auto sync is off for this subtitle");
  }, [autoSync, feedback]);
  const better = useOffer(
    id,
    file.index,
    heard,
    chosen,
    subtitles.online.kind === "found" ? subtitles.online.options : NO_OPTIONS,
    autoSync.on && !autoSync.casting ? driftedAt : null,
  );
  /** The offer the person let pass. It stays in the menu. */
  const [passedOn, setPassedOn] = useState<string | null>(null);
  const betterKey = better?.key ?? null;
  const passOn = useCallback(() => setPassedOn(betterKey), [betterKey]);
  const takeBetter = useCallback(() => {
    if (betterKey === null) return;
    // Starts afresh, so Auto sync is on for it whatever happened to it before.
    saveAutoSyncUndone(id, file.index, betterKey, false);
    saveHandShift(id, file.index, betterKey, null);
    subtitles.choose(betterKey);
  }, [id, file.index, betterKey, subtitles.choose]);
  const [style, setStyle] = useState<SubtitleStyle>(() => preferences().subtitleStyle);
  const restyle = useCallback((change: Partial<SubtitleStyle>) => {
    setStyle((before) => {
      const next = { ...before, ...change };
      savePreferences({ subtitleStyle: next });
      return next;
    });
  }, []);

  // An online track made for another release can be early or late. Say so once, with the fix at hand.
  const [hint, setHint] = useState<string | null>(null);
  const loose = chosen?.source?.kind === "online" && !chosen.exact ? chosen.key : null;
  /** The track last announced. Undefined before the first render, which announces nothing. */
  const announced = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    if (chosenKey === announced.current) return;
    const first = announced.current === undefined;
    announced.current = chosenKey;
    const online = chosen?.source?.kind === "online" ? (chosen.exact ? ", timed for this file" : ", found online") : "";
    if (!first) feedback.note(chosen ? `Subtitles: ${chosen.label}${online}` : "Subtitles off");
    // A track already shifted on an earlier visit needs no telling.
    setHint(loose && !autoSync.on && savedHandShift(id, file.index, loose) === null ? loose : null);
  }, [chosenKey, chosen, loose, feedback, id, file.index, autoSync.on]);
  useEffect(() => {
    if (autoSync.on && hint) setHint(null);
  }, [autoSync.on, hint]);
  useEffect(() => {
    if (!hint) return;
    const timer = setTimeout(() => setHint(null), HINT_MS);
    return () => clearTimeout(timer);
  }, [hint, autoSync.shifted]);

  const [skipMode, setSkipMode] = useState<SkipMode>(() => preferences().skip);
  const segments = useSegments(shown.kind === "torrent" ? null : shown.video, started);
  const segmentParts = useMemo(
    () => (segments && duration ? fitting(segments, duration) : NO_PARTS),
    [segments, duration],
  );
  const skipping = useSkipping(video, segmentParts, skipMode, actions.seekTo);
  const { skip: skipNow, dismiss: dismissSkipped } = skipping;
  const chooseSkip = useCallback(
    (mode: SkipMode) => {
      setSkipMode(mode);
      savePreferences({ skip: mode });
      dismissSkipped();
    },
    [dismissSkipped],
  );

  // What is open over the picture.
  const [menu, setMenu] = useState<SettingsPage[]>([]);
  const [filesOpen, setFilesOpen] = useState(false);
  const [sourcesOpen, setSourcesOpen] = useState(false);
  const [sheet, setSheet] = useState(false);
  const [stats, setStats] = useState(false);
  /** The pointer rests on the controls, which keeps them shown. */
  const [onControls, setOnControls] = useState(false);
  const covered = useRef(false);
  covered.current = menu.length > 0 || filesOpen || sourcesOpen;
  const closeMenu = useCallback(() => {
    const root = frame.current?.querySelector("[data-menu-root]");
    const within = root?.contains(document.activeElement);
    const opener = root?.querySelector<HTMLElement>("[aria-expanded=true]");
    setMenu([]);
    if (within) opener?.focus();
  }, [frame]);
  const openMenu = useCallback((page: "subtitles" | "main") => setMenu((path) => (path[0] === page ? [] : [page])), []);

  const openSources = useCallback(() => {
    setMenu([]);
    sources?.onOpen();
    setSourcesOpen(true);
  }, [sources]);

  // A remote goes back to the settings, which opened the list, once the bars it covered take focus again.
  const opened = useRef(false);
  useEffect(() => {
    if (opened.current && !sourcesOpen && isTv()) frame.current?.querySelector<HTMLElement>("[data-settings]")?.focus();
    opened.current = sourcesOpen;
  }, [sourcesOpen, frame]);

  const { next, previous, videos } = shown;
  const goNext = next?.go ?? null;
  const goPrevious = previous?.go ?? null;
  const multiple = videos.length > 1;
  const ends = ENDS[shown.kind];
  const { show } = shown;
  const following = show?.next ?? null;
  const upNext = useUpNext(show, show && following ? videoOf(show.page.id, following) : null);
  const [dismissed, setDismissed] = useState(false);
  const nextUp: NextUp | null =
    show && following
      ? {
          name: episodeName(following),
          code: episodeCode(following),
          still: following.thumbnail ? artUrl(show.page.id, following) : null,
          overview: following.overview,
          runtime: show.page.runtime_min,
        }
      : null;
  /** A title's player goes back to its page, and a torrent's to wherever it came from. */
  const back = shown.kind === "torrent" ? undefined : "Back";

  const run = useCallback(
    (action: Command) => {
      switch (action.kind) {
        case "toggle":
          return actions.toggle(true);
        case "seekBy":
          return actions.seekBy(action.seconds);
        case "seekTo":
          return actions.seekToFraction(action.fraction);
        case "step":
          return actions.step(action.direction);
        case "chapter":
          return actions.chapter(action.direction);
        case "skip":
          if (!skipNow()) feedback.note(skipMode === "off" ? "Skipping is off" : "Nothing to skip here");
          return;
        case "volumeBy":
          return actions.volumeBy(action.amount);
        case "mute":
          return actions.toggleMute();
        case "speedBy":
          return actions.speedBy(action.steps);
        case "fullscreen":
          return toggleFullscreen?.();
        case "file": {
          const go = action.direction === 1 ? goNext : goPrevious;
          return go ? go() : feedback.note(action.direction === 1 ? ends[0] : ends[1]);
        }
        case "subtitles":
          if (subtitles.cycle() === "none") {
            feedback.note(
              subtitles.online.kind === "looking" ? "Still looking for subtitles online" : "No subtitles to turn on",
            );
          }
          return;
        case "subtitleDelay":
          return shiftSubtitles(action.seconds);
        case "audio": {
          if (media.audio.length < 2) return feedback.note("This video has one audio track");
          const now = media.audio.findIndex((option) => option.stream === heard);
          return hear(media.audio[(now + 1) % media.audio.length]!);
        }
        case "sources":
          if (!sources) return feedback.note("Only films and episodes have other sources");
          return sourcesOpen ? setSourcesOpen(false) : openSources();
        case "stats":
          return setStats((open) => !open);
        case "episodes":
          if (!show && !multiple) return feedback.note("This video has no episodes");
          return setFilesOpen((open) => !open);
        case "shortcuts":
          return setSheet((open) => !open);
        case "controls":
          // The bar is inert while hidden, so focus goes to the timeline once it shows.
          wake();
          return void requestAnimationFrame(() => frame.current?.querySelector<HTMLElement>("[role=slider]")?.focus());
        case "leave":
          if (sheet) return setSheet(false);
          if (menu.length) return closeMenu();
          if (filesOpen) return setFilesOpen(false);
          if (sourcesOpen) return setSourcesOpen(false);
          if (shown.cancel) return shown.cancel();
          return onBack();
      }
    },
    [
      actions,
      feedback,
      skipNow,
      skipMode,
      subtitles,
      shiftSubtitles,
      media.audio,
      heard,
      goNext,
      goPrevious,
      ends,
      show,
      multiple,
      toggleFullscreen,
      wake,
      frame,
      sheet,
      menu.length,
      filesOpen,
      sources,
      sourcesOpen,
      openSources,
      shown.cancel,
      closeMenu,
      onBack,
    ],
  );
  useEffect(() => {
    const stop = new AbortController();
    for (const name of ["keydown", "pointerdown"])
      addEventListener(name, attended, { capture: true, signal: stop.signal });
    return () => stop.abort();
  }, []);
  useEffect(() => {
    // Every key shows the controls, also one that a menu or a remote's focus keeps to itself.
    addEventListener("keydown", wake, true);
    return () => removeEventListener("keydown", wake, true);
  }, [wake]);
  useEffect(() => {
    const pressed = (event: KeyboardEvent) => {
      const action = command(event);
      // The shortcut sheet is a dialog: under it, only the keys that close it act.
      if (!action || (sheet && action.kind !== "leave" && action.kind !== "shortcuts")) return;
      event.preventDefault();
      run(action);
    };
    addEventListener("keydown", pressed);
    return () => removeEventListener("keydown", pressed);
  }, [run, sheet]);

  useMediaSession({ ...shown.nowPlaying, actions, video, onNext: goNext, onPrevious: goPrevious });
  useWakeLock(video);
  const airPlay = useAirPlay(
    element,
    castEnabled && (how.kind === "direct" || (how.kind === "hls" && how.player === "native")),
  );

  // The pointer on the picture: a click plays or pauses, a double click is fullscreen, the wheel is volume.
  const click = useRef<ReturnType<typeof setTimeout>>(undefined);
  const taps = useRef({ at: 0, x: 0 });
  const wheel = useRef(0);
  const pressed = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "mouse") return;
    // Touch: a tap shows or hides the controls, and a second tap soon after seeks on the side it lands.
    const box = event.currentTarget.getBoundingClientRect();
    const side = (event.clientX - box.left) / box.width;
    const again = performance.now() - taps.current.at < 320 && Math.abs(side - taps.current.x) < 0.2;
    taps.current = { at: again ? 0 : performance.now(), x: side };
    if (!again) return awake ? sleep() : wake();
    wake();
    if (side < 0.35) actions.seekBy(-10);
    else if (side > 0.65) actions.seekBy(10);
    else actions.toggle(true);
  };
  const clicked = (count: number, mouse: boolean) => {
    if (covered.current) return count === 1 ? (closeMenu(), setFilesOpen(false), setSourcesOpen(false)) : undefined;
    if (!mouse) return;
    const waitingClick = click.current !== undefined;
    clearTimeout(click.current);
    click.current = undefined;
    if (count === 1) {
      click.current = setTimeout(() => {
        click.current = undefined;
        actions.toggle(true);
      }, DOUBLE_MS);
    } else if (count === 2) {
      // The first click already played or paused if the second came late. Put that back.
      if (!waitingClick) actions.toggle();
      toggleFullscreen?.();
    }
  };
  useEffect(() => () => clearTimeout(click.current), []);
  const lastPointer = useRef("mouse");

  const blocked = how.kind === "blocked" ? how.reason : null;
  const stuck = failure !== null || blocked !== null;
  const starting = !stuck && !started && waiting;
  const showControls =
    !stuck && !starting && (awake || onControls || paused || menu.length > 0 || sourcesOpen || scrubbing);
  const hidden = showControls || stuck || starting ? undefined : "";
  /** The shortcuts dialog, or on a TV a panel, covers the bars, so a remote cannot reach them. */
  const overlaid = sheet || ((filesOpen || sourcesOpen) && isTv());
  const offered = nextUp && upNext && goNext && !dismissed && !ended && !stuck && !starting;
  const skipShown =
    !offered && !ended && !stuck && !starting && (skipping.skipped !== null || skipping.offered !== null);

  return (
    <PlayerContext value={parts}>
      <div
        data-idle={showControls || stuck || starting ? undefined : ""}
        data-player=""
        onPointerMove={(event) => event.pointerType === "mouse" && wake()}
        className="absolute inset-0 touch-manipulation data-idle:cursor-none"
      >
        <div
          className="absolute inset-0"
          onPointerUp={(event) => {
            lastPointer.current = event.pointerType;
            pressed(event);
          }}
          onClick={(event) => clicked(event.detail, lastPointer.current === "mouse")}
          onWheel={(event) => {
            wheel.current += event.deltaY;
            const steps = Math.trunc(wheel.current / WHEEL_STEP);
            if (steps === 0) return;
            wheel.current -= steps * WHEEL_STEP;
            actions.volumeBy(-steps * 0.05);
          }}
        />

        <SubtitleLayer
          track={track}
          timing={autoSync.timing}
          hand={autoSync.hand}
          byItself={autoSync.byItself}
          style={style}
          lifted={showControls}
          sample={menu.at(-1) === "style"}
        />
        {started && autoSync.on && !autoSync.casting && listenTo && (
          <Listening syncer={syncer} play={play} source={listenTo} audio={heard} duration={duration || 0} />
        )}
        {starting && <IndexContext value={index}>{shown.cover}</IndexContext>}
        {!stuck && <Buffering play={play} quiet={shown.replacing} />}
        {!stuck && switchingAudio && switchingTo && <SwitchingAudio label={audioLabel(switchingTo)} />}
        <FeedbackLayer />

        {/* Shown while it waits too: iOS buffers nothing until a tap starts the video. */}
        {!stuck && paused && needsClick && (
          <button
            type="button"
            aria-label="Play"
            autoFocus={isTv()}
            onClick={() => actions.toggle()}
            className="absolute top-1/2 left-1/2 flex size-20 -translate-1/2 items-center justify-center rounded-full bg-black/55 inset-ring inset-ring-white/20 backdrop-blur-sm hover:bg-black/70"
          >
            <PlayIcon className="size-6 fill-ink" />
          </button>
        )}
        {!stuck && ended && (
          <Ended
            next={
              nextUp
                ? {
                    ...nextUp,
                    status: (
                      <NextStatus
                        upNext={upNext}
                        aired={following!.aired}
                        runtime={nextUp.runtime}
                        className="text-sm"
                      />
                    ),
                  }
                : next && { name: next.name }
            }
            onNext={goNext ?? onBack}
            onReplay={() => (actions.seekTo(0), actions.play())}
            onBack={onBack}
            back={back}
          />
        )}

        <div
          data-hidden={hidden}
          inert={hidden === "" || overlaid}
          className="absolute inset-x-0 top-0 z-10 transition-opacity duration-300 data-hidden:pointer-events-none data-hidden:opacity-0 motion-reduce:transition-none"
        >
          <TopBar
            heading={starting ? null : shown.heading}
            readout={starting ? null : <PlayingReadout play={play} />}
            onBack={onBack}
          />
        </div>
        {stats && (
          <Stats
            media={media}
            how={how}
            play={play}
            subtitle={chosen}
            autoSync={autoSync}
            audio={heard}
            playId={sourceState.play}
          />
        )}

        <IndexContext value={index}>{shown.overlay}</IndexContext>
        {failure && (
          <Problem
            title="The video stopped"
            error={failure}
            onSources={sources && openSources}
            onRetry={retry}
            onBack={onBack}
            back={back}
          />
        )}
        {blocked === "ffmpeg" && (
          <Problem
            title="This file needs ffmpeg"
            fix={/mac/i.test(navigator.userAgent) ? "brew install ffmpeg" : "sudo apt install ffmpeg"}
            onSources={sources && openSources}
            onRetry={onReload}
            onBack={onBack}
            back={back}
          >
            <p className="text-sm text-pretty text-soft">
              Browsers cannot read {media.container === "matroska" ? "MKV" : media.container} files by themselves.
              torrential repackages them with ffmpeg as they download. Install it, then try again.
            </p>
          </Problem>
        )}
        {blocked === "browser" && (
          <Problem
            title="This browser cannot play the video"
            onSources={sources && openSources}
            onRetry={onReload}
            onBack={onBack}
            back={back}
          >
            <p className="text-sm text-pretty text-soft">
              It has no decoder for {media.video?.codec.toUpperCase() ?? "this format"}. Try another browser.
            </p>
          </Problem>
        )}

        {hint && hint === chosenKey && !stuck && menu.length === 0 && !offered && !skipShown && !syncedNote && (
          <div
            role="group"
            aria-label="Subtitle timing"
            className="absolute right-(--edge-right) bottom-28 z-10 flex animate-appear items-center gap-3 rounded-xl bg-black/70 py-2 pr-2 pl-4 text-sm text-ink backdrop-blur-md motion-reduce:animate-none"
          >
            <div className="flex flex-col">
              <p className="font-medium tabular-nums">
                {autoSync.shifted === 0 ? "Out of sync?" : `Subtitles ${offsetText(autoSync.shifted)}`}
              </p>
              <p className="text-xs text-ink/65">Shift them with G and H, or here.</p>
            </div>
            <Button
              variant="quiet"
              size="small"
              onClick={() => {
                autoSync.setOn(true);
                setHint(null);
              }}
            >
              Auto sync
            </Button>
            <div className="flex items-center gap-1">
              <ControlButton
                label="Show subtitles 0.1 s earlier (G)"
                onClick={() => shiftSubtitles(-0.1)}
                className="size-8 *:[svg]:size-4"
              >
                <MinusIcon />
              </ControlButton>
              <ControlButton
                label="Show subtitles 0.1 s later (H)"
                onClick={() => shiftSubtitles(0.1)}
                className="size-8 *:[svg]:size-4"
              >
                <PlusIcon />
              </ControlButton>
            </div>
          </div>
        )}

        <div
          data-hidden={showControls ? undefined : ""}
          inert={!showControls || overlaid}
          onPointerEnter={(event) => setOnControls(event.pointerType === "mouse")}
          onPointerLeave={() => setOnControls(false)}
          className="absolute inset-x-0 bottom-0 z-10 bg-linear-to-t from-black/85 via-black/45 to-transparent pt-20 transition-opacity duration-300 data-hidden:pointer-events-none data-hidden:opacity-0 motion-reduce:transition-none"
        >
          {resumeNotice && (
            <div className="flex pr-(--edge-right) pb-1 pl-(--edge-left)">
              <div className="flex animate-appear items-center gap-1 rounded-lg bg-black/60 py-1 pr-1 pl-3 text-sm text-ink tabular-nums motion-reduce:animate-none">
                Resumed from {clock(memory.start)}
                <Button
                  variant="quiet"
                  size="small"
                  onClick={() => {
                    memory.forget();
                    setResumeNotice(false);
                    actions.seekTo(0);
                  }}
                >
                  Start over
                </Button>
              </div>
            </div>
          )}
          <Controls
            actions={actions}
            duration={duration}
            chapters={media.chapters}
            fullscreen={fullscreen}
            subtitled={chosen !== null}
            menu={menu[0] === "subtitles" || menu[0] === "main" ? menu[0] : null}
            filesOpen={filesOpen}
            hasFiles={multiple}
            hasEpisodes={show !== null}
            hasNext={next !== null}
            nextLabel={shown.kind === "torrent" ? "Next video (N)" : "Next episode (N)"}
            airPlay={airPlay}
            onNext={goNext ?? onBack}
            onMenu={openMenu}
            onFiles={() => setFilesOpen((open) => !open)}
            onFullscreen={toggleFullscreen}
            seekBar={
              <SeekBar
                play={play}
                duration={duration}
                chapters={media.chapters}
                parts={skipMode === "off" ? NO_PARTS : segmentParts}
                frames={converts}
                aspect={media.video && media.video.height > 0 ? media.video.width / media.video.height : 16 / 9}
                onSeek={actions.seekTo}
              />
            }
            settings={
              menu.length > 0 && (
                <Settings
                  path={menu}
                  onOpen={(page) => setMenu((path) => [...path, page])}
                  onBack={() => setMenu((path) => path.slice(0, -1))}
                  onClose={closeMenu}
                  subtitles={subtitles}
                  autoSync={settingsSync}
                  onBetter={better && takeBetter}
                  style={style}
                  onStyle={restyle}
                  audioTracks={media.audio}
                  audio={heard}
                  onAudio={(stream) => hear(media.audio.find((option) => option.stream === stream)!)}
                  source={sources && sourceName(sources.current)}
                  onSources={openSources}
                  speed={speed}
                  onSpeed={actions.setSpeed}
                  skip={skipMode}
                  onSkip={chooseSkip}
                />
              )
            }
          />
        </div>

        {offered && (
          <UpNextCard
            next={{ ...nextUp, status: <NextStatus upNext={upNext} aired={following!.aired} /> }}
            lifted={showControls}
            inert={overlaid}
            onPlay={goNext}
            onClose={() => setDismissed(true)}
          />
        )}
        {syncedNote && !offered && !skipShown && !stuck && menu.length === 0 && (
          <SyncedNote
            key={syncedNote.id}
            title={syncedNote.title}
            detail={syncedNote.detail}
            lifted={showControls}
            inert={overlaid}
            onUndo={undoSync}
            onDone={syncer.dismiss}
          />
        )}
        {better && better.key !== passedOn && !syncedNote && !offered && !skipShown && !stuck && menu.length === 0 && (
          <OfferNote lifted={showControls} inert={overlaid} onSwitch={takeBetter} onDone={passOn} />
        )}
        {skipShown &&
          (skipping.skipped ? (
            <SkippedNote
              what={skipping.skipped.passed.map((part) => `the ${part.kind}`).join(" and ")}
              lifted={showControls}
              inert={overlaid}
              enter={!sheet && !covered.current}
              onUndo={skipping.undo}
              onDone={dismissSkipped}
            />
          ) : (
            <SkipButton
              label={`Skip ${skipping.offered!.kind}`}
              lifted={showControls}
              inert={overlaid}
              onSkip={skipNow}
            />
          ))}
        {filesOpen &&
          (show ? (
            <EpisodesPanel show={show} duration={duration} onClose={() => setFilesOpen(false)} />
          ) : (
            <FilesPanel id={id} videos={videos} current={file.index} onClose={() => setFilesOpen(false)} />
          ))}
        {sources && sourcesOpen && (
          <SourcesPanel
            state={sources.state}
            current={sources.current}
            playing={sources.playing}
            switching={sources.switching}
            onChoose={(release) => {
              setSourcesOpen(false);
              sources.onChoose(release);
            }}
            onClose={() => setSourcesOpen(false)}
          />
        )}
        {sheet && <Shortcuts episodes={shown.kind !== "torrent"} onClose={() => setSheet(false)} />}
      </div>
    </PlayerContext>
  );
}
