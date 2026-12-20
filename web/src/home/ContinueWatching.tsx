import { EllipsisVerticalIcon } from "@heroicons/react/16/solid";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { artUrl, type Continue } from "../api";
import { count, minutesLeft } from "../lib/format";
import { fileName, readable } from "../lib/release";
import type { Position } from "../lib/storage";
import { Link, navigate, playPath, titlePath, watchPath } from "../router";
import { Blank, Picture } from "../titles/Picture";
import { episodeCode, episodeName } from "../titles/words";
import { HorizontalRail } from "../ui/HorizontalRail";
import { Meter } from "../ui/Meter";

export function continueLeft(item: Continue): string {
  const started = item.resume_at !== null && item.duration !== null && item.duration > 0;
  return started ? minutesLeft(item.resume_at!, item.duration!) : item.episode ? "Next episode" : "Not started";
}

export function continueProgress(item: Continue): number | null {
  const started = item.resume_at !== null && item.duration !== null && item.duration > 0;
  return started ? item.resume_at! / item.duration! : null;
}

function ContinueMenu({ name, onWatched, onRemove }: { name: string; onWatched: () => void; onRemove: () => void }) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ top: number; left: number } | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  const anchor = () => {
    const button = trigger.current;
    if (!button) return;
    const rect = button.getBoundingClientRect();
    const gutter = 16;
    const width = menu.current?.offsetWidth ?? 176;
    const height = menu.current?.offsetHeight ?? 0;
    const left = Math.max(gutter, Math.min(rect.right - width, window.innerWidth - gutter - width));
    const below = rect.bottom + 4;
    const above = rect.top - 4 - height;
    const top = height > 0 && below + height > window.innerHeight - gutter && above >= gutter ? above : below;
    setPlace({ top, left });
  };

  useLayoutEffect(() => {
    if (!open) return;
    anchor();
    addEventListener("resize", anchor);
    addEventListener("scroll", anchor, true);
    return () => {
      removeEventListener("resize", anchor);
      removeEventListener("scroll", anchor, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector<HTMLButtonElement>("button")?.focus({ preventScroll: true });
    const away = (event: PointerEvent) => {
      const target = event.target as Node;
      if (trigger.current?.contains(target) || menu.current?.contains(target)) return;
      setOpen(false);
    };
    const key = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      trigger.current?.focus({ preventScroll: true });
    };
    addEventListener("pointerdown", away);
    addEventListener("keydown", key);
    return () => {
      removeEventListener("pointerdown", away);
      removeEventListener("keydown", key);
    };
  }, [open]);

  const toggle = () => {
    if (open) {
      setOpen(false);
      return;
    }
    const rect = trigger.current?.getBoundingClientRect();
    if (rect) {
      const gutter = 16;
      const width = 176;
      const left = Math.max(gutter, Math.min(rect.right - width, window.innerWidth - gutter - width));
      setPlace({ top: rect.bottom + 4, left });
    }
    setOpen(true);
  };

  const choose = (action: () => void) => () => {
    setOpen(false);
    action();
  };
  const item =
    "w-full cursor-pointer rounded-md px-3 py-2 text-left text-sm text-ink hover:bg-white/10 focus-visible:bg-white/10 focus-visible:outline-none pointer-coarse:py-3";
  return (
    <div className="absolute right-0 -bottom-1.5 tv:hidden">
      <button
        ref={trigger}
        type="button"
        aria-label={`More for ${name}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={toggle}
        className="relative hit-area grid size-8 cursor-pointer place-items-center rounded-lg text-pencil hover:bg-white/10 hover:text-ink aria-expanded:bg-white/10 aria-expanded:text-ink"
      >
        <EllipsisVerticalIcon aria-hidden="true" className="size-4" />
      </button>
      {open &&
        place &&
        createPortal(
          <div
            ref={menu}
            role="menu"
            aria-label={name}
            style={{ top: place.top, left: place.left }}
            className="fixed z-30 flex w-44 animate-pop flex-col rounded-xl bg-neutral-900/95 p-1 inset-ring inset-ring-white/10 backdrop-blur-xl motion-reduce:animate-none"
          >
            <button type="button" role="menuitem" onClick={choose(onWatched)} className={item}>
              Mark as watched
            </button>
            <button type="button" role="menuitem" onClick={choose(onRemove)} className={item}>
              Remove
            </button>
          </div>,
          document.body,
        )}
    </div>
  );
}

interface CardProps {
  href: string;
  /** The title's page, opened by a click on the words under the picture. */
  titleHref?: string;
  name: string;
  /** What else tells it apart, such as its year or episode. */
  what: string | number | null;
  left: string;
  picture: ReactNode;
  watched: number | null;
  onWatched: () => void;
  onRemove: () => void;
  onFocus?: () => void;
}

function ContinueCard({
  href,
  titleHref,
  name,
  what,
  left,
  picture,
  watched,
  onWatched,
  onRemove,
  onFocus,
}: CardProps) {
  return (
    <li className="relative w-[21.5rem] flex-none snap-start max-sm:w-[16.5rem] tv:w-[16.6667rem]">
      <Link
        href={href}
        aria-label={[name, what, left].filter(Boolean).join(", ")}
        onFocus={onFocus}
        className="group/card block rounded-[0.6875rem] tv:rounded-[0.5833rem] tv:focus:outline-none"
      >
        {/* On a TV the card grows with its ring when it has focus, and the link keeps the place arrow keys measure. */}
        <div className="flex flex-col gap-2 rounded-[0.6875rem] tv:gap-[0.5rem] tv:rounded-[0.5833rem] tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
          <div className="relative aspect-video overflow-hidden rounded-[0.6875rem] bg-raised inset-ring inset-ring-white/10 group-hover/card:inset-ring-white/30 tv:rounded-[0.5833rem]">
            {picture}
            {watched !== null && (
              <div className="absolute inset-x-3 bottom-3 tv:inset-x-[0.6667rem] tv:bottom-[0.6667rem]">
                <Meter fraction={watched} label="Watched" trackClass="bg-ink/22" className="tv:h-[0.25rem]" />
              </div>
            )}
          </div>
          <div
            onClick={
              titleHref
                ? (event) => {
                    event.preventDefault();
                    navigate(titleHref);
                  }
                : undefined
            }
            className="flex flex-col gap-1 pl-0.5"
          >
            <div className="flex items-baseline justify-between gap-2.5">
              <p className="truncate text-[0.90625rem] font-medium text-ink max-sm:leading-[normal] tv:text-[0.9167rem] tv:leading-[normal] tv:text-soft tv:group-focus/card:font-semibold tv:group-focus/card:text-ink">
                {name}
              </p>
              <p className="shrink-0 text-[13px] text-pencil tabular-nums max-sm:leading-[normal] tv:hidden">{left}</p>
            </div>
            <div className="flex min-h-5 items-center justify-between gap-2.5 max-sm:min-h-0 tv:hidden">
              <p className="truncate pr-9 text-[13px] text-pencil tabular-nums max-sm:leading-[normal] tv:pr-0.5">
                {what}
              </p>
            </div>
          </div>
        </div>
      </Link>
      <ContinueMenu name={name} onWatched={onWatched} onRemove={onRemove} />
    </li>
  );
}

function TitleCard({
  item,
  onWatched,
  onRemove,
  onFocus,
}: {
  item: Continue;
  onWatched: () => void;
  onRemove: () => void;
  onFocus?: () => void;
}) {
  const { title, episode } = item;
  const background = (
    <Picture
      src={artUrl(title.id, "background")}
      alt=""
      className="absolute inset-0 size-full object-cover"
      fallback={<Blank kind={title.kind} />}
    />
  );
  return (
    <ContinueCard
      href={playPath(item.video)}
      titleHref={titlePath(title.id)}
      name={title.name}
      what={episode ? `${episodeCode(episode)} · ${episodeName(episode)}` : title.year}
      left={continueLeft(item)}
      picture={
        episode?.thumbnail ? (
          <Picture
            src={artUrl(title.id, episode)}
            alt=""
            className="absolute inset-0 size-full object-cover"
            fallback={background}
          />
        ) : (
          background
        )
      }
      watched={continueProgress(item)}
      onWatched={onWatched}
      onRemove={onRemove}
      onFocus={onFocus}
    />
  );
}

/** A video played from a link, which this browser keeps by its file name. */
function LinkCard({ entry, onPlayed, onRemoved }: { entry: Position; onPlayed: () => void; onRemoved: () => void }) {
  const name = readable(fileName(entry.path));
  return (
    <ContinueCard
      href={watchPath(entry.id, entry.file)}
      name={name.title}
      what={name.tags}
      left={minutesLeft(entry.time, entry.duration)}
      picture={<Blank kind="film" />}
      watched={entry.time / entry.duration}
      onWatched={onPlayed}
      onRemove={onRemoved}
    />
  );
}

interface Props {
  titles: Continue[];
  played: Position[];
  onWatched: (item: Continue) => void;
  onRemove: (item: Continue) => void;
  onPlayLink: (entry: Position) => void;
  onRemoveLink: (entry: Position) => void;
  onFocusTitle?: (video: string) => void;
}

/** What there is to pick up again, from titles and from links, in a single-row rail. */
export function ContinueWatching({
  titles,
  played,
  onWatched,
  onRemove,
  onPlayLink,
  onRemoveLink,
  onFocusTitle,
}: Props) {
  if (titles.length + played.length === 0) return null;
  return (
    <HorizontalRail
      title="Continue watching"
      label="Continue watching"
      count={count(titles.length + played.length, "title")}
      gapClass="gap-3.5 max-sm:gap-3"
      className="tv:mt-[0.8333rem]"
    >
      {titles.map((item) => (
        <TitleCard
          key={item.video}
          item={item}
          onWatched={() => onWatched(item)}
          onRemove={() => onRemove(item)}
          onFocus={onFocusTitle ? () => onFocusTitle(item.video) : undefined}
        />
      ))}
      {played.map((entry) => (
        <LinkCard
          key={`${entry.id}:${entry.file}`}
          entry={entry}
          onPlayed={() => onPlayLink(entry)}
          onRemoved={() => onRemoveLink(entry)}
        />
      ))}
    </HorizontalRail>
  );
}
