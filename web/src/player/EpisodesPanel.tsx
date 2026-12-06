import { CheckIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { artUrl, type EpisodeInfo, type Watched } from "../api";
import { count, day } from "../lib/format";
import { videoOf } from "../lib/video";
import { Link, playPath } from "../router";
import { SeasonPicker } from "../titles/Episodes";
import { Blank, Picture } from "../titles/Picture";
import { episodeName } from "../titles/words";
import { nextStatusText, PlayNext } from "./Chrome";
import { usePlayer } from "./context";
import { type Show, useUpNext } from "./upNext";

function minutesLeft(seconds: number): string {
  return `${Math.max(1, Math.round(seconds / 60))} min left`;
}

/** The playhead in whole seconds, which renders once a second while the video plays. */
function useSecond(): number {
  const { element } = usePlayer();
  const [second, setSecond] = useState(() => Math.floor(element.currentTime));
  useEffect(() => {
    const moved = () => setSecond(Math.floor(element.currentTime));
    element.addEventListener("timeupdate", moved);
    return () => element.removeEventListener("timeupdate", moved);
  }, [element]);
  return second;
}

interface RowProps {
  id: string;
  episode: EpisodeInfo;
  watched: Watched | undefined;
  /** Minutes. */
  runtime: number | null;
  /** How far the playing episode is, from 0 to 1, and what it has left, if its length is known. */
  playing: { fraction: number; left: string } | null;
  /** What the row of the next episode says after "Up next", and how to play it. */
  next: { status: string | null; play: () => void } | null;
}

function Row({ id, episode, watched, runtime, playing, next }: RowProps) {
  const aired = episode.has_aired;
  const name = episodeName(episode);
  const facts = playing
    ? ["Playing", playing.left].filter(Boolean).join(" · ")
    : next
      ? ["Up next", next.status].filter(Boolean).join(" · ")
      : !aired
        ? episode.aired === null
          ? "Not announced yet"
          : `Airs ${day(episode.aired)}`
        : [
            day(episode.aired!),
            watched && !watched.finished && watched.duration
              ? minutesLeft(watched.duration - watched.position)
              : runtime && `${runtime} min`,
          ]
            .filter(Boolean)
            .join(" · ");
  return (
    <li>
      <div
        tabIndex={playing ? -1 : undefined}
        aria-current={playing ? "true" : undefined}
        aria-disabled={aired ? undefined : "true"}
        title={aired ? undefined : "This episode has not aired"}
        className="relative grid grid-cols-[--spacing(28)_minmax(0,1fr)] items-start gap-3 rounded-lg p-2 hover:bg-white/5 aria-current:bg-white/10 aria-disabled:opacity-50 aria-disabled:hover:bg-transparent"
      >
        <div className="relative aspect-video overflow-hidden rounded-md bg-raised outline-1 -outline-offset-1 outline-white/10">
          <Picture
            src={episode.thumbnail ? artUrl(id, episode) : null}
            alt=""
            className="absolute inset-0 size-full object-cover"
            fallback={<Blank kind="series" />}
          />
          {playing && (
            <div className="absolute inset-x-1.5 bottom-1.5 h-0.5 overflow-hidden rounded-full bg-white/25">
              <div
                className="h-full w-(--filled) rounded-full bg-ink"
                style={{ "--filled": `${playing.fraction * 100}%` } as CSSProperties}
              />
            </div>
          )}
        </div>
        <div className="flex min-w-0 flex-col items-start gap-0.5">
          <div className="flex w-full items-start gap-2">
            <p title={name} className="line-clamp-2 min-w-0 flex-1 text-sm font-medium wrap-anywhere text-ink">
              <span className="text-pencil tabular-nums">{episode.episode}.</span>{" "}
              {aired && !playing ? (
                <Link
                  href={playPath(videoOf(id, episode))}
                  replace
                  className="before:absolute before:inset-0 before:rounded-lg focus-visible:outline-none focus-visible:before:outline-2 focus-visible:before:outline-action"
                >
                  {name}
                </Link>
              ) : (
                name
              )}
            </p>
            {watched?.finished && !playing && (
              <CheckIcon aria-label="Watched" className="h-lh w-4 shrink-0 fill-action" />
            )}
          </div>
          <p className="text-xs text-pencil tabular-nums">{facts}</p>
          {next && <PlayNext onClick={next.play} className="relative mt-1.5 px-2 py-1 text-xs" />}
        </div>
      </div>
    </li>
  );
}

interface Props {
  show: Show;
  /** Seconds, of the episode playing. */
  duration: number | null;
  onPlayNext: () => void;
  onClose: () => void;
}

/** A show's episodes, a season at a time, from the season playing. Each plays in place of the one playing. */
export function EpisodesPanel({ show, duration, onPlayNext, onClose }: Props) {
  const { page, playing, next } = show;
  const [season, setSeason] = useState(playing.season);
  const shown = page.seasons.find((s) => s.number === season) ?? page.seasons[0];
  const watched = new Map(page.watched.map((entry) => [entry.video, entry]));
  const nextVideo = next && videoOf(page.id, next);
  const upNext = useUpNext(show, nextVideo);
  const second = useSecond();
  const list = useRef<HTMLOListElement>(null);
  useEffect(() => list.current?.querySelector<HTMLElement>("[aria-current]")?.focus(), []);
  const playingVideo = videoOf(page.id, playing);
  const progress = {
    fraction: duration ? Math.min(1, second / duration) : 0,
    left: duration ? minutesLeft(duration - second) : "",
  };

  return (
    <aside
      aria-label="Episodes"
      data-overlay=""
      className="absolute inset-y-0 right-0 z-30 flex w-96 max-w-full animate-appear flex-col bg-raised/95 inset-ring inset-ring-white/10 backdrop-blur-md motion-reduce:animate-none"
    >
      <div className="flex items-center gap-3 py-3 pr-3 pl-4">
        <SeasonPicker page={page} season={shown?.number ?? season} onSeason={setSeason} />
        <p className="min-w-0 flex-1 truncate text-sm text-pencil">
          {shown && count(shown.episodes.length, "episode")}
        </p>
        <button
          type="button"
          aria-label="Close"
          onClick={onClose}
          className="relative hit-area flex size-8 items-center justify-center rounded-lg hover:bg-white/10"
        >
          <XMarkIcon className="size-4 fill-soft" />
        </button>
      </div>
      <ol ref={list} role="list" className="flex flex-1 flex-col gap-1 overflow-y-auto px-2 pb-2">
        {shown?.episodes.map((episode) => {
          const video = videoOf(page.id, episode);
          return (
            <Row
              key={video}
              id={page.id}
              episode={episode}
              watched={watched.get(video)}
              runtime={page.runtime_min}
              playing={video === playingVideo ? progress : null}
              next={video === nextVideo ? { status: nextStatusText(upNext, episode.aired), play: onPlayNext } : null}
            />
          );
        })}
      </ol>
    </aside>
  );
}
