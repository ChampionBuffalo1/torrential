import { ArrowDownIcon, ArrowLeftIcon, CheckIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { ForwardIcon } from "@heroicons/react/20/solid";
import { PlayIcon } from "@heroicons/react/24/solid";
import { type CSSProperties, type ReactNode, type Ref, useContext, useEffect, useRef, useState } from "react";
import type { ApiError, Job, PlayInfo, UpNext } from "../api";
import { bytes, count, day, percent, rate, sentence } from "../lib/format";
import { useJob, waiting } from "../lib/jobs";
import { readable } from "../lib/release";
import { isTv } from "../lib/tv";
import { Blank, Picture } from "../titles/Picture";
import { Button } from "../ui/Button";
import { MagnetIcon } from "../ui/MagnetIcon";
import { Spinner } from "../ui/Spinner";
import { startedByItself, stillWatching } from "./autoplay";
import { IndexContext, usePlayer } from "./context";
import { useFileShare } from "./downloaded";
import type { Fetching } from "./ffmpeg";
import { undoesSkip } from "./keys";
import { useVideo } from "./video";

/** A name for what plays, over the picture. */
export interface Heading {
  title: string;
  /** Under the title: an episode's number and name, a film's year, or a release's tags. */
  detail: string | null;
}

/**
 * A release by its name, and by `file` when the torrent has several videos. A file of a season reads as the show over
 * the episode. A single film reads as its title over its tags.
 */
export function releaseHeading(name: string, file: string | null): Heading {
  const release = readable(name);
  const own = file ? readable(file) : null;
  const whole = own ? `${own.title} ${own.tags}`.trim() : null;
  const episode = whole && whole.startsWith(release.title) ? whole.slice(release.title.length).trim() : whole;
  return { title: release.title, detail: episode || release.tags || null };
}

/**
 * How the download is doing, in a few words. Nothing once it is done. `share` is how much of the
 * playing file has downloaded, shown in place of the whole torrent's share.
 */
export function Readout({ job, share }: { job: Job; share?: number | null }) {
  const { progress } = job;
  const shown = share !== undefined ? share : progress.size ? progress.verified / progress.size : null;
  const waits = waiting(job);
  if (waits) return <div>{waits}</div>;
  switch (job.state) {
    case "downloading":
      return (
        <div className="flex items-center gap-1 tabular-nums">
          <ArrowDownIcon className="size-4 shrink-0 fill-action" />
          {rate(progress.down_rate)} · {count(progress.peers, "peer")}
          {shown !== null ? ` · ${percent(shown)}` : ""}
        </div>
      );
    case "metadata":
      return <div>Finding peers</div>;
    case "queued":
      return <div>Waiting for a download slot</div>;
    case "checking":
      return <div>Checking files on disk</div>;
    case "paused":
      return <div>Download paused</div>;
    case "error":
      return <div className="text-error">{sentence(job.error?.message ?? "The download failed")}</div>;
    case "done":
      return null;
  }
}

/** The download behind the video, as it is now. Only what calls this renders when the download moves. */
export function usePlayingJob(play: PlayInfo): Job {
  return useJob(play.id) ?? play.job;
}

/** The readout of the playing video's own download, with how much of the video itself has arrived. */
export function PlayingReadout({ play }: { play: PlayInfo }) {
  const job = usePlayingJob(play);
  return <Readout job={job} share={useFileShare(job, play.video)} />;
}

interface TopBarProps {
  /** What plays, once known. */
  heading: Heading | null;
  /** How the download is doing, at the right. */
  readout?: ReactNode;
  onBack: () => void;
}

/** The title at the top left, over a scrim, with the way back and the download's state. */
export function TopBar({ heading, readout, onBack }: TopBarProps) {
  const title = heading?.title;
  const under = heading?.detail;
  return (
    <header className="flex items-start gap-2 bg-linear-to-b from-black/80 via-black/40 to-transparent pt-(--edge-top) pr-(--edge-right) pb-16 pl-(--edge-left)">
      <button
        type="button"
        aria-label="Back (Esc)"
        title="Back (Esc)"
        onClick={onBack}
        className="relative flex size-10 shrink-0 items-center justify-center rounded-full hover:bg-white/15 pointer-coarse:size-11"
      >
        <ArrowLeftIcon className="size-4 fill-ink" />
      </button>
      <div className="flex min-w-0 flex-1 flex-col py-0.5 text-over-video">
        {title && <h1 className="truncate text-base font-medium text-ink">{title}</h1>}
        {under && (
          <p title={under} className="truncate text-sm text-ink/60">
            {under}
          </p>
        )}
      </div>
      {readout && <div className="shrink-0 py-2.5 text-sm text-ink/75 text-over-video max-sm:hidden">{readout}</div>}
    </header>
  );
}

/** One step toward playing. */
export interface Step {
  title: string;
  /** Said under the step while it runs. */
  detail: ReactNode;
}

/** The steps toward the first frame: those done, the one running, and those to come. `waiting` marks a step that waits on the person. */
export function Steps({ steps, step, waiting = false }: { steps: Step[]; step: number; waiting?: boolean }) {
  return (
    <ol role="list" aria-label="Starting" className="flex flex-col gap-3">
      {steps.map((stage, at) => (
        <li
          key={at}
          aria-current={at === step ? "step" : undefined}
          data-state={at < step ? "done" : at === step ? "now" : "next"}
          className="group/step flex items-start gap-3 text-base text-pencil data-[state=done]:text-soft data-[state=now]:text-ink"
        >
          <div className="flex h-lh w-5 shrink-0 items-center justify-center">
            {at < step && <CheckIcon className="size-4 fill-action" />}
            {at === step &&
              (waiting ? <div className="size-2 rounded-full bg-ink" /> : <Spinner className="size-4 text-ink" />)}
            {at > step && <div className="size-1.5 rounded-full bg-rule" />}
          </div>
          <div className="flex min-w-0 flex-col gap-0.5">
            <p className="group-data-[state=now]/step:font-medium">{stage.title}</p>
            {at === step && stage.detail && (
              <p className="max-w-[52ch] text-sm text-pretty text-pencil tabular-nums">{stage.detail}</p>
            )}
          </div>
        </li>
      ))}
    </ol>
  );
}

/** What the last step waits for. */
function ReadyDetail() {
  return useContext(IndexContext) ? "Waiting for the video index." : "Buffering the first seconds.";
}

/** Reading a video once it downloads, then buffering it: the last two steps of every play. */
export const READING: Step[] = [
  { title: "Reading the video", detail: "Downloading its first pieces to see what is inside." },
  { title: "Getting ready to play", detail: <ReadyDetail /> },
];

const STEPS: Step[] = [
  {
    title: "Finding the files",
    detail: "Asking peers what is in this torrent. With few peers this can take up to a minute.",
  },
  ...READING,
];

interface StartingProps {
  /** The step in progress: 0 finding the files, 1 reading the video, 2 buffering. */
  step: 0 | 1 | 2;
  name: string | null;
  /** How the download is doing, under the steps. */
  readout: ReactNode;
  /** Where the torrent came from, such as a magnet link, over its name. */
  source?: string | null;
}

/** Where what plays came from, over its name. */
export function SourceLabel({ source }: { source: string }) {
  return (
    <p className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-action">
      <MagnetIcon className="size-3.5" />
      {source}
    </p>
  );
}

/** The screen before the first frame of a torrent's video: what is being played, and which step toward playing is running. */
export function Starting({ step, name, readout, source = null }: StartingProps) {
  const release = name ? readable(name) : null;
  return (
    <div className="absolute inset-0 flex items-end bg-radial-[at_15%_95%] from-raised to-black to-70% pr-[max(--spacing(6),7vw,env(safe-area-inset-right))] pb-[max(--spacing(8),11vh)] pl-[max(--spacing(6),7vw,env(safe-area-inset-left))]">
      <div className="flex max-w-xl animate-appear flex-col gap-8 motion-reduce:animate-none">
        {(release || source) && (
          <div className="flex flex-col gap-2">
            {source && <SourceLabel source={source} />}
            {release && (
              <h1 className="text-3xl font-semibold tracking-tight text-balance text-ink sm:text-4xl">
                {release.title}
              </h1>
            )}
            {release?.tags && <p className="text-sm text-pencil">{release.tags}</p>}
          </div>
        )}
        <Steps steps={STEPS} step={step} />
        <div className="min-h-5 text-sm text-soft">{readout}</div>
      </div>
    </div>
  );
}

/** How far the engine's ffmpeg download is, while it fetches the ffmpeg this file needs. */
export function FfmpegReadout({ fetching: { done, size } }: { fetching: Fetching }) {
  if (done >= size) return <div>Unpacking ffmpeg</div>;
  return (
    <div className="tabular-nums">
      Fetching ffmpeg, which converts this file for the browser · {bytes(done)} of {bytes(size)}
    </div>
  );
}

/** The spinner waits this long, so short seeks and quick refills do not flash it. */
const PATIENCE_MS = 450;
/** With no bytes arriving for this long, the wait is on the swarm. */
const STALLED_MS = 8000;

/**
 * Shown when playback has to wait in the middle of a video. Says what it is waiting for: pieces
 * arriving at some rate from some peers, or a swarm that is sending nothing.
 */
export function Buffering({ play, quiet = false }: { play: PlayInfo; quiet?: boolean }) {
  const job = usePlayingJob(play);
  const waiting = useVideo(usePlayer().video, (state) => state.started && state.waiting && !state.ended);
  const [patient, setPatient] = useState(true);
  const [stalled, setStalled] = useState(false);
  const flowing = job.progress.down_rate > 0;
  const fetching = job.state !== "done";

  useEffect(() => {
    setPatient(true);
    if (!waiting) return;
    const timer = setTimeout(() => setPatient(false), PATIENCE_MS);
    return () => clearTimeout(timer);
  }, [waiting]);
  useEffect(() => {
    setStalled(false);
    if (!waiting || flowing || !fetching) return;
    const timer = setTimeout(() => setStalled(true), STALLED_MS);
    return () => clearTimeout(timer);
  }, [waiting, flowing, fetching]);

  if (!waiting || patient) return null;
  const { progress } = job;
  return (
    <div
      role="status"
      className="pointer-events-none absolute inset-0 flex items-center justify-center p-6 text-center"
    >
      <div className="flex flex-col items-center gap-3 rounded-2xl bg-black/55 px-6 py-5 backdrop-blur-md">
        <Spinner className="size-8 text-white" />
        {fetching && !quiet && (
          <p className="max-w-[40ch] text-sm text-pretty text-white/90 tabular-nums">
            {job.state !== "downloading"
              ? "This part of the video has not downloaded, and the download is not running."
              : stalled
                ? "No peer is sending this part right now. Playback continues as soon as one does."
                : `Waiting for pieces · ${rate(progress.down_rate)} from ${count(progress.peers, "peer")}`}
          </p>
        )}
      </div>
    </div>
  );
}

/** Shown while a chosen audio track loads; playback stays paused until the new track starts. */
export function SwitchingAudio({ label }: { label: string }) {
  return (
    <div
      role="status"
      className="pointer-events-none absolute inset-0 flex items-center justify-center p-6 text-center"
    >
      <div className="flex items-center gap-3 rounded-2xl bg-black/55 px-6 py-5 backdrop-blur-md">
        <Spinner className="size-6 text-white" />
        <p className="text-sm text-pretty text-white/90">Switching audio to {label}…</p>
      </div>
    </div>
  );
}

const UP_NEXT_SECONDS = 10;

/** The video after this one. A torrent's next video has only its name. */
export interface NextUp {
  name: string;
  /** `S1 E4`, for an episode. */
  code?: string;
  /** The episode's still, or null when the catalog has none. */
  still?: string | null;
  overview?: string | null;
  /** Minutes. */
  runtime?: number | null;
  /** How ready it is, as `NextStatus` says. */
  status?: ReactNode;
}

/** A key that does what its button does. Screen readers hear it from the button's `aria-keyshortcuts`. */
export function KeyChip({ children, className = "bg-white/15 text-ink" }: { children: string; className?: string }) {
  return (
    <kbd aria-hidden="true" className={`rounded px-1.5 font-sans text-xs/5 font-semibold ${className}`}>
      {children}
    </kbd>
  );
}

/** The button that plays the next episode, as N does. */
export function PlayNext({
  label = "Play next",
  icon = false,
  className = "",
  autoFocus,
  onClick,
}: {
  label?: string;
  icon?: boolean;
  className?: string;
  autoFocus?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-keyshortcuts="N"
      autoFocus={autoFocus}
      onClick={onClick}
      className={`inline-flex items-center justify-center gap-2 rounded-lg bg-action font-medium text-paper hover:brightness-110 ${className}`}
    >
      {icon && <PlayIcon className="size-4 fill-paper" />}
      {label}
      <KeyChip className="bg-paper/15 text-paper">N</KeyChip>
    </button>
  );
}

/** The next episode's still, which plays it, with its runtime and anything drawn along its bottom edge. */
export function NextStill({
  next,
  large = false,
  onPlay,
  children,
}: {
  next: NextUp;
  /** The end screen's, rather than the card's. */
  large?: boolean;
  onPlay: () => void;
  children?: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={`Play ${next.code ?? ""} ${next.name}`.trim()}
      tabIndex={-1}
      onClick={onPlay}
      className={`group/still relative shrink-0 overflow-hidden bg-raised outline-1 -outline-offset-1 outline-white/10 ${large ? "aspect-video w-120 max-w-full rounded-xl" : "h-18 w-32 rounded-lg"}`}
    >
      <Picture
        src={next.still ?? null}
        alt=""
        className="absolute inset-0 size-full object-cover"
        fallback={<Blank kind="series" />}
      />
      <span
        className={`absolute top-1/2 left-1/2 flex -translate-1/2 items-center justify-center rounded-full bg-black/60 group-hover/still:bg-black/80 ${large ? "size-16" : "size-8"}`}
      >
        <PlayIcon className={`fill-ink ${large ? "size-6" : "size-3.5"}`} />
      </span>
      {!large && next.runtime ? (
        <span className="absolute right-1 bottom-1 rounded bg-black/75 px-1 text-[0.6875rem]/4 font-medium text-ink tabular-nums">
          {next.runtime} min
        </span>
      ) : null}
      {children}
    </button>
  );
}

/** How ready the next episode is: on disk, on its way, or when it aired. `upNext` is null before the engine says. */
export function nextStatusText(upNext: UpNext | null, aired: number | null): string | null {
  switch (upNext?.state) {
    case "ready":
      return "Ready to play";
    case "fetching":
      return `Getting ready${upNext.rate > 0 ? ` · ${rate(upNext.rate)}` : ""}`;
    default:
      return aired === null ? null : day(aired);
  }
}

/** `nextStatusText`, with a green dot once it is ready and a spinner while it comes. */
export function NextStatus({
  upNext,
  aired,
  runtime = null,
  className = "text-xs",
}: {
  upNext: UpNext | null;
  /** Unix seconds. */
  aired: number | null;
  /** Minutes, said after the rest. */
  runtime?: number | null;
  className?: string;
}) {
  const state = upNext?.state ?? "none";
  const line = [nextStatusText(upNext, aired), runtime ? `${runtime} min` : null].filter(Boolean).join(" · ");
  if (!line) return null;
  return (
    <p className={`flex items-center gap-1.5 text-soft tabular-nums ${className}`}>
      {state === "ready" && <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-action" />}
      {state === "fetching" && (
        <span
          aria-hidden="true"
          className="size-3 shrink-0 animate-spin rounded-full border-2 border-current/20 border-t-current motion-reduce:animate-[spin_3s_linear_infinite]"
        />
      )}
      {line}
    </p>
  );
}

interface UpNextCardProps {
  next: NextUp;
  /** Above the controls while they show, in the corner while they hide. */
  lifted: boolean;
  inert: boolean;
  onPlay: () => void;
  onClose: () => void;
}

/** The next episode near the end of this one, with the way to play it now. */
export function UpNextCard({ next, lifted, inert, onPlay, onClose }: UpNextCardProps) {
  return (
    <section
      aria-label="Up next"
      inert={inert}
      data-lifted={lifted ? "" : undefined}
      className="absolute right-(--edge-right) bottom-(--edge-bottom) z-10 flex w-85 max-w-[calc(100%-var(--edge-left)-var(--edge-right))] animate-appear flex-col gap-3 rounded-xl bg-raised/95 p-3 shadow-lg shadow-black/40 inset-ring inset-ring-white/10 backdrop-blur-md transition-[bottom] duration-300 data-lifted:bottom-28 motion-reduce:animate-none motion-reduce:transition-none"
    >
      <div className="flex items-start gap-3">
        <NextStill next={next} onPlay={onPlay} />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5 pr-5">
          <p className="text-xs text-soft">Up next · {next.code}</p>
          <h2 title={next.name} className="line-clamp-2 text-sm font-semibold wrap-anywhere text-ink">
            {next.name}
          </h2>
          {next.status}
        </div>
      </div>
      <PlayNext icon onClick={onPlay} className="h-10 w-full text-sm" />
      <button
        type="button"
        aria-label="Hide Up next"
        title="Hide"
        onClick={onClose}
        className="absolute top-2 right-2 hit-area flex size-7 items-center justify-center rounded-lg hover:bg-white/10"
      >
        <XMarkIcon className="size-4 fill-soft" />
      </button>
    </section>
  );
}

/** How long the Undo of an automatic skip stays. */
const UNDO_MS = 5000;

/** The corner the Skip button and the Undo share with Up next, above the controls while they show. */
const CORNER =
  "absolute right-(--edge-right) bottom-(--edge-bottom) z-10 animate-appear shadow-lg shadow-black/40 transition-[bottom] duration-300 data-lifted:bottom-28 motion-reduce:animate-none motion-reduce:transition-none";

interface SkipButtonProps {
  label: string;
  lifted: boolean;
  inert: boolean;
  onSkip: () => void;
}

/** Jumps past the recap, intro or credits playing, as S does. */
export function SkipButton({ label, lifted, inert, onSkip }: SkipButtonProps) {
  return (
    <button
      type="button"
      aria-keyshortcuts="S"
      autoFocus={isTv()}
      inert={inert}
      data-lifted={lifted ? "" : undefined}
      onClick={onSkip}
      className={`${CORNER} inline-flex h-9 items-center gap-2 rounded-lg bg-ink pr-2 pl-3 text-sm font-medium text-paper hover:brightness-110 pointer-coarse:h-11`}
    >
      <ForwardIcon className="size-4 fill-paper" />
      {label}
      <KeyChip className="bg-paper/15 text-paper">S</KeyChip>
    </button>
  );
}

interface NoteProps {
  lifted: boolean;
  inert: boolean;
  icon: ReactNode;
  title: string;
  detail?: string | null;
  undoRef?: Ref<HTMLButtonElement>;
  /** Shown in the button and announced as its key. */
  undoKey?: string;
  /** What the button says. */
  action?: string;
  onAct: () => void;
  onDone: () => void;
}

/** The card behind the skip and sync notes. */
function Note({ lifted, inert, icon, title, detail, undoRef, undoKey, action = "Undo", onAct, onDone }: NoteProps) {
  useEffect(() => {
    const timer = setTimeout(onDone, UNDO_MS);
    return () => clearTimeout(timer);
  }, [onDone]);
  return (
    <div
      role="status"
      inert={inert}
      data-lifted={lifted ? "" : undefined}
      className={`${CORNER} flex flex-col overflow-hidden rounded-xl bg-raised/95 inset-ring inset-ring-white/10 backdrop-blur-md`}
    >
      <div className="flex items-center gap-3 py-2 pr-2 pl-3.5">
        {icon}
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="text-sm font-medium text-ink">{title}</span>
          {detail && <span className="text-xs text-pencil">{detail}</span>}
        </div>
        <button
          ref={undoRef}
          type="button"
          aria-keyshortcuts={undoKey}
          onClick={onAct}
          className="inline-flex h-8 items-center gap-2 rounded-lg pr-2 pl-3 text-sm font-medium text-ink inset-ring inset-ring-white/10 hover:bg-white/10 pointer-coarse:h-11"
        >
          {action}
          {undoKey && <KeyChip>{undoKey}</KeyChip>}
        </button>
      </div>
      <div className="h-0.75 bg-white/15">
        <div
          className="h-full origin-left animate-drain bg-ink motion-reduce:animate-none"
          style={{ animationDuration: `${UNDO_MS}ms` } as CSSProperties}
        />
      </div>
    </div>
  );
}

interface SkippedNoteProps {
  /** `the intro`, `the recap`, `the recap and the intro`, or `the credits`. */
  what: string;
  lifted: boolean;
  inert: boolean;
  /** Enter undoes the skip, unless something open over the picture needs the key. */
  enter: boolean;
  onUndo: () => void;
  onDone: () => void;
}

/** Says what was skipped by itself, with the way back, for a few seconds. On a TV it holds focus while it shows. */
export function SkippedNote({ what, lifted, inert, enter, onUndo, onDone }: SkippedNoteProps) {
  const undo = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!enter) return;
    const pressed = (event: KeyboardEvent) => {
      if (!undoesSkip(event)) return;
      // Keeps Enter from also pressing the focused button, or pausing on a TV.
      event.preventDefault();
      event.stopPropagation();
      onUndo();
    };
    addEventListener("keydown", pressed, true);
    return () => removeEventListener("keydown", pressed, true);
  }, [enter, onUndo]);
  useEffect(() => {
    if (!isTv()) return;
    const before = document.activeElement as HTMLElement | null;
    undo.current?.focus();
    return () => {
      if (document.activeElement === undo.current || document.activeElement === document.body) before?.focus();
    };
  }, []);
  return (
    <Note
      lifted={lifted}
      inert={inert}
      icon={<ForwardIcon className="size-4 shrink-0 fill-action" />}
      title={`Skipped ${what}`}
      undoRef={undo}
      undoKey="Enter"
      onAct={onUndo}
      onDone={onDone}
    />
  );
}

interface SyncedNoteProps {
  title: string;
  detail: string | null;
  /** The controls are showing, so it sits above them. */
  lifted: boolean;
  inert: boolean;
  onUndo: () => void;
  onDone: () => void;
}

/** Says a subtitle was synced, with a way back, for a few seconds, without taking the focus. */
export function SyncedNote({ title, detail, lifted, inert, onUndo, onDone }: SyncedNoteProps) {
  return (
    <Note
      lifted={lifted}
      inert={inert}
      icon={<CheckIcon className="size-4 shrink-0 fill-action" />}
      title={title}
      detail={detail}
      onAct={onUndo}
      onDone={onDone}
    />
  );
}

interface OfferNoteProps {
  lifted: boolean;
  inert: boolean;
  onSwitch: () => void;
  onDone: () => void;
}

/** Offers another subtitle when the one showing drifts, for a few seconds, without taking the focus. */
export function OfferNote({ lifted, inert, onSwitch, onDone }: OfferNoteProps) {
  return (
    <Note
      lifted={lifted}
      inert={inert}
      icon={null}
      title="This subtitle drifts"
      detail="Another version fits the speech better"
      action="Switch"
      onAct={onSwitch}
      onDone={onDone}
    />
  );
}

/** The countdown to the next video, as a bar that fills. */
function Countdown({ className }: { className: string }) {
  return (
    <div className={`overflow-hidden bg-white/15 ${className}`}>
      <div
        className="h-full origin-left animate-countdown bg-ink motion-reduce:animate-none"
        style={{ animationDuration: `${UP_NEXT_SECONDS}s` } as CSSProperties}
      />
    </div>
  );
}

interface EndedProps {
  /** The next video, when there is one. */
  next: NextUp | null;
  onNext: () => void;
  onReplay: () => void;
  onBack: () => void;
  /** What the way back says. */
  back?: string;
}

/**
 * The end of a video. A season goes on to its next episode after a countdown that can be cancelled, unless the last few
 * started by themselves, when it asks whether anyone is still watching.
 */
export function Ended({ next, onNext, onReplay, onBack, back = "Back to search" }: EndedProps) {
  const [asking] = useState(() => next !== null && stillWatching());
  const [left, setLeft] = useState(next && !asking ? UP_NEXT_SECONDS : null);
  useEffect(() => {
    if (left === null) return;
    if (left === 0) {
      startedByItself();
      return onNext();
    }
    const timer = setTimeout(() => setLeft(left - 1), 1000);
    return () => clearTimeout(timer);
  }, [left, onNext]);

  const heading = next
    ? [left === null ? "Up next" : `Up next in ${left}`, next.code].filter(Boolean).join(" · ")
    : null;
  const size = next?.code ? "large" : "medium";
  const buttons = (
    <>
      {next && (
        <PlayNext
          label={asking ? "Play next" : "Play now"}
          autoFocus={isTv()}
          onClick={onNext}
          className={`pointer-coarse:min-h-11 ${size === "large" ? "px-4 py-2.5 text-base sm:py-2 sm:text-sm" : "px-3 py-1.5 text-sm"}`}
        />
      )}
      {left !== null && (
        <Button size={size} onClick={() => setLeft(null)}>
          Cancel
        </Button>
      )}
      <Button size={size} variant={next ? "secondary" : "primary"} autoFocus={isTv() && !next} onClick={onReplay}>
        Watch again
      </Button>
      {left === null && (
        <Button size={size} onClick={onBack}>
          {back}
        </Button>
      )}
    </>
  );

  if (next?.code) {
    return (
      <div className="absolute inset-0 flex items-center justify-center overflow-y-auto bg-black/80 p-6">
        <div className="flex w-full max-w-5xl animate-appear flex-col items-center gap-6 motion-reduce:animate-none sm:flex-row sm:gap-12">
          <NextStill next={next} large onPlay={onNext}>
            {left !== null && <Countdown className="absolute inset-x-0 bottom-0 h-1" />}
          </NextStill>
          <div className="flex w-full min-w-0 flex-1 flex-col gap-2 sm:max-w-md">
            {asking && <p className="text-lg font-medium text-ink">Still watching?</p>}
            <p className="text-sm text-soft tabular-nums" aria-live="polite">
              {heading}
            </p>
            <h2 title={next.name} className="line-clamp-3 text-3xl font-semibold tracking-tight wrap-anywhere text-ink">
              {next.name}
            </h2>
            {next.overview && <p className="line-clamp-3 text-sm text-pretty text-soft">{next.overview}</p>}
            {next.status}
            <div className="flex flex-wrap gap-2 pt-3">{buttons}</div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="absolute inset-0 flex flex-col items-center justify-center gap-6 bg-black/70 p-6 text-center">
      {next ? (
        <div className="flex max-w-[52ch] flex-col gap-1">
          {asking && <p className="pb-2 text-lg font-medium text-ink">Still watching?</p>}
          <p className="text-sm text-soft tabular-nums" aria-live="polite">
            {heading}
          </p>
          <h2 className="text-2xl font-semibold tracking-tight text-balance wrap-anywhere text-ink">{next.name}</h2>
        </div>
      ) : (
        <h2 className="text-lg font-medium text-ink">The end</h2>
      )}
      {left !== null && <Countdown className="h-0.5 w-48 rounded-full" />}
      <div className="flex flex-wrap justify-center gap-2">{buttons}</div>
    </div>
  );
}

interface ProblemProps {
  title: string;
  error?: ApiError;
  children?: ReactNode;
  /** The command that fixes it, shown to copy. */
  fix?: string;
  /** Opens the list of other sources, for a title that has them. */
  onSources?: (() => void) | null;
  /** Another way out, under the fix. */
  note?: ReactNode;
  /** A button between Try again and the way back. */
  also?: ReactNode;
  onRetry: () => void;
  onBack: () => void;
  /** What the way back says. */
  back?: string;
}

/** Playback cannot go on. Says why in the engine's words, and what to do. */
export function Problem({
  title,
  error,
  children,
  fix,
  note,
  also,
  onSources,
  onRetry,
  onBack,
  back = "Back to search",
}: ProblemProps) {
  return (
    <div
      role="alert"
      className="absolute inset-0 flex flex-col items-center justify-center gap-5 bg-black/70 p-6 text-center"
    >
      <div className="flex max-w-[52ch] flex-col gap-2">
        <h2 className="text-lg font-medium text-balance text-ink">{title}</h2>
        {error && <p className="text-sm text-pretty text-soft">{sentence(error.message)}</p>}
        {error?.hint && <p className="text-sm text-pretty text-pencil">{sentence(error.hint)}</p>}
        {children}
      </div>
      {fix && (
        <code className="rounded-lg bg-white/5 px-3 py-2 font-mono text-sm text-ink inset-ring inset-ring-white/10 select-all">
          {fix}
        </code>
      )}
      {note && <p className="max-w-[52ch] text-sm text-pretty text-pencil">{note}</p>}
      <div className="flex flex-wrap justify-center gap-2">
        <Button variant="primary" autoFocus={isTv()} onClick={onRetry}>
          Try again
        </Button>
        {also}
        {onSources && <Button onClick={onSources}>Other sources</Button>}
        <Button onClick={onBack}>{back}</Button>
      </div>
    </div>
  );
}
