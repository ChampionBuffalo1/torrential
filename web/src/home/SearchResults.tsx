import { MagnifyingGlassIcon } from "@heroicons/react/24/outline";
import type { ReactNode, RefObject } from "react";
import { count, sentence } from "../lib/format";
import { DEFAULT_EXPLORE, explorePath } from "../explore/query";
import { emptySearchCopy } from "../explore/words";
import { Link, torrentsPath } from "../router";
import { TitleGrid } from "../titles/TitleGrid";
import type { TitlesState } from "../titles/useTitles";

export function describe(state: TitlesState): string {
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

const TORRENTS_LINK = "self-start rounded-sm text-sm font-medium text-action hover:text-ink pointer-coarse:py-3";

function TorrentsLink({ query }: { query: string }) {
  return (
    <Link href={torrentsPath(query, false)} className={TORRENTS_LINK}>
      Search torrents for “{query}”
    </Link>
  );
}

const PRIMARY_ACTION =
  "inline-flex min-h-10 items-center justify-center rounded-[0.625rem] bg-raised px-[1.125rem] text-[0.9375rem] font-semibold text-ink inset-ring inset-ring-rule hover:bg-white/8 pointer-coarse:min-h-11";
const QUIET_ACTION =
  "inline-flex min-h-10 items-center justify-center rounded-[0.625rem] px-[1.125rem] text-[0.9375rem] font-semibold text-soft hover:text-ink pointer-coarse:min-h-11";

const KBD = "rounded-[5px] px-1.5 py-px font-sans text-[13px] inset-ring inset-ring-rule";

function NoResults({ query, stale }: { query: string; stale: boolean }) {
  const copy = emptySearchCopy(query);
  return (
    <div aria-busy={stale} className="flex max-w-[60ch] flex-col items-start gap-3.5 aria-busy:opacity-50">
      <span className="grid size-11 place-items-center rounded-xl bg-raised text-soft inset-ring inset-ring-rule">
        <MagnifyingGlassIcon aria-hidden="true" className="size-[1.125rem]" />
      </span>
      <h2 className="text-[1.0625rem] font-semibold text-ink">{copy.title}</h2>
      <p className="text-[0.90625rem] leading-[1.5] text-soft">{copy.body}</p>
      <div className="flex flex-wrap gap-2">
        <Link href={torrentsPath(query, false)} className={PRIMARY_ACTION}>
          {copy.torrents}
        </Link>
        <Link href={explorePath(DEFAULT_EXPLORE)} className={QUIET_ACTION}>
          {copy.explore}
        </Link>
      </div>
    </div>
  );
}

function Note({ query, stale, children }: { query: string; stale: boolean; children: ReactNode }) {
  return (
    <div aria-busy={stale} className="flex max-w-[60ch] flex-col gap-3 aria-busy:opacity-50">
      {children}
      <TorrentsLink query={query} />
    </div>
  );
}

export function Results({
  query,
  state,
  onLeaveTop,
  grid,
}: {
  query: string;
  state: TitlesState;
  onLeaveTop: () => void;
  grid: RefObject<HTMLOListElement | null>;
}) {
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
          {answer.error.hint && (
            <p className="text-base text-pretty text-pencil sm:text-sm">{sentence(answer.error.hint)}</p>
          )}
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
    return <NoResults query={query} stale={stale} />;
  }
  return (
    <>
      <TitleGrid
        list={grid}
        titles={answer.titles}
        label="Films and shows"
        stale={stale}
        onLeaveTop={onLeaveTop}
        columns={6}
      />
      <div className="flex flex-col gap-2.5 border-t border-rule pt-3">
        <p className="text-[0.90625rem] text-soft">
          Not what you meant?{" "}
          <Link href={torrentsPath(query, false)} className="font-medium text-action hover:text-ink">
            Search torrents for “{query}”
          </Link>
        </p>
        <p className="text-[13px] text-pencil max-sm:hidden tv:hidden">
          <kbd className={KBD}>↓</kbd> to choose · <kbd className={KBD}>Enter</kbd> opens the first ·{" "}
          <kbd className={KBD}>Esc</kbd> clears
        </p>
      </div>
    </>
  );
}
