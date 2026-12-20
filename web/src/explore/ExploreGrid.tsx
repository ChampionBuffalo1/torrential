import { useEffect, useRef } from "react";
import { titlePath } from "../router";
import { Skeleton } from "../ui/Skeleton";
import { TitleGrid } from "../titles/TitleGrid";
import { clearExploreFilters, type ExploreFilter, patchExplore } from "./query";
import type { ExploreState } from "./useExplore";
import { emptyExplore, exploreEndLine, exploreHeading } from "./words";

const CARD_ACTION =
  "inline-flex h-11 cursor-pointer items-center justify-center gap-2 rounded-[0.625rem] px-[18px] text-[15px] font-semibold";
const RAISED_ACTION = `${CARD_ACTION} bg-raised text-ink inset-ring inset-ring-rule hover:bg-white/5`;
const QUIET_ACTION = `${CARD_ACTION} text-soft hover:text-ink`;

function FilterLinesIcon() {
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
      <path d="M4 6h16" />
      <path d="M7 12h10" />
      <path d="M10 18h4" />
    </svg>
  );
}

function WarningIcon() {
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
      <path d="M12 4 2.5 20h19z" />
      <path d="M12 10v4.5" />
      <path d="M12 17.3v.2" />
    </svg>
  );
}

function RefreshIcon() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-4"
    >
      <path d="M19 12a7 7 0 1 1-2-4.9" />
      <path d="M19 4v4h-4" />
    </svg>
  );
}

function SkeletonCard() {
  return (
    <li className="flex flex-col gap-2">
      <Skeleton className="aspect-[2/3] w-full" />
      <Skeleton className="h-2.5 w-full" />
      <Skeleton className="h-2.5 w-[60%]" />
    </li>
  );
}

function SkeletonGrid({ count }: { count: number }) {
  return (
    <ol
      role="list"
      aria-busy="true"
      aria-label="Loading titles"
      className="grid grid-cols-3 gap-x-3 gap-y-4 sm:grid-cols-4 sm:gap-x-4 sm:gap-y-6 lg:grid-cols-5 xl:grid-cols-6"
    >
      {Array.from({ length: count }, (_, at) => (
        <SkeletonCard key={at} />
      ))}
    </ol>
  );
}

function FooterSkeletonCard() {
  return (
    <div className="flex flex-col gap-2">
      <Skeleton className="aspect-[2/3] w-full" />
      <Skeleton className="h-2.5 w-full" />
      <Skeleton className="h-2.5 w-[60%]" />
    </div>
  );
}

function FooterSkeletonRow({ count, className }: { count: number; className: string }) {
  return (
    <div aria-hidden="true" className={className}>
      {Array.from({ length: count }, (_, at) => (
        <FooterSkeletonCard key={at} />
      ))}
    </div>
  );
}

function LoadingFooter() {
  return (
    <div aria-live="polite" className="flex flex-col gap-[18px]">
      <FooterSkeletonRow count={6} className="hidden grid-cols-6 gap-4 xl:grid" />
      <FooterSkeletonRow count={5} className="hidden grid-cols-5 gap-4 lg:grid xl:hidden" />
      <FooterSkeletonRow count={4} className="hidden grid-cols-4 gap-4 sm:grid lg:hidden" />
      <FooterSkeletonRow count={3} className="grid grid-cols-3 gap-4 sm:hidden" />
      <div role="status" className="flex items-center justify-center gap-2.5 text-[14px] text-soft">
        <span
          aria-hidden="true"
          className="size-[1.125rem] shrink-0 animate-spin rounded-full border-2 border-rule border-t-action motion-reduce:animate-[spin_3s_linear_infinite]"
        />
        Loading more as you scroll
      </div>
    </div>
  );
}

function ErrorState({ onRetry }: { onRetry: () => void }) {
  return (
    <section className="flex flex-col items-center gap-3.5 rounded-2xl bg-raised px-4 py-10 text-center inset-ring inset-ring-rule sm:px-6 sm:py-14">
      <span aria-hidden="true" className="grid size-12 place-items-center rounded-xl bg-field text-error">
        <WarningIcon />
      </span>
      <h3 className="text-[19px] font-semibold text-ink">Cinemeta did not answer</h3>
      <p className="max-w-[52ch] text-[15px] leading-[1.55] text-soft">
        The catalog took too long to reply. Lists you opened before stay cached for a few hours.
      </p>
      <button type="button" onClick={onRetry} className={RAISED_ACTION}>
        <RefreshIcon />
        Try again
      </button>
    </section>
  );
}

function EmptyState({ filter, onApply }: { filter: ExploreFilter; onApply: (next: ExploreFilter) => void }) {
  const copy = emptyExplore(filter);
  const remove = copy.remove;
  const removeFilter = () => {
    if (!remove) return;
    if (remove.key === "genre") onApply(patchExplore(filter, { genre: null }));
    else if (remove.key === "year") onApply(patchExplore(filter, { year: null }));
    else onApply(patchExplore(filter, { rating: null }));
  };
  return (
    <section className="flex flex-col items-center gap-3.5 rounded-2xl bg-raised px-4 py-10 text-center inset-ring inset-ring-rule sm:px-6 sm:py-14">
      <span aria-hidden="true" className="grid size-12 place-items-center rounded-xl bg-field text-soft">
        <FilterLinesIcon />
      </span>
      <h3 className="text-[19px] font-semibold text-ink">{copy.heading}</h3>
      <p className="max-w-[52ch] text-[15px] leading-[1.55] text-soft">{copy.body}</p>
      <div className="flex flex-wrap items-center justify-center gap-2">
        {remove && (
          <button type="button" onClick={removeFilter} className={RAISED_ACTION}>
            {remove.label}
          </button>
        )}
        <button type="button" onClick={() => onApply(clearExploreFilters(filter))} className={QUIET_ACTION}>
          {copy.clear}
        </button>
      </div>
    </section>
  );
}

function MoreError({ onRetry }: { onRetry: () => void }) {
  return (
    <div role="alert" className="flex flex-wrap items-center justify-center gap-3 text-[14px] text-soft">
      <span>More titles did not load.</span>
      <button
        type="button"
        onClick={onRetry}
        className="inline-flex h-10 cursor-pointer items-center gap-2 rounded-[0.625rem] bg-raised px-3.5 font-medium text-ink inset-ring inset-ring-rule hover:bg-white/5"
      >
        <RefreshIcon />
        Try again
      </button>
    </div>
  );
}

export function ExploreGrid({
  filter,
  state,
  loadMore,
  retry,
  retryMore,
  onApply,
}: {
  filter: ExploreFilter;
  state: ExploreState;
  loadMore: () => void;
  retry: () => void;
  retryMore: () => void;
  onApply: (next: ExploreFilter) => void;
}) {
  const sentinel = useRef<HTMLDivElement>(null);
  const hasMore = state.status === "ready" && state.items.length > 0 && state.nextCursor !== null && !state.truncated;

  useEffect(() => {
    if (!hasMore || state.loadingMore || state.moreError) return;
    const target = sentinel.current;
    if (!target) return;
    const rect = target.getBoundingClientRect();
    if (rect.top <= innerHeight + 600 && rect.bottom >= -600) loadMore();
    if (typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadMore();
      },
      { rootMargin: "600px" },
    );
    observer.observe(target);
    return () => observer.disconnect();
  }, [hasMore, state.loadingMore, state.moreError, state.items.length, loadMore]);

  if (state.status === "loading") return <SkeletonGrid count={12} />;
  if (state.status === "failed") return <ErrorState onRetry={retry} />;
  if (state.items.length === 0) return <EmptyState filter={filter} onApply={onApply} />;

  return (
    <>
      <TitleGrid
        titles={state.items}
        label={exploreHeading(filter)}
        hrefFor={(card) => titlePath(card.id)}
        columns={6}
      />
      {state.loadingMore && <LoadingFooter />}
      {state.moreError && !state.loadingMore && <MoreError onRetry={retryMore} />}
      {!state.loadingMore && !state.moreError && state.nextCursor === null && (
        <p className="text-center text-[14px] text-soft">{exploreEndLine(state.truncated, state.stale)}</p>
      )}
      {hasMore && <div ref={sentinel} aria-hidden="true" className="h-px" />}
    </>
  );
}
