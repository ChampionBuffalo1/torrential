import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { ENGINE_UNREACHABLE } from "../api";
import { INCOGNITO_HOME } from "../explore/words";
import { setTitle } from "../lib/brand";
import { useCatalog } from "../lib/catalog";
import { sentence } from "../lib/format";
import { useIncognito } from "../lib/incognito";
import { useJobs } from "../lib/jobs";
import { useLinkMode } from "../lib/linkMode";
import { isTv } from "../lib/tv";
import { homePath, navigate, titlePath } from "../router";
import { SearchField, useSearchText } from "../search/SearchField";
import { useTitles } from "../titles/useTitles";
import { Header } from "../ui/Header";
import { Notice } from "../ui/Notice";
import { Skeleton } from "../ui/Skeleton";
import { ContinueWatching } from "./ContinueWatching";
import { Discovery } from "./Discovery";
import { LinkPanel } from "./LinkPanel";
import { SavedSection } from "./SavedSection";
import { describe, Results } from "./SearchResults";
import { TvBackdrop, TvHero } from "./TvHero";
import { useShelf } from "./useShelf";

function Intro() {
  return (
    <div className="flex flex-col gap-1.5">
      <h1 className="text-[1.875rem] leading-[1.5] font-[650] tracking-[-0.015em] text-ink">
        What do you feel like watching?
      </h1>
      <p className="text-[0.96875rem] leading-[1.5] text-soft">
        Search for a film or a show, paste a magnet link, or start from what’s trending below. It plays while it
        downloads.
      </p>
    </div>
  );
}

function DiscoverDivider() {
  return (
    <div aria-hidden="true" className="hidden items-center gap-3.5 sm:flex tv:hidden">
      <span className="text-xs font-bold tracking-[0.14em] text-pencil">DISCOVER</span>
      <span className="h-px flex-1 bg-rule" />
    </div>
  );
}

function LookupsOff() {
  return (
    <p className="text-sm text-pencil">
      Title lookups are turned off in config, so Explore and the trending rows are hidden. Search still finds torrents.
    </p>
  );
}

function ContinueSkeleton() {
  return (
    <section
      role="status"
      aria-label="Loading continue watching"
      aria-busy="true"
      className="flex flex-col gap-3.5 max-sm:gap-3 tv:gap-[0.8333rem]"
    >
      <div className="flex min-h-8 items-center">
        <Skeleton className="h-5 w-48" />
      </div>
      <div className="flex gap-4 overflow-hidden max-sm:gap-3 tv:gap-[1.1667rem]">
        {Array.from({ length: 4 }, (_, at) => (
          <div key={at} className="w-[21.5rem] shrink-0 max-sm:w-[16.5rem] tv:w-[16.6667rem]">
            <Skeleton className="aspect-video w-full rounded-[0.6875rem] tv:rounded-[0.5833rem]" />
            <Skeleton className="mt-2 h-4 w-3/4" />
            <Skeleton className="mt-1 h-3 w-1/3" />
          </div>
        ))}
      </div>
    </section>
  );
}

function SavedSkeleton() {
  return (
    <section aria-hidden="true" className="flex flex-col gap-3.5 max-sm:gap-3 tv:gap-[0.8333rem]">
      <div className="flex min-h-8 items-center">
        <Skeleton className="h-5 w-24" />
      </div>
      <div className="grid grid-cols-[repeat(3,108px)] gap-3 sm:grid-cols-4 sm:gap-x-4 sm:gap-y-6 lg:grid-cols-5 xl:grid-cols-6">
        {Array.from({ length: 6 }, (_, at) => (
          <div key={at} className="flex flex-col gap-2">
            <Skeleton className="aspect-2/3 w-full" />
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-3 w-1/2" />
          </div>
        ))}
      </div>
    </section>
  );
}

/** The first page: a search for films and shows, and under it what to watch next. */
export function Home({ query, openSearch }: { query: string; openSearch: boolean }) {
  const linkMode = useLinkMode();
  const incognito = useIncognito();
  const catalog = useCatalog();
  const { link } = useJobs();
  const offline = link === "lost";
  const tv = isTv();
  const input = useRef<HTMLInputElement>(null);
  const grid = useRef<HTMLOListElement>(null);
  const titlesState = useTitles(query);
  const search = useSearchText(query, (words) => navigate(homePath(words, { openSearch }), { replace: true }));
  const shelf = useShelf();
  const [focusedVideo, setFocusedVideo] = useState<string | null>(null);
  const trimmed = query.trim();

  useEffect(() => {
    setTitle(query || null);
  }, [query]);

  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (search.keyDown(event)) return;
    const first = titlesState.kind === "found" ? titlesState.titles[0] : undefined;
    if (event.key === "ArrowDown" && grid.current) {
      event.preventDefault();
      grid.current.querySelector("a")?.focus();
    } else if (event.key === "Enter" && first) {
      navigate(titlePath(first.id));
    }
  };

  const titles = incognito ? [] : shelf.shelf.continue;
  const played = incognito ? [] : shelf.links;
  const saved = shelf.shelf.saved;
  const hasHistory = shelf.shelf.continue.length > 0 || shelf.shelf.saved.length > 0 || shelf.links.length > 0;
  const shelfLoading = shelf.state.kind === "loading";
  const ready = shelf.state.kind === "ready";
  const returning = ready && hasHistory;
  const firstRun = ready && !hasHistory && !trimmed;
  const showDiscovery = catalog.online === true || catalog.status === "loading";
  const lookupsOff = catalog.online === false;
  const failed = shelf.state.kind === "failed" && shelf.state.error.code !== ENGINE_UNREACHABLE && (
    <p className="max-w-[60ch] text-base text-pretty text-pencil sm:text-sm">
      {sentence(shelf.state.error.message)} {shelf.state.error.hint && sentence(shelf.state.error.hint)}
    </p>
  );
  const focused = titles.find((item) => item.video === focusedVideo) ?? titles[0] ?? null;
  const showTvHero = tv && !linkMode && !offline && !trimmed && !openSearch && focused !== null;
  const showSearch = !linkMode && !(offline && !trimmed) && (!tv || Boolean(trimmed) || !returning || openSearch);

  useEffect(() => {
    if (!tv || !openSearch || !showSearch) return;
    input.current?.focus();
    input.current?.select();
  }, [tv, openSearch, showSearch]);

  let gap = "gap-7 sm:gap-12";
  if (linkMode) gap = "gap-7 sm:gap-6";
  else if (offline || trimmed) gap = "gap-7";
  else if (incognito || firstRun) gap = "gap-7 sm:gap-10";

  const continueSection = (
    <ContinueWatching
      titles={titles}
      played={played}
      onWatched={shelf.watched}
      onRemove={shelf.remove}
      onPlayLink={shelf.playLink}
      onRemoveLink={shelf.forgetLink}
      onFocusTitle={tv ? (video) => setFocusedVideo(video) : undefined}
    />
  );
  const continueBlock = shelfLoading && !incognito ? <ContinueSkeleton /> : continueSection;
  const savedBlock = shelfLoading ? <SavedSkeleton /> : <SavedSection titles={saved} />;

  return (
    <div className="relative isolate flex min-h-dvh flex-col">
      {showTvHero && focused && <TvBackdrop item={focused} />}
      <Header current={null} />
      <main
        className={`shell flex flex-1 flex-col pb-7 pt-[1.125rem] sm:pb-[4.5rem] sm:pt-[1.875rem] tv:gap-[1.6667rem] tv:pt-[1.6667rem] tv:pb-8 ${gap}`}
      >
        {linkMode ? (
          <LinkPanel />
        ) : offline && !trimmed ? (
          <>
            <Notice tone="warn" lead="Showing what was loaded earlier.">
              Play, Save and new rows wait until the engine is back.
            </Notice>
            <div className="flex flex-col gap-7 opacity-50 sm:gap-12 tv:gap-[1.6667rem]">
              {continueBlock}
              {savedBlock}
            </div>
          </>
        ) : (
          <>
            {showTvHero && focused && <TvHero item={focused} />}
            {firstRun && <Intro />}
            {showSearch && (
              <SearchField
                input={input}
                search={search}
                label="Search films and shows"
                placeholder="Search for a film or a show"
                busy={titlesState.kind === "searching"}
                onKeyDown={keyDown}
                status={describe(titlesState)}
                variant="home"
              />
            )}
            {trimmed ? (
              <Results query={trimmed} state={titlesState} grid={grid} onLeaveTop={() => input.current?.focus()} />
            ) : (
              <>
                {incognito && (
                  <Notice tone="incognito" lead={INCOGNITO_HOME.lead}>
                    {INCOGNITO_HOME.body}
                  </Notice>
                )}
                {failed}
                {tv ? (
                  <>
                    {continueBlock}
                    {showDiscovery && <Discovery />}
                    {savedBlock}
                    {lookupsOff && <LookupsOff />}
                  </>
                ) : (
                  <>
                    {continueBlock}
                    {savedBlock}
                    {returning && showDiscovery && <DiscoverDivider />}
                    {showDiscovery && <Discovery />}
                    {lookupsOff && <LookupsOff />}
                  </>
                )}
              </>
            )}
          </>
        )}
      </main>
    </div>
  );
}
