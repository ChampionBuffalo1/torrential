import { PlayIcon } from "@heroicons/react/16/solid";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  type ApiError,
  asApiError,
  download,
  type FilesReply,
  files as listFiles,
  type Job,
  type PlayInfo,
  type TorrentFile,
} from "../api";
import { useUser } from "../lib/account";
import { bytes, count, list } from "../lib/format";
import { useJob } from "../lib/jobs";
import { parseLink, type TorrentLink } from "../lib/link";
import { setLinkMode, UNLISTED_STARTED } from "../lib/linkMode";
import { fileName, isVideoFile, readable } from "../lib/release";
import { forgetPosition, position, savePosition } from "../lib/storage";
import { goBack, homePath, Link, navigate, watchPath } from "../router";
import { Button } from "../ui/Button";
import { WORTH_SAVING } from "../wire";
import {
  FfmpegReadout,
  PlayingReadout,
  Problem,
  READING,
  Readout,
  releaseHeading,
  SourceLabel,
  Starting,
  Steps,
  TopBar,
} from "./Chrome";
import { usePlayerPage } from "./page";
import { type Memory, type Neighbor, Playback, type PlaybackProps, type Shown } from "./Playback";
import { useSession } from "./session";

const INFOHASH = /^[0-9a-f]{40}$/;
const SUBTITLE_FILE = /\.(srt|ass|ssa|vtt|sub|idx)$/i;

/** The link each download ID in the address bar stands for. Kept in memory only. */
const linkOf = new Map<string, string>();

/** Stays the same when a link in the address bar gives way to its download ID, so the play goes on. */
export function playerKey(ref: string, file: number | null): string {
  return `${linkOf.get(ref) ?? ref}:${file}`;
}

interface Props {
  /** A release or download ID, magnet link, infohash, or .torrent URL. */
  target: string;
  /** The file to play, or null to look at the torrent's files first. */
  file: number | null;
  /** Asks which video to play even when the torrent has one. */
  choose: boolean;
}

type Listing = { kind: "finding" } | { kind: "found"; reply: FilesReply } | { kind: "failed"; error: ApiError };

function useListing(target: string | null, attempt: number): Listing {
  const [listing, setListing] = useState<Listing>({ kind: "finding" });
  useEffect(() => {
    if (target === null) return;
    const stop = new AbortController();
    setListing({ kind: "finding" });
    listFiles(target, stop.signal).then(
      (reply) => setListing({ kind: "found", reply }),
      (thrown) => !stop.signal.aborted && setListing({ kind: "failed", error: asApiError(thrown) }),
    );
    return () => stop.abort();
  }, [target, attempt]);
  return listing;
}

/** The player page: finds the torrent's files, asks which video when it holds several, then plays. */
export function Player({ target: ref, file, choose }: Props) {
  const target = linkOf.get(ref) ?? ref;
  const link = useMemo(() => parseLink(target), [target]);
  const [attempt, setAttempt] = useState(0);
  const listing = useListing(file === null ? target : null, attempt);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  const back = useCallback(() => goBack("/"), []);

  if (file === null && listing.kind !== "found") {
    return <Finding target={target} link={link} listing={listing} onRetry={retry} onBack={back} />;
  }
  if (file === null && listing.kind === "found") {
    const videos = playingOrder(listing.reply.files);
    if (videos.length > 1 || (choose && videos.length > 0)) {
      return <Chooser target={target} link={link} reply={listing.reply} videos={videos} onBack={back} />;
    }
  }
  return <TorrentPlayer shown={ref} target={target} link={link} file={file} onBack={back} />;
}

/** The torrent's videos in playing order. */
function playingOrder(files: TorrentFile[]): TorrentFile[] {
  return files.filter((f) => isVideoFile(f.path)).sort((a, b) => a.path.localeCompare(b.path, "en", { numeric: true }));
}

function sourceOf(link: TorrentLink | null): string | null {
  if (!link) return null;
  if (link.kind === "magnet") return "From a magnet link";
  if (link.kind === "url") return "From a .torrent file";
  return "From an infohash";
}

/** How finding the files is going: the peers so far, and the DHT search until the first one answers. */
function FindingReadout({ job }: { job: Job | null }) {
  if (job && job.state !== "metadata") return <Readout job={job} />;
  const peers = job?.progress.peers ?? 0;
  return (
    <div className="tabular-nums">
      {[job && count(peers, "peer"), peers === 0 && "DHT searching"].filter(Boolean).join(" · ")}
    </div>
  );
}

interface FailedProps {
  error: ApiError;
  name: string | null;
  link: TorrentLink | null;
  onRetry: () => void;
  onBack: () => void;
}

/** A torrent that cannot start. When no peer sent its files, offers a search for it by name. */
function Failed({ error, name, link, onRetry, onBack }: FailedProps) {
  const timedOut = error.code === "metadata_timeout";
  const title = name ? readable(name).title : null;
  const search = () => {
    setLinkMode(false);
    navigate(homePath(title!));
  };
  return (
    <Problem
      title={timedOut ? "This torrent cannot start" : "This video cannot start"}
      error={error}
      onRetry={onRetry}
      onBack={onBack}
      also={timedOut && title ? <Button onClick={search}>Search for “{title}”</Button> : undefined}
    >
      {timedOut && link && link.kind !== "url" && (
        <dl className="mx-auto mt-3 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-5 gap-y-1.5 text-left text-sm">
          <dt className="text-pencil">Infohash</dt>
          <dd className="font-mono text-[0.8125rem] break-all text-soft">{link.hash}</dd>
        </dl>
      )}
    </Problem>
  );
}

interface FindingProps {
  target: string;
  link: TorrentLink | null;
  listing: Exclude<Listing, { kind: "found" }>;
  onRetry: () => void;
  onBack: () => void;
}

/** Waiting for the torrent's list of files. */
function Finding({ target, link, listing, onRetry, onBack }: FindingProps) {
  const job = useJob(INFOHASH.test(target) ? target : null);
  const name = job?.name ?? (link?.kind === "magnet" ? link.name : null);
  usePlayerPage(name && readable(name).title, false, onBack);
  return (
    <main className="fixed inset-0 bg-black text-soft">
      <div className="relative size-full">
        {listing.kind === "failed" ? (
          <Failed error={listing.error} name={name} link={link} onRetry={onRetry} onBack={onBack} />
        ) : (
          <Starting step={0} name={name} source={sourceOf(link)} readout={<FindingReadout job={job} />} />
        )}
        <div className="absolute inset-x-0 top-0 z-10">
          <TopBar heading={listing.kind === "failed" && name ? releaseHeading(name, null) : null} onBack={onBack} />
        </div>
      </div>
    </main>
  );
}

/** The line that names the files that are not videos. */
function otherFiles(files: TorrentFile[]): string | null {
  const others = files.filter((f) => !isVideoFile(f.path));
  const subtitles = others.filter((f) => SUBTITLE_FILE.test(f.path)).length;
  const rest = others.filter((f) => !SUBTITLE_FILE.test(f.path)).map((f) => fileName(f.path));
  const named = rest.length > 3 ? [...rest.slice(0, 2), count(rest.length - 2, "other file")] : rest;
  const parts = [...(subtitles ? [count(subtitles, "subtitle file")] : []), ...named];
  return parts.length ? `Also in the torrent: ${list(parts)}.` : null;
}

interface ChooserProps {
  target: string;
  link: TorrentLink | null;
  reply: FilesReply;
  videos: TorrentFile[];
  onBack: () => void;
}

/** Which video of the torrent to play. */
function Chooser({ target, link, reply, videos, onBack }: ChooserProps) {
  const admin = useUser().role === "admin";
  const [failure, setFailure] = useState<ApiError | null>(null);
  const [busy, setBusy] = useState(false);
  const [started, setStarted] = useState(false);
  const name = reply.name ?? (link?.kind === "magnet" ? link.name : null) ?? `Infohash ${reply.id.slice(0, 8)}`;
  const release = readable(name);
  usePlayerPage(release.title, false, onBack);
  const first = videos[0]!;
  const code = fileName(first.path)
    .match(/S\d{1,2}E\d{1,3}/i)?.[0]
    .toUpperCase();
  const seasons = new Set(videos.map((f) => fileName(f.path).match(/S(\d{1,2})E\d{1,3}/i)?.[1] ?? "").map(Number));
  const season = seasons.size === 1 && !seasons.has(0);
  const others = otherFiles(reply.files);
  const getAll = () => {
    setBusy(true);
    download(target).then(
      (job) => (job.unlisted ? setStarted(true) : navigate("/downloads")),
      (thrown) => {
        setBusy(false);
        setFailure(asApiError(thrown));
      },
    );
  };
  const steps = [
    { title: `Found ${count(reply.files.length, "file")}`, detail: null },
    {
      title: "Choose what to play",
      detail: videos.length > 1 ? "This torrent holds more than one video. Only the one you pick downloads." : null,
    },
    ...READING,
  ];

  return (
    <main className="fixed inset-0 bg-black text-soft">
      <div className="absolute inset-0 flex items-end overflow-y-auto bg-radial-[at_15%_95%] from-raised to-black to-70% pt-20 pr-[max(--spacing(6),7vw,env(safe-area-inset-right))] pb-[max(--spacing(8),9vh)] pl-[max(--spacing(6),7vw,env(safe-area-inset-left))]">
        <div className="flex w-full animate-appear flex-wrap items-end gap-x-16 gap-y-12 motion-reduce:animate-none">
          <div className="flex max-w-md flex-[1_1_22rem] flex-col gap-8">
            <div className="flex flex-col gap-2">
              {sourceOf(link) && <SourceLabel source={sourceOf(link)!} />}
              <h1 className="text-3xl font-semibold tracking-tight text-balance text-ink sm:text-4xl">
                {release.title}
              </h1>
              <p className="text-sm text-pencil tabular-nums">
                {[release.tags, count(videos.length, "video"), bytes(reply.total_size)].filter(Boolean).join(" · ")}
              </p>
            </div>
            <Steps steps={steps} step={1} waiting />
          </div>
          <section
            aria-labelledby="videos"
            className="flex max-w-md flex-[1_1_24rem] flex-col rounded-xl bg-raised/95 inset-ring inset-ring-white/10"
          >
            <h2 id="videos" className="truncate px-5 pt-3.5 pb-2.5 text-sm font-medium text-ink">
              {release.title} <span className="font-normal text-pencil">{count(videos.length, "video")}</span>
            </h2>
            <ul role="list" className="flex max-h-[40vh] flex-col overflow-y-auto px-2 pb-2">
              {videos.map((file) => (
                <li key={file.index}>
                  <Link
                    href={watchPath(target, file.index)}
                    replace
                    aria-current={file === first ? "true" : undefined}
                    className="flex items-center gap-2.5 rounded-lg px-3 py-2 hover:bg-white/10 aria-current:bg-white/10 pointer-coarse:py-3"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-medium text-ink">{episodeName(file.path, name)}</div>
                      <div className="text-xs text-pencil tabular-nums">{bytes(file.size)}</div>
                    </div>
                    {file === first && <PlayIcon className="size-3.5 shrink-0 fill-ink" />}
                  </Link>
                </li>
              ))}
            </ul>
            {others && <p className="border-t border-white/6 px-5 pt-2.5 pb-3.5 text-xs text-pencil">{others}</p>}
            <div className="flex flex-wrap gap-2 px-5 pb-5">
              <Button
                variant="primary"
                size="large"
                autoFocus
                onClick={() => navigate(watchPath(target, first.index), { replace: true })}
              >
                <PlayIcon className="size-3.5 fill-current" />
                {code ? `Play ${code}` : "Play"}
              </Button>
              {admin && (
                <Button variant="quiet" size="large" disabled={busy} onClick={getAll}>
                  {season ? "Download the season" : "Download all"}
                </Button>
              )}
            </div>
            {failure && (
              <p role="alert" className="px-5 pb-4 text-sm text-pretty text-error">
                {failure.message}
              </p>
            )}
            {started && (
              <p role="status" className="px-5 pb-4 text-sm text-pretty text-pencil">
                {UNLISTED_STARTED}
              </p>
            )}
          </section>
        </div>
      </div>
      <div className="absolute inset-x-0 top-0 z-10">
        <TopBar heading={null} onBack={onBack} />
      </div>
    </main>
  );
}

interface TorrentPlayerProps {
  /** What the address bar names: the link, or the download ID that took its place. */
  shown: string;
  target: string;
  link: TorrentLink | null;
  file: number | null;
  onBack: () => void;
}

/** Starts the download, says what it is waiting for, then plays. */
function TorrentPlayer({ shown, target, link, file, onBack }: TorrentPlayerProps) {
  const [attempt, setAttempt] = useState(0);
  const session = useSession(target, file, attempt);
  const play = session.stage === "starting" ? null : (session.started?.play ?? null);
  const live = useJob(play?.id ?? (INFOHASH.test(target) ? target : null));
  const job = live ?? play?.job ?? null;
  const retry = useCallback(() => setAttempt((n) => n + 1), []);

  const name = play?.name ?? job?.name ?? (link?.kind === "magnet" ? link.name : null);
  usePlayerPage(name && readable(name).title, session.stage === "ready", onBack);

  // The download's ID takes the link's place in the address bar, so the link stays in no history entry.
  useEffect(() => {
    if (!play || !link || play.id === shown) return;
    linkOf.set(play.id, target);
    navigate(watchPath(play.id, file ?? undefined), { replace: true });
  }, [play, link, shown, target, file]);

  return (
    <main className="fixed inset-0 bg-black text-soft">
      {session.stage === "ready" ? (
        <TorrentPlayback
          key={`${session.started.play.id}:${session.started.play.video.index}`}
          play={session.started.play}
          media={session.media}
          onReload={retry}
          onBack={onBack}
        />
      ) : (
        <div className="relative size-full">
          {session.stage === "failed" ? (
            <Failed error={session.error} name={name} link={link} onRetry={retry} onBack={onBack} />
          ) : (
            <Starting
              step={session.stage === "starting" ? 0 : session.ffmpeg ? 2 : 1}
              name={name}
              source={sourceOf(link)}
              readout={
                session.stage === "reading" && session.ffmpeg ? (
                  <FfmpegReadout fetching={session.ffmpeg} />
                ) : session.stage === "starting" ? (
                  <FindingReadout job={job} />
                ) : (
                  <PlayingReadout play={session.started.play} />
                )
              }
            />
          )}
          <div className="absolute inset-x-0 top-0 z-10">
            <TopBar heading={session.stage === "failed" && name ? releaseHeading(name, null) : null} onBack={onBack} />
          </div>
        </div>
      )}
    </main>
  );
}

/** A file of a torrent in the player: named by its release, moving through the torrent's videos, and keeping its place in this browser. */
function TorrentPlayback(props: Omit<PlaybackProps, "shown">) {
  const { play } = props;
  const shown = useMemo(() => torrentShown(play), [play]);
  return <Playback {...props} shown={shown} />;
}

function torrentShown(play: PlayInfo): Shown {
  const { id, name, video: file } = play;
  const videos = playingOrder(play.files);
  const here = videos.findIndex((f) => f.index === file.index);
  const neighbor = (at: number): Neighbor | null => {
    const other = videos[at];
    return other
      ? { name: episodeName(other.path, name), go: () => navigate(watchPath(id, other.index), { replace: true }) }
      : null;
  };
  const multiple = videos.length > 1;
  const release = readable(name).title;
  return {
    kind: "torrent",
    video: null,
    heading: releaseHeading(name, multiple ? fileName(file.path) : null),
    nowPlaying: { title: multiple ? episodeName(file.path, name) : release, album: release },
    previous: neighbor(here - 1),
    next: neighbor(here + 1),
    videos,
    show: null,
    memory: torrentMemory(play),
    cover: <Starting step={2} name={name} readout={<PlayingReadout play={play} />} />,
    poster: null,
    overlay: null,
    replacing: false,
  };
}

/** A file of a season by its own name: the episode, without the show's title that its release already says. */
function episodeName(path: string, release: string): string {
  const own = readable(fileName(path));
  const whole = `${own.title} ${own.tags}`.trim();
  const show = readable(release).title;
  return (whole.startsWith(show) && whole.slice(show.length).trim()) || whole;
}

/** A torrent's file starts where this browser saw it stop, and keeps its place there. */
function torrentMemory(play: PlayInfo): Memory {
  const { id, name, video: file } = play;
  const stored = position(id, file.index);
  const start = stored && !stored.finished && stored.time > WORTH_SAVING ? stored.time : 0;
  return {
    start,
    resumed: start > 0,
    save: (time, duration) => {
      if (duration && time > WORTH_SAVING)
        savePosition({ id, file: file.index, name, path: file.path, time, duration });
    },
    forget: () => forgetPosition(id, file.index),
  };
}
