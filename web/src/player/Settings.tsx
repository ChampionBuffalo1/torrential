import { MinusIcon, PlusIcon } from "@heroicons/react/16/solid";
import type { CSSProperties } from "react";
import type { AudioTrack } from "../api";
import { languageCode, languageName, preferredLanguages } from "../lib/language";
import { preferences, type SkipMode, type SubtitleBacking, type SubtitleStyle } from "../lib/storage";
import { SPEEDS } from "./actions";
import type { AutoSync } from "./autosync";
import { offsetText } from "./syncing";
import { Menu, MenuButton, MenuChoice, MenuItem, MenuLink, MenuNote, MenuRow, MenuSection, MenuToggle } from "./Menu";
import { fewText, type SubtitleOption, type Subtitles } from "./tracks";

/** The pages of the settings popover. `subtitles` also opens straight from its own button. */
export type SettingsPage = "main" | "subtitles" | "languages" | "versions" | "style" | "audio" | "speed" | "skip";

const SIZES: [short: string, label: string, scale: number][] = [
  ["S", "Small", 0.8],
  ["M", "Medium", 1],
  ["L", "Large", 1.3],
  ["XL", "Extra large", 1.65],
];
const SKIP_MODES: [mode: SkipMode, short: string, label: string, detail: string][] = [
  ["auto", "Automatic", "Skip automatically", "Jumps past intros, recaps and credits, with Undo"],
  ["button", "Button", "Shows skip button", "One press, or S, jumps past it"],
  ["off", "Off", "Off", "Plays everything, no button"],
];
const BACKINGS: [label: string, backing: SubtitleBacking][] = [
  ["Shadow", "shadow"],
  ["Outline", "outline"],
  ["Box", "box"],
];

export function audioLabel(track: AudioTrack): string {
  const language = languageCode(track.language);
  return language ? languageName(language) : (track.title ?? `Track ${track.stream}`);
}

function audioDetail(track: AudioTrack): string {
  const layout = { 1: "mono", 2: "stereo", 6: "5.1", 8: "7.1" }[track.channels] ?? `${track.channels} channels`;
  const title = track.title && languageCode(track.language) ? track.title : null;
  return [title, track.codec.toUpperCase(), layout].filter(Boolean).join(" · ");
}

/** What Auto sync is doing, for the switch's detail. */
function autoSyncText(sync: AutoSync): string {
  if (sync.pictures) return "Not for picture subtitles";
  if (sync.few !== null) return `Too short to sync. ${fewText(sync.few)}`;
  if (!sync.on) return "Moves the lines to match the speech";
  if (sync.casting) return "Casting uses the subtitle's own timing";
  if (sync.state === "unreadable") return "Can't listen to this video";
  if (sync.synced && sync.trouble === "over") return "Using the last timing found";
  if (!sync.synced && sync.trouble === "over") return "Can't check this subtitle. Try another";
  if (sync.drifts) return "This subtitle drifts, so some lines may be off";
  if (!sync.synced && sync.trouble === "often") return "The check keeps failing. Try another subtitle";
  if (!sync.synced && sync.trouble === "again") return "The check failed. It will try again by itself";
  if (sync.state === null) return sync.synced ? "Using the timing found earlier" : "Getting ready to listen";
  if (sync.state === "nomatch") return "This subtitle may not match. Try another";
  if (sync.synced && sync.state === "synced")
    return sync.drifts === null ? "Synced so far. Keeps checking" : "In sync. Keeps following as you watch";
  if (sync.synced && sync.state === "nearby" && Math.abs(sync.hand) > 0.2) return "Keeping your timing. Still checking";
  if (sync.synced && sync.state === "nearby") return "Using a timing from close by. Keeps checking";
  if (sync.synced) return "Using the last timing found. Keeps checking";
  if (sync.state === "nearby" || (sync.state === "unsure" && Math.abs(sync.hand) > 0.2))
    return "Keeping your timing. Still checking";
  const heard = Math.floor(sync.heard / 60);
  if (sync.state === "waiting")
    return heard > 0 ? `Listened to ${heard} min. Goes on as more downloads` : "Starts once more has downloaded";
  if (sync.state === "unsure")
    return `Can't time it from ${heard > 0 ? `the ${heard} min heard` : "the speech"} here. If it looks off, try another or adjust it below`;
  const near = Math.floor(sync.near / 60);
  return heard > 0 && heard < near ? `Listening to the speech: ${heard} of ${near} min` : "Listening to the speech";
}

/** How far the lines are moved, and whether that is still being checked. */
function shiftedText(sync: AutoSync): string {
  const text = offsetText(sync.shifted);
  const looking = sync.state === null || sync.state === "listening" || sync.state === "waiting";
  const checking = sync.on && !sync.synced && looking && !sync.casting && sync.trouble !== "over";
  return checking && sync.shifted !== 0 ? `Checking, now ${text}` : text;
}

const ResetIcon = () => (
  <svg
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth={1.5}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    className="size-4"
  >
    <path d="M2.75 8A5.25 5.25 0 1 0 4.3 4.27L2.75 5.75" />
    <path d="M2.75 2.75v3h3" />
  </svg>
);

const Online = ({ exact }: { exact: boolean }) => (
  <span
    className="shrink-0 rounded-md px-1.5 py-0.5 text-xs font-medium whitespace-nowrap text-soft inset-ring inset-ring-white/10 data-exact:text-action data-exact:inset-ring-action/30"
    data-exact={exact ? "" : undefined}
  >
    {exact ? "Online · exact" : "Online"}
  </span>
);

interface Props {
  /** The pages opened so far, the current one last. */
  path: SettingsPage[];
  onOpen: (page: SettingsPage) => void;
  onBack: () => void;
  onClose: () => void;
  subtitles: Subtitles;
  autoSync: AutoSync;
  /** Takes the version that fits better than the one showing, null when there is none to offer. */
  onBetter: (() => void) | null;
  style: SubtitleStyle;
  onStyle: (change: Partial<SubtitleStyle>) => void;
  audioTracks: AudioTrack[];
  audio: number | null;
  onAudio: (stream: number) => void;
  /** The source that plays in a few words, or null for a video with none to switch to. */
  source: string | null;
  onSources: () => void;
  speed: number;
  onSpeed: (speed: number) => void;
  skip: SkipMode;
  onSkip: (mode: SkipMode) => void;
}

/** The player's settings: subtitles and their timing and look, the audio track, the way to its other sources, the speed, and skipping intros and credits. */
export function Settings(props: Props) {
  const { path, onOpen, onClose, subtitles, audioTracks } = props;
  const page = path.at(-1)!;
  const onBack = path.length > 1 ? props.onBack : undefined;
  const { chosen, online } = subtitles;
  const found = online.kind === "found" ? online.options : [];
  /** One row per language: the track in use if it is in that language, else the language's best with enough lines. */
  const languages = [...new Set(found.map((option) => option.tag!))].sort((a, b) =>
    found.find((o) => o.tag === a)!.label.localeCompare(found.find((o) => o.tag === b)!.label),
  );
  const bestOf = (tag: string) =>
    chosen?.tag === tag && chosen.source?.kind === "online"
      ? chosen
      : (found.find((option) => option.tag === tag && option.few === undefined) ??
        found.find((option) => option.tag === tag)!);
  const wanted = [...preferredLanguages(preferences().subtitles), "en"];
  const near = languages.filter((tag) => wanted.includes(languageCode(tag) ?? "") || chosen?.tag === tag);
  const versions = chosen?.source?.kind === "online" ? found.filter((option) => option.tag === chosen.tag) : [];
  const select = (option: SubtitleOption | null) => subtitles.choose(option?.key ?? null);
  const sync = props.autoSync;

  const track = (option: SubtitleOption) => (
    <MenuChoice
      key={option.key}
      checked={option.key === chosen?.key}
      disabled={option.source === null}
      detail={option.detail}
      mark={option.source?.kind === "online" ? <Online exact={option.exact} /> : undefined}
      onSelect={() => select(option)}
    >
      {option.label}
    </MenuChoice>
  );

  switch (page) {
    case "main":
      return (
        <Menu page={page} title="Settings" onClose={onClose}>
          <MenuLink label="Subtitles" value={chosen?.label ?? "Off"} onOpen={() => onOpen("subtitles")} />
          {audioTracks.length > 1 && (
            <MenuLink
              label="Audio"
              value={audioLabel(audioTracks.find((t) => t.stream === props.audio) ?? audioTracks[0]!)}
              onOpen={() => onOpen("audio")}
            />
          )}
          {props.source !== null && <MenuLink label="Switch source" value={props.source} onOpen={props.onSources} />}
          <MenuLink
            label="Speed"
            value={props.speed === 1 ? "Normal" : `${props.speed}×`}
            onOpen={() => onOpen("speed")}
          />
          <MenuLink
            label="Skip intros and credits"
            value={SKIP_MODES.find(([mode]) => mode === props.skip)![1]}
            onOpen={() => onOpen("skip")}
          />
          <MenuLink label="Subtitle style" onOpen={() => onOpen("style")} />
        </Menu>
      );

    case "subtitles":
      return (
        <Menu page={page} title="Subtitles" onBack={onBack} onClose={onClose}>
          <MenuChoice checked={chosen === null} onSelect={() => select(null)}>
            Off
          </MenuChoice>
          {subtitles.local.map(track)}
          <MenuSection title="Found online">
            {online.kind === "looking" && <MenuNote>Looking for subtitles online.</MenuNote>}
            {online.kind === "nothing" && <MenuNote>No subtitles were found online for this video.</MenuNote>}
            {online.kind === "failed" && <MenuNote>The online lookup did not answer.</MenuNote>}
            {near.map((tag) => track(bestOf(tag)))}
            {versions.length > 1 && (
              <MenuLink
                label={`Other ${chosen!.label} versions`}
                value={String(versions.length - 1)}
                onOpen={() => onOpen("versions")}
              />
            )}
            {languages.length > near.length && (
              <MenuLink
                label={near.length ? "More languages" : "Languages"}
                value={String(languages.length - near.length)}
                onOpen={() => onOpen("languages")}
              />
            )}
          </MenuSection>
          <MenuSection title="Timing and look">
            {chosen ? (
              <>
                <MenuToggle
                  label="Auto sync"
                  checked={sync.on}
                  disabled={sync.pictures || sync.few !== null}
                  detail={autoSyncText(sync)}
                  onToggle={() => sync.setOn(!sync.on)}
                />
                <MenuRow label={shiftedText(sync)}>
                  <MenuButton label="Show subtitles 0.1 s earlier (G)" onPress={() => sync.shiftBy(-0.1)}>
                    <MinusIcon className="size-4 fill-ink" />
                  </MenuButton>
                  <MenuButton label="Reset to the original timing" dimmed={sync.shifted === 0} onPress={sync.reset}>
                    <ResetIcon />
                  </MenuButton>
                  <MenuButton label="Show subtitles 0.1 s later (H)" onPress={() => sync.shiftBy(0.1)}>
                    <PlusIcon className="size-4 fill-ink" />
                  </MenuButton>
                </MenuRow>
                {props.onBetter && <MenuItem label="Switch to one that fits" onPress={props.onBetter} />}
                {sync.on &&
                  !props.onBetter &&
                  (sync.drifts || sync.state === "nomatch" || (sync.state === "unsure" && !sync.synced)) &&
                  versions.length > 1 && <MenuLink label="Try another subtitle" onOpen={() => onOpen("versions")} />}
              </>
            ) : (
              <MenuNote>Turn a subtitle on to shift its timing.</MenuNote>
            )}
            <MenuLink label="Style" onOpen={() => onOpen("style")} />
          </MenuSection>
        </Menu>
      );

    case "languages":
      return (
        <Menu page={page} title="Languages" onBack={onBack} onClose={onClose}>
          {languages.filter((tag) => !near.includes(tag)).map((tag) => track(bestOf(tag)))}
        </Menu>
      );

    case "versions":
      return (
        <Menu page={page} title={`${chosen?.label ?? "Online"} versions`} onBack={onBack} onClose={onClose}>
          {versions.map(track)}
          <MenuNote>
            A version made for another release can run early or late. Auto sync can move it, or shift it with G and H.
          </MenuNote>
        </Menu>
      );

    case "style":
      return (
        <Menu page={page} title="Subtitle style" onBack={onBack} onClose={onClose}>
          <MenuRow label="Size">
            {SIZES.map(([short, label, scale]) => (
              <MenuButton
                key={short}
                label={`${label} subtitles`}
                pressed={props.style.scale === scale}
                onPress={() => props.onStyle({ scale })}
              >
                {short}
              </MenuButton>
            ))}
          </MenuRow>
          <MenuRow label="Background">
            {BACKINGS.map(([label, backing]) => (
              <MenuButton
                key={backing}
                label={`${label} behind subtitles`}
                pressed={props.style.backing === backing}
                onPress={() => props.onStyle({ backing })}
              >
                {label}
              </MenuButton>
            ))}
          </MenuRow>
          <MenuRow label="Height">
            <input
              type="range"
              name="subtitle-height"
              aria-label="Subtitle height above the bottom edge"
              data-item=""
              min={2}
              max={40}
              step={1}
              value={props.style.lift}
              onChange={(event) => props.onStyle({ lift: Number(event.target.value) })}
              className="slider w-32"
              style={{ "--level": `${((props.style.lift - 2) / 38) * 100}%` } as CSSProperties}
            />
          </MenuRow>
        </Menu>
      );

    case "audio":
      return (
        <Menu page={page} title="Audio" onBack={onBack} onClose={onClose}>
          {audioTracks.map((option) => (
            <MenuChoice
              key={option.stream}
              checked={option.stream === props.audio}
              detail={audioDetail(option)}
              onSelect={() => props.onAudio(option.stream)}
            >
              {audioLabel(option)}
            </MenuChoice>
          ))}
        </Menu>
      );

    case "speed":
      return (
        <Menu page={page} title="Speed" onBack={onBack} onClose={onClose}>
          {SPEEDS.map((speed) => (
            <MenuChoice key={speed} checked={speed === props.speed} onSelect={() => props.onSpeed(speed)}>
              {speed === 1 ? "Normal" : `${speed}×`}
            </MenuChoice>
          ))}
        </Menu>
      );

    case "skip":
      return (
        <Menu page={page} title="Skip intros, recaps and credits" onBack={onBack} onClose={onClose}>
          {SKIP_MODES.map(([mode, , label, detail]) => (
            <MenuChoice key={mode} checked={mode === props.skip} detail={detail} onSelect={() => props.onSkip(mode)}>
              {label}
            </MenuChoice>
          ))}
          <MenuNote>Times come from IntroDB, for episodes and films played by title.</MenuNote>
        </Menu>
      );
  }
}
