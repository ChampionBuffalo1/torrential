import { EllipsisVerticalIcon } from "@heroicons/react/16/solid";
import { type KeyboardEvent, type MouseEvent, type PointerEvent, type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { type ApiError, artUrl, type Continue, ENGINE_UNREACHABLE, forgetWatched, type Home as HomeData, home, saveWatched } from "../api";
import { setTitle } from "../lib/brand";
import { count, minutesLeft, sentence } from "../lib/format";
import { useIncognito } from "../lib/incognito";
import { useJobs } from "../lib/jobs";
import { useLinkMode } from "../lib/linkMode";
import { fileName, readable } from "../lib/release";
import { forgetPosition, type Position, positions, savePosition } from "../lib/storage";
import { useLatest } from "../lib/useLatest";
import { SearchField, useSearchText } from "../search/SearchField";
import { homePath, Link, navigate, playPath, titlePath, torrentsPath, watchPath } from "../router";
import { Blank, Picture } from "../titles/Picture";
import { TitleGrid } from "../titles/TitleGrid";
import { type TitlesState, useTitles } from "../titles/useTitles";
import { episodeCode, episodeName } from "../titles/words";
import { Header } from "../ui/Header";
import { Meter } from "../ui/Meter";
import { LinkPanel } from "./LinkPanel";

function describe(state: TitlesState): string {
  switch (state.kind) {
    case "idle":
    case "failed":
    case "offline":
      return "";
    case "searching":
      return "Searching";
    case "found": {
      const films = state.titles.filter((card) => card.kind === "film").length;
      const shows = state.titles.length - films;
      return [films ? count(films, "film") : null, shows ? count(shows, "show") : null].filter(Boolean).join(" and ");
    }
  }
}

/** The way to today's torrent search, for what the catalog does not list. */
function TorrentsLink({ query }: { query: string }) {
  return (
    <Link href={torrentsPath(query, false)} className="self-start rounded-sm text-sm text-pencil hover:text-ink pointer-coarse:py-3">
      Search torrents for “{query}”
    </Link>
  );
}

/** A sentence in place of results, dimmed while the next answer is on its way. */
function Note({ query, stale, children }: { query: string; stale: boolean; children: ReactNode }) {
  return (
    <div aria-busy={stale} className="flex max-w-[60ch] flex-col gap-3 aria-busy:opacity-50">
      {children}
      <TorrentsLink query={query} />
    </div>
  );
}

function Results({ query, state, onLeaveTop, grid }: { query: string; state: TitlesState; onLeaveTop: () => void; grid: RefObject<HTMLOListElement | null> }) {
  // The previous answer stays, dimmed, until this one arrives, so the page does not jump.
  const answer = state.kind === "searching" ? state.before : state.kind === "idle" ? null : state;
  const stale = state.kind === "searching";
  if (!answer) return null;
  if (answer.kind === "failed") {
    return (
      <Note query={query} stale={stale}>
        <div role="alert" className="flex flex-col gap-1">
          <p className="text-base font-medium text-ink sm:text-sm">The search failed</p>
          <p className="text-base text-pretty text-soft sm:text-sm">{sentence(answer.error.message)}</p>
          {answer.error.hint && <p className="text-base text-pretty text-pencil sm:text-sm">{sentence(answer.error.hint)}</p>}
        </div>
      </Note>
    );
  }
  if (answer.kind === "offline") {
    return (
      <Note query={query} stale={stale}>
        <p className="text-base text-pretty text-soft sm:text-sm">Title lookups are turned off in config.yaml.</p>
      </Note>
    );
  }
  if (answer.titles.length === 0) {
    return (
      <Note query={query} stale={stale}>
        <p className="text-base text-pretty text-soft sm:text-sm">The catalog lists no film or show called “{query}”.</p>
      </Note>
    );
  }
  return (
    <div className="flex flex-col gap-8 pt-2">
      <TitleGrid list={grid} titles={answer.titles} label="Films and shows" stale={stale} onLeaveTop={onLeaveTop} />
      <div className="flex flex-col gap-4">
        <TorrentsLink query={query} />
        <p className="text-sm text-pencil max-sm:hidden tv:hidden">
          <kbd className="font-sans font-medium text-soft">↑ ↓ ← →</kbd> to choose ·{" "}
          <kbd className="font-sans font-medium text-soft">Enter</kbd> to open ·{" "}
          <kbd className="font-sans font-medium text-soft">/</kbd> to search
        </p>
      </div>
    </div>
  );
}

/** The videos played from links in this browser that did not play to the end, newest first. */
function unfinishedLinks(): Position[] {
  return positions().filter((entry) => !entry.finished);
}

interface MenuProps {
  name: string;
  open: boolean;
  setOpen: (open: boolean) => void;
  onWatched: () => void;
  onRemove: () => void;
}

/** The ⋮ on a card in Continue watching. It shows while the pointer is over the card, and on a phone once a long press opens it. */
function ContinueMenu({ name, open, setOpen, onWatched, onRemove }: MenuProps) {
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector("button")?.focus();
    const away = (event: globalThis.PointerEvent) => {
      if (!menu.current?.parentElement?.contains(event.target as Node)) setOpen(false);
    };
    const key = (event: globalThis.KeyboardEvent) => event.key === "Escape" && setOpen(false);
    addEventListener("pointerdown", away);
    addEventListener("keydown", key);
    return () => {
      removeEventListener("pointerdown", away);
      removeEventListener("keydown", key);
    };
  }, [open, setOpen]);
  const choose = (action: () => void) => () => {
    setOpen(false);
    action();
  };
  const item = "w-full cursor-pointer rounded-md px-3 py-2 text-left text-sm text-ink hover:bg-white/10 focus-visible:bg-white/10 focus-visible:outline-none pointer-coarse:py-3";
  return (
    <div className="absolute right-0 bottom-0 tv:hidden">
      <button
        type="button"
        aria-label={`More for ${name}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="relative hit-area grid size-8 cursor-pointer place-items-center rounded-lg text-pencil opacity-0 group-hover/item:opacity-100 hover:bg-white/10 hover:text-ink focus-visible:opacity-100 aria-expanded:bg-white/10 aria-expanded:text-ink aria-expanded:opacity-100 pointer-coarse:group-hover/item:opacity-0 pointer-coarse:aria-expanded:opacity-100"
      >
        <EllipsisVerticalIcon aria-hidden="true" className="size-4" />
      </button>
      {open && (
        <div
          ref={menu}
          role="menu"
          aria-label={name}
          className="absolute top-full right-0 z-20 mt-1 flex w-44 animate-pop flex-col rounded-xl bg-neutral-900/95 p-1 inset-ring inset-ring-white/10 backdrop-blur-xl motion-reduce:animate-none"
        >
          <button type="button" role="menuitem" onClick={choose(onWatched)} className={item}>
            Mark as watched
          </button>
          <button type="button" role="menuitem" onClick={choose(onRemove)} className={item}>
            Remove
          </button>
        </div>
      )}
    </div>
  );
}

interface CardProps {
  href: string;
  name: string;
  /** What else tells it apart, such as its year or episode. */
  what: string | number | null;
  left: string;
  picture: ReactNode;
  watched: number | null;
  onWatched: () => void;
  onRemove: () => void;
}

/** How long a finger rests on a card before its menu opens. */
const LONG_PRESS_MS = 500;

/** Opens a card's menu on a long press, or a right click, instead of following its link. */
function useLongPress(open: () => void) {
  const timer = useRef<number | undefined>(undefined);
  const pressed = useRef(false);
  const cancel = () => clearTimeout(timer.current);
  useEffect(() => cancel, []);
  return {
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      pressed.current = false;
      if (event.pointerType !== "touch") return;
      timer.current = window.setTimeout(() => {
        pressed.current = true;
        open();
      }, LONG_PRESS_MS);
    },
    onPointerUp: cancel,
    onPointerCancel: cancel,
    // A finger that moves is scrolling.
    onPointerMove: (event: PointerEvent<HTMLElement>) => {
      if (event.movementX || event.movementY) cancel();
    },
    onContextMenu: (event: MouseEvent<HTMLElement>) => {
      event.preventDefault();
      pressed.current = true;
      open();
    },
    onClickCapture: (event: MouseEvent<HTMLElement>) => {
      if (!pressed.current) return;
      pressed.current = false;
      event.preventDefault();
      event.stopPropagation();
    },
  };
}

function ContinueCard({ href, name, what, left, picture, watched, onWatched, onRemove }: CardProps) {
  const [open, setOpen] = useState(false);
  const press = useLongPress(() => setOpen(true));
  return (
    <li className="group/item relative select-none [-webkit-touch-callout:none]" {...press}>
      <Link href={href} aria-label={[name, what, left].filter(Boolean).join(", ")} className="group/card block rounded-lg tv:focus:outline-none">
        {/* On a TV the card grows with its ring when it has focus, and the link keeps the place arrow keys measure. */}
        <div className="flex flex-col gap-2.5 rounded-lg tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
          <div className="relative aspect-video overflow-hidden rounded-lg bg-raised outline-1 -outline-offset-1 outline-white/10 group-hover/card:outline-white/30">
            {picture}
            {watched !== null && (
              <div className="absolute inset-x-0 bottom-0 bg-linear-to-t from-black/70 to-transparent px-3 pt-6 pb-3">
                <Meter fraction={watched} label="Watched" />
              </div>
            )}
          </div>
          <div className="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 pr-9 pl-0.5 tv:pr-0.5">
            <p className="truncate text-base font-medium text-ink sm:text-sm">{name}</p>
            <p className="text-sm text-pencil tabular-nums">{left}</p>
            <p className="col-span-full truncate text-sm text-pencil tabular-nums">{what}</p>
          </div>
        </div>
      </Link>
      <ContinueMenu name={name} open={open} setOpen={setOpen} onWatched={onWatched} onRemove={onRemove} />
    </li>
  );
}

function TitleCard({ item, onWatched, onRemove }: { item: Continue; onWatched: () => void; onRemove: () => void }) {
  const { title, episode } = item;
  const background = (
    <Picture src={artUrl(title.id, "background")} alt="" className="absolute inset-0 size-full object-cover" fallback={<Blank kind={title.kind} />} />
  );
  const started = item.resume_at !== null && item.duration !== null && item.duration > 0;
  return (
    <ContinueCard
      href={playPath(item.video)}
      name={title.name}
      what={episode ? `${episodeCode(episode)} · ${episodeName(episode)}` : title.year}
      left={started ? minutesLeft(item.resume_at!, item.duration!) : episode ? "Next episode" : "Not started"}
      picture={episode?.thumbnail ? <Picture src={artUrl(title.id, episode)} alt="" className="absolute inset-0 size-full object-cover" fallback={background} /> : background}
      watched={started ? item.resume_at! / item.duration! : null}
      onWatched={onWatched}
      onRemove={onRemove}
    />
  );
}

/** A video played from a link, which this browser keeps by its file name. */
function LinkCard({ entry, onChange }: { entry: Position; onChange: () => void }) {
  const name = readable(fileName(entry.path));
  return (
    <ContinueCard
      href={watchPath(entry.id, entry.file)}
      name={name.title}
      what={name.tags}
      left={minutesLeft(entry.time, entry.duration)}
      picture={<Blank kind="film" />}
      watched={entry.time / entry.duration}
      onWatched={() => {
        savePosition({ ...entry, time: entry.duration });
        onChange();
      }}
      onRemove={() => {
        forgetPosition(entry.id, entry.file);
        onChange();
      }}
    />
  );
}

type HomeState = { kind: "loading" } | { kind: "ready"; home: HomeData } | { kind: "failed"; error: ApiError };

/** The shelf as it last was in this visit, shown at once on the way back while the engine is asked again. */
let lastShelf: HomeData | null = null;

const EMPTY: HomeData = { continue: [], saved: [] };

/** What there is to pick up again, from titles and from links, and the titles saved for later. Incognito shows nothing to pick up. */
function Shelf({ linkMode }: { linkMode: boolean }) {
  const [state, setState] = useState<HomeState>(() => (lastShelf ? { kind: "ready", home: lastShelf } : { kind: "loading" }));
  const [links, setLinks] = useState(unfinishedLinks);
  // Asks again when the engine comes back.
  const live = useJobs().link === "live";
  const incognito = useIncognito();
  useLatest(
    home,
    (found) => {
      lastShelf = found;
      setState({ kind: "ready", home: found });
    },
    (error) => setState({ kind: "failed", error }),
    [live],
  );

  const shelf = state.kind === "ready" ? state.home : EMPTY;
  const show = (found: HomeData) => {
    lastShelf = found;
    setState({ kind: "ready", home: found });
  };
  const remove = (item: Continue) => {
    forgetWatched(item.video).then(() => show({ ...shelf, continue: shelf.continue.filter((other) => other !== item) }));
  };
  // Saved as stopped at its end, so a show's next episode takes its place. One not started has no length yet, so it
  // goes on record as one second long.
  const watched = (item: Continue) => {
    const end = item.duration ?? 1;
    const at = { video: item.video, position: end, duration: end, release: null, tab: "", starts: false };
    saveWatched(at)
      .then(() => home())
      .then(show);
  };
  const { saved } = shelf;
  const titles = incognito ? [] : shelf.continue;
  const played = incognito ? [] : links;
  // The header says when the engine is not running.
  const failed = state.kind === "failed" && state.error.code !== ENGINE_UNREACHABLE && (
    <p className="max-w-[60ch] text-base text-pretty text-pencil sm:text-sm">
      {sentence(state.error.message)} {state.error.hint && sentence(state.error.hint)}
    </p>
  );
  if (titles.length === 0 && played.length === 0 && saved.length === 0) {
    if (failed) return failed;
    if (state.kind !== "ready" || linkMode) return null;
    return <p className="max-w-[60ch] text-base text-pretty text-pencil sm:text-sm">Search for a film or a show to watch. It plays here while it downloads.</p>;
  }
  return (
    <div className="flex flex-col gap-10 pt-2">
      {failed}
      {saved.length > 0 && (
        <section aria-labelledby="saved" className="flex flex-col gap-3">
          <h2 id="saved" className="text-sm font-medium text-pencil">
            Saved
          </h2>
          <TitleGrid titles={saved} label="Saved" />
        </section>
      )}
      {titles.length + played.length > 0 && (
        <section aria-labelledby="continue" className="flex flex-col gap-3">
          <h2 id="continue" className="text-sm font-medium text-pencil">
            Continue watching
          </h2>
          <ul role="list" className="grid grid-cols-2 gap-x-4 gap-y-6 lg:grid-cols-3">
            {titles.map((item) => (
              <TitleCard key={item.video} item={item} onWatched={() => watched(item)} onRemove={() => remove(item)} />
            ))}
            {played.map((entry) => (
              <LinkCard key={`${entry.id}:${entry.file}`} entry={entry} onChange={() => setLinks(unfinishedLinks())} />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** The first page: a search for films and shows, and under it what to watch next. */
export function Home({ query }: { query: string }) {
  const linkMode = useLinkMode();
  const input = useRef<HTMLInputElement>(null);
  const grid = useRef<HTMLOListElement>(null);
  const state = useTitles(query);
  const search = useSearchText(query, (words) => navigate(homePath(words), { replace: true }));

  useEffect(() => {
    setTitle(query || null);
  }, [query]);

  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (search.keyDown(event)) return;
    const first = state.kind === "found" ? state.titles[0] : undefined;
    if (event.key === "ArrowDown" && grid.current) {
      event.preventDefault();
      grid.current.querySelector("a")?.focus();
    } else if (event.key === "Enter" && first) {
      navigate(titlePath(first.id));
    }
  };

  return (
    <div className="mx-auto flex min-h-dvh max-w-4xl flex-col px-page pb-16">
      <Header current="search" />
      <main className="flex flex-col gap-3 pt-[min(3vh,--spacing(6))]">
        {linkMode ? (
          <>
            <LinkPanel />
            <Shelf linkMode />
          </>
        ) : (
          <>
            <SearchField
              input={input}
              search={search}
              label="Search films and shows"
              placeholder="Search for a film or a show"
              busy={state.kind === "searching"}
              onKeyDown={keyDown}
              status={describe(state)}
            />
            {query.trim() ? <Results query={query.trim()} state={state} grid={grid} onLeaveTop={() => input.current?.focus()} /> : <Shelf linkMode={false} />}
          </>
        )}
      </main>
    </div>
  );
}
