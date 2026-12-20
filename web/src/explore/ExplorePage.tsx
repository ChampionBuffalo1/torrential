import { useState } from "react";
import { useCatalog, retryCatalog } from "../lib/catalog";
import { isTv } from "../lib/tv";
import { navigate } from "../router";
import { Header } from "../ui/Header";
import { ExploreFilters } from "./ExploreFilters";
import { ExploreGrid } from "./ExploreGrid";
import { ExploreTv } from "./ExploreTv";
import { FilterSheet } from "./FilterSheet";
import { GenreBrowse } from "./GenreBrowse";
import { equalExplore, type ExploreFilter, explorePath, patchExplore } from "./query";
import { useExplore } from "./useExplore";
import { exploreHeading } from "./words";

function fallbackYears(): number[] {
  const current = new Date().getFullYear();
  return Array.from({ length: current - 1920 + 1 }, (_, at) => current - at);
}

function CloudOffIcon() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-[1.125rem]"
    >
      <path d="M7 18h10a4 4 0 0 0 .5-8 6 6 0 0 0-11.5 1.5A3.3 3.3 0 0 0 7 18z" />
      <path d="M4 4l16 16" />
    </svg>
  );
}

function LookupsOff() {
  return (
    <main className="shell flex flex-col pt-[18px] pb-[18px] sm:pt-[34px] sm:pb-[72px]">
      <section className="flex max-w-[26rem] flex-col gap-3.5 rounded-[14px] bg-paper p-5 inset-ring inset-ring-rule">
        <span
          aria-hidden="true"
          className="grid size-11 place-items-center rounded-xl bg-raised text-soft inset-ring inset-ring-rule"
        >
          <CloudOffIcon />
        </span>
        <h1 className="text-[17px] font-semibold text-ink">Title lookups are turned off</h1>
        <p className="text-[14.5px] leading-[1.5] text-soft">
          Explore and the trending rows are hidden. Search still finds torrents.
        </p>
      </section>
    </main>
  );
}

export function ExplorePage({ filter }: { filter: ExploreFilter }) {
  const catalog = useCatalog();
  const years = catalog.options?.years.length ? catalog.options.years : fallbackYears();
  const enabled = catalog.online !== false;
  const { state, loadMore, retry: retryExplore, retryMore } = useExplore(filter, { enabled });
  const [sheetOpen, setSheetOpen] = useState(false);
  const lookupsOff = catalog.online === false || state.offline;

  const apply = (next: ExploreFilter) => {
    if (!equalExplore(filter, next)) navigate(explorePath(next));
  };
  const change = (patch: Partial<ExploreFilter>) => apply(patchExplore(filter, patch));
  const retry = () => {
    retryExplore();
    if (catalog.status === "failed") void retryCatalog();
  };

  if (isTv()) {
    return (
      <ExploreTv
        filter={filter}
        years={years}
        state={state}
        lookupsOff={lookupsOff}
        onChange={change}
        onApply={apply}
        onRetry={retry}
        onRetryMore={retryMore}
        loadMore={loadMore}
      />
    );
  }

  return (
    <div className="min-h-dvh">
      <Header current="explore" />
      {lookupsOff ? (
        <LookupsOff />
      ) : (
        <>
          <div
            className={sheetOpen ? "opacity-35" : ""}
            aria-hidden={sheetOpen || undefined}
            inert={sheetOpen || undefined}
          >
            <main className="shell flex flex-col gap-4 pt-[18px] pb-[18px] sm:gap-7 sm:pt-[34px] sm:pb-[72px]">
              <GenreBrowse filter={filter} onChange={change} />
              <ExploreFilters
                filter={filter}
                years={years}
                onChange={change}
                onApply={apply}
                onOpenFilters={() => setSheetOpen(true)}
              />
              <h2 className="hidden text-[19px] font-semibold text-ink sm:block">{exploreHeading(filter)}</h2>
              <ExploreGrid
                filter={filter}
                state={state}
                loadMore={loadMore}
                retry={retry}
                retryMore={retryMore}
                onApply={apply}
              />
            </main>
          </div>
          <FilterSheet
            open={sheetOpen}
            filter={filter}
            years={years}
            onClose={() => setSheetOpen(false)}
            onApply={(next) => {
              setSheetOpen(false);
              apply(next);
            }}
          />
        </>
      )}
    </div>
  );
}
