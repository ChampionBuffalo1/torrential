import { Fragment, memo, type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import { type CatalogItem, type CatalogSort, artUrl } from "../api";
import { isBack } from "../lib/tv";
import { Link, titlePath } from "../router";
import { Blank, Picture } from "../titles/Picture";
import { Header } from "../ui/Header";
import { Skeleton } from "../ui/Skeleton";
import {
  DEFAULT_EXPLORE,
  type ExploreFilter,
  GENRES,
  patchExplore,
  sameYearRange,
  type YearSpan,
  yearRangeLabel,
  yearSpanOf,
  yearSpans,
} from "./query";
import { useGenreRow } from "./useGenres";
import type { ExploreState } from "./useExplore";
import { emptyExplore, exploreHeading } from "./words";

const SORT_LABELS: Record<CatalogSort, string> = {
  popular: "Popular",
  featured: "Featured",
  new: "New",
};

const SORT_OPTIONS: readonly CatalogSort[] = ["popular", "featured", "new"];
const RATINGS: readonly { value: 6 | 7 | 8 | null; label: string }[] = [
  { value: null, label: "Any" },
  { value: 6, label: "6+" },
  { value: 7, label: "7+" },
  { value: 8, label: "8+" },
];

const PILL =
  "inline-flex h-[2.6667rem] shrink-0 cursor-pointer items-center rounded-[0.6667rem] px-[1.1667rem] text-[1rem] font-medium text-ink";
const PILL_CELL =
  "inline-flex h-[2.6667rem] min-w-0 flex-1 cursor-pointer items-center justify-center rounded-[0.6667rem] px-[1.1667rem] text-[1rem] font-medium text-ink";
const PILL_YEAR =
  "inline-flex h-[2.6667rem] min-w-0 flex-1 cursor-pointer items-center justify-center rounded-[0.6667rem] px-[0.3333rem] text-[1rem] font-medium text-ink";
const PILL_ON = "bg-action/14 inset-ring-[2px] inset-ring-action";
const PILL_OFF = "bg-raised inset-ring inset-ring-rule hover:bg-white/5";

const spanKey = (span: YearSpan) => `${span.from}-${span.to}`;

const CARD_ACTION =
  "inline-flex h-[2.6667rem] cursor-pointer items-center justify-center gap-[0.3333rem] rounded-[0.4167rem] px-[1rem] text-[0.9167rem] font-semibold";
const RAISED_ACTION = `${CARD_ACTION} bg-raised text-ink inset-ring inset-ring-rule hover:bg-white/5`;
const QUIET_ACTION = `${CARD_ACTION} text-soft hover:text-ink`;

function ChevronIcon({ expanded = false }: { expanded?: boolean }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={`size-[0.9167rem] transition-transform motion-reduce:transition-none ${expanded ? "rotate-180" : ""}`}
    >
      <path d="m6 9 6 6 6-6" />
    </svg>
  );
}

function CloseIcon() {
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
      <path d="M6 6l12 12M18 6 6 18" />
    </svg>
  );
}

function FilterLinesIcon({ className = "size-[1.125rem]" }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <path d="M4 6h16" />
      <path d="M7 12h10" />
      <path d="M10 18h4" />
    </svg>
  );
}

function WarningIcon({ className = "size-[1.125rem]" }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <path d="M12 4 2.5 20h19z" />
      <path d="M12 10v4.5" />
      <path d="M12 17.3v.2" />
    </svg>
  );
}

function RefreshIcon({ className = "size-[1rem]" }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <path d="M19 12a7 7 0 1 1-2-4.9" />
      <path d="M19 4v4h-4" />
    </svg>
  );
}

function CloudOffIcon({ className = "size-[1.125rem]" }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <path d="M7 18h10a4 4 0 0 0 .5-8 6 6 0 0 0-11.5 1.5A3.3 3.3 0 0 0 7 18z" />
      <path d="M4 4l16 16" />
    </svg>
  );
}

function TvDialog({
  open,
  title,
  widthClass,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  widthClass: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    if (!open) {
      if (node.open) node.close();
      return;
    }
    const active = document.activeElement;
    opener.current = active instanceof HTMLElement ? active : null;
    if (!node.open) node.showModal();
    closeButton.current?.focus();
  }, [open]);

  const close = () => {
    if (dialog.current?.open) dialog.current.close();
    else onClose();
  };

  const closed = () => {
    const last = opener.current;
    opener.current = null;
    if (last?.isConnected) last.focus({ preventScroll: true });
    onClose();
  };

  return (
    <dialog
      ref={dialog}
      data-overlay=""
      aria-labelledby={titleId}
      onClose={closed}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      onKeyDown={(event) => {
        if (!isBack(event.nativeEvent)) return;
        event.preventDefault();
        event.stopPropagation();
        close();
      }}
      onClick={(event) => {
        if (event.target === dialog.current) close();
      }}
      className={`fixed inset-0 m-auto max-h-[86vh] ${widthClass} flex-col overflow-hidden rounded-[0.6667rem] border-0 bg-menu p-0 text-ink shadow-[inset_0_0_0_1px_var(--color-rule),0_24px_48px_-12px_rgba(0,0,0,0.7)] backdrop:bg-black/60 open:flex`}
    >
      <div className="flex shrink-0 items-center justify-between gap-[1rem] py-[1rem] pr-[1rem] pl-[1.3333rem]">
        <h2 id={titleId} className="text-[1.25rem] font-[650] text-ink">
          {title}
        </h2>
        <button
          ref={closeButton}
          type="button"
          aria-label={`Close ${title.toLowerCase()}`}
          onClick={close}
          className="grid size-[2.6667rem] cursor-pointer place-items-center rounded-[0.5rem] text-soft hover:bg-white/5 hover:text-ink"
        >
          <CloseIcon />
        </button>
      </div>
      {children}
    </dialog>
  );
}

function TvFilterDialog({
  open,
  filter,
  years,
  onClose,
  onApply,
}: {
  open: boolean;
  filter: ExploreFilter;
  years: readonly number[];
  onClose: () => void;
  onApply: (next: ExploreFilter) => void;
}) {
  const [draft, setDraft] = useState(filter);
  const [expandedSpan, setExpandedSpan] = useState<string | null>(null);
  const spans = yearSpans(years);
  const rows: YearSpan[][] = [];
  for (let at = 0; at < spans.length; at += 4) rows.push(spans.slice(at, at + 4));

  useEffect(() => {
    if (!open) return;
    setDraft(filter);
    const span = yearSpanOf(yearSpans(years), filter.year);
    setExpandedSpan(span ? spanKey(span) : null);
  }, [open]);

  const set = (change: Partial<ExploreFilter>) => setDraft((before) => patchExplore(before, change));

  return (
    <TvDialog open={open} title="Filters" widthClass="w-[min(90vw,60rem)]" onClose={onClose}>
      <div className="flex min-h-0 flex-1 flex-col gap-[1rem] overflow-y-auto overscroll-contain px-[1.3333rem] py-[0.5rem]">
        <section className="flex flex-col gap-[0.5rem]">
          <span className="text-[0.9167rem] font-semibold text-soft">Genre</span>
          <div className="flex flex-wrap gap-[0.5rem]">
            {GENRES.map((genre) => {
              const selected = draft.genre === genre;
              return (
                <button
                  key={genre}
                  type="button"
                  aria-pressed={selected}
                  onClick={() =>
                    setDraft((before) => patchExplore(before, { genre: before.genre === genre ? null : genre }))
                  }
                  className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
                >
                  {genre}
                </button>
              );
            })}
          </div>
        </section>
        <section className="flex flex-col gap-[0.5rem]">
          <span className="text-[0.9167rem] font-semibold text-soft">Year</span>
          <div className="flex flex-col gap-[0.5rem]">
            <div className="flex">
              <button
                type="button"
                aria-pressed={draft.year === null}
                onClick={() => set({ year: null })}
                className={`${PILL} ${draft.year === null ? PILL_ON : PILL_OFF}`}
              >
                Any year
              </button>
            </div>
            {rows.map((row) => {
              const expandedInRow = row.find((span) => spanKey(span) === expandedSpan);
              return (
                <Fragment key={spanKey(row[0]!)}>
                  <div className="grid grid-cols-4 gap-[0.5rem]">
                    {row.map((span) => {
                      const key = spanKey(span);
                      const range = { from: span.from, to: span.to };
                      const selected = sameYearRange(draft.year, range);
                      const openSpan = expandedSpan === key;
                      return (
                        <div key={key} className="flex min-w-0 items-center gap-[0.25rem]">
                          <button
                            type="button"
                            aria-pressed={selected}
                            onClick={() => set({ year: range })}
                            className={`${PILL_CELL} ${selected ? PILL_ON : PILL_OFF}`}
                          >
                            {yearRangeLabel(range)}
                          </button>
                          <button
                            type="button"
                            aria-expanded={openSpan}
                            aria-label={`${openSpan ? "Hide" : "Show"} years in ${yearRangeLabel(range)}`}
                            onClick={() => setExpandedSpan(openSpan ? null : key)}
                            className={`grid size-[2.6667rem] shrink-0 cursor-pointer place-items-center rounded-[0.6667rem] ${
                              openSpan ? "bg-action/10 text-ink inset-ring-[2px] inset-ring-action" : PILL_OFF
                            }`}
                          >
                            <ChevronIcon expanded={openSpan} />
                          </button>
                        </div>
                      );
                    })}
                  </div>
                  {expandedInRow && (
                    <div
                      className="flex gap-[0.5rem]"
                      role="group"
                      aria-label={`${yearRangeLabel(expandedInRow)} years`}
                    >
                      {expandedInRow.years.map((year) => {
                        const selected = sameYearRange(draft.year, { from: year, to: year });
                        return (
                          <button
                            key={year}
                            type="button"
                            aria-pressed={selected}
                            onClick={() => set({ year: { from: year, to: year } })}
                            className={`${PILL_YEAR} ${selected ? PILL_ON : PILL_OFF}`}
                          >
                            {year}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </Fragment>
              );
            })}
          </div>
        </section>
        <section className="flex flex-col gap-[0.5rem]">
          <span className="text-[0.9167rem] font-semibold text-soft">Minimum rating</span>
          <div className="flex flex-wrap gap-[0.5rem]">
            {RATINGS.map((option) => {
              const selected = draft.rating === option.value;
              return (
                <button
                  key={option.label}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => set({ rating: option.value })}
                  className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
                >
                  {option.label}
                </button>
              );
            })}
          </div>
        </section>
      </div>
      <div className="grid shrink-0 grid-cols-2 gap-[0.4167rem] border-t border-rule px-[1.3333rem] pt-[0.5rem] pb-[1rem]">
        <button
          type="button"
          onClick={() => setDraft((before) => patchExplore(before, { genre: null, year: null, rating: null }))}
          className={`${RAISED_ACTION} w-full`}
        >
          Clear
        </button>
        <button
          type="button"
          onClick={() => onApply(draft)}
          className="inline-flex h-[2.6667rem] w-full cursor-pointer items-center justify-center rounded-[0.4167rem] bg-ink px-[1rem] text-[0.9167rem] font-semibold text-paper hover:bg-white"
        >
          Show results
        </button>
      </div>
    </TvDialog>
  );
}

function TvSortDialog({
  open,
  sort,
  onClose,
  onPick,
}: {
  open: boolean;
  sort: CatalogSort;
  onClose: () => void;
  onPick: (sort: CatalogSort) => void;
}) {
  return (
    <TvDialog open={open} title="Sort by" widthClass="w-[min(90vw,26rem)]" onClose={onClose}>
      <div className="flex flex-wrap gap-[0.5rem] px-[1.3333rem] pt-[0.25rem] pb-[1.3333rem]">
        {SORT_OPTIONS.map((option) => {
          const selected = sort === option;
          return (
            <button
              key={option}
              type="button"
              aria-pressed={selected}
              onClick={() => onPick(option)}
              className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
            >
              {SORT_LABELS[option]}
            </button>
          );
        })}
      </div>
    </TvDialog>
  );
}

function TvStateCard({
  icon,
  tone = "text-soft",
  heading,
  body,
  children,
}: {
  icon: ReactNode;
  tone?: string;
  heading: string;
  body: string;
  children?: ReactNode;
}) {
  return (
    <section className="flex max-w-[60rem] flex-col items-start gap-[0.6667rem] rounded-[0.6667rem] bg-raised p-[1.6667rem] inset-ring inset-ring-rule">
      <span aria-hidden="true" className={`grid size-[2rem] place-items-center rounded-[0.5rem] bg-field ${tone}`}>
        {icon}
      </span>
      <h3 className="text-[1.0833rem] font-semibold text-ink">{heading}</h3>
      <p className="max-w-[52ch] text-[0.9167rem] leading-[1.5] text-soft">{body}</p>
      {children && <div className="flex flex-wrap items-center gap-[0.5rem]">{children}</div>}
    </section>
  );
}

function TvSkeleton({ count }: { count: number }) {
  return (
    <ol
      role="list"
      aria-busy="true"
      aria-label="Loading titles"
      className="flex flex-wrap gap-[1.1667rem] py-[0.3333rem]"
    >
      {Array.from({ length: count }, (_, at) => (
        <li key={at} className="w-[8.9167rem]">
          <Skeleton className="aspect-[2/3] w-full" />
        </li>
      ))}
    </ol>
  );
}

function TvLoadingFooter() {
  return (
    <div aria-live="polite" className="flex flex-col gap-[1rem]">
      <div aria-hidden="true" className="flex flex-wrap gap-[1.1667rem]">
        {Array.from({ length: 7 }, (_, at) => (
          <Skeleton key={at} className="aspect-[2/3] w-[8.9167rem] shrink-0" />
        ))}
      </div>
      <div role="status" className="flex items-center justify-center gap-[0.5rem] text-[0.9167rem] text-soft">
        <span
          aria-hidden="true"
          className="size-[1.125rem] shrink-0 animate-spin rounded-full border-2 border-rule border-t-action motion-reduce:animate-[spin_3s_linear_infinite]"
        />
        Loading more as you scroll
      </div>
    </div>
  );
}

function factsOf(item: CatalogItem): string {
  return [
    item.year,
    item.kind === "series" ? "Series" : "Film",
    item.genres.length > 0 ? item.genres.join(", ") : null,
    item.rating !== null ? `★ ${item.rating.toFixed(1)}` : null,
  ]
    .filter((fact) => fact !== null && fact !== undefined)
    .join(" · ");
}

const TvCard = memo(function TvCard({
  item,
  index,
  onFocus,
}: {
  item: CatalogItem;
  index: number;
  onFocus: (id: string, index: number) => void;
}) {
  return (
    <li className="w-[8.9167rem] shrink-0">
      <Link
        href={titlePath(item.id)}
        onFocus={() => onFocus(item.id, index)}
        className="group/card block rounded-[0.5833rem] tv:focus:outline-none"
      >
        <div className="relative aspect-[2/3] overflow-hidden rounded-[0.5833rem] bg-raised outline-1 -outline-offset-1 outline-white/8 group-hover/card:outline-white/30 tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:shadow-[0_30px_60px_-20px_rgba(0,0,0,0.8)] tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
          <Picture
            src={artUrl(item.id, "poster")}
            alt=""
            className="absolute inset-0 size-full object-cover"
            fallback={<Blank kind={item.kind} />}
          />
        </div>
      </Link>
    </li>
  );
});

function TvRow({
  items,
  startIndex,
  onFocus,
}: {
  items: CatalogItem[];
  startIndex: number;
  onFocus: (id: string, index: number) => void;
}) {
  return (
    <ol role="list" aria-label="Films and shows" className="flex flex-wrap gap-[1.1667rem]">
      {items.map((item, at) => (
        <TvCard key={item.id} item={item} index={startIndex + at} onFocus={onFocus} />
      ))}
    </ol>
  );
}

function chunk<T>(items: readonly T[], size: number): T[][] {
  const rows: T[][] = [];
  for (let at = 0; at < items.length; at += size) rows.push(items.slice(at, at + size));
  return rows;
}

export function ExploreTv({
  filter,
  years,
  state,
  lookupsOff,
  onChange,
  onApply,
  onRetry,
  onRetryMore,
  loadMore,
}: {
  filter: ExploreFilter;
  years: readonly number[];
  state: ExploreState;
  lookupsOff: boolean;
  onChange: (change: Partial<ExploreFilter>) => void;
  onApply: (next: ExploreFilter) => void;
  onRetry: () => void;
  onRetryMore: () => void;
  loadMore: () => void;
}) {
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"filters" | "sort" | null>(null);
  const { genres: topGenres } = useGenreRow(filter.type, { enabled: !lookupsOff });
  const items = state.items;
  const itemCount = useRef(items.length);
  itemCount.current = items.length;
  const activeItem = items.find((item) => item.id === focusedId) ?? items[0] ?? null;
  const empty = emptyExplore(filter);

  const focusItem = useCallback(
    (id: string, index: number) => {
      setFocusedId(id);
      if (index >= itemCount.current - 4) loadMore();
    },
    [loadMore],
  );

  const rows = chunk(items, 7);
  const firstRow = rows[0] ?? [];
  const remainingRows = rows.slice(1);
  const moreActive =
    (filter.genre !== null && !topGenres.includes(filter.genre)) || filter.year !== null || filter.rating !== null;
  const removeLast = () => {
    const remove = empty.remove;
    if (!remove) return;
    if (remove.key === "genre") onApply(patchExplore(filter, { genre: null }));
    else if (remove.key === "year") onApply(patchExplore(filter, { year: null }));
    else onApply(patchExplore(filter, { rating: null }));
  };

  if (lookupsOff) {
    return (
      <div className="min-h-dvh bg-paper text-soft">
        <Header current="explore" />
        <div className="shell pt-[1.3333rem] pb-[2rem]">
          <main>
            <TvStateCard
              icon={<CloudOffIcon />}
              heading="Title lookups are turned off"
              body="Explore and the trending rows are hidden. Search still finds torrents."
            />
          </main>
        </div>
      </div>
    );
  }

  return (
    <div className="min-h-dvh bg-paper text-soft">
      <Header current="explore" />
      <div className="shell pt-[1.3333rem] pb-[2rem]">
        <main className="flex flex-col gap-[1.3333rem]">
          <div className="mt-[0.3333rem] flex flex-wrap items-center gap-[0.6667rem]">
            {(
              [
                ["all", "All"],
                ["movies", "Movies"],
                ["shows", "Shows"],
              ] as const
            ).map(([value, label]) => {
              const selected = filter.type === value;
              return (
                <button
                  key={value}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => onChange({ type: value })}
                  className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
                >
                  {label}
                </button>
              );
            })}
            <span aria-hidden="true" className="mx-[0.5rem] my-[0.4167rem] h-[1.8333rem] w-[0.0833rem] bg-rule" />
            <button
              type="button"
              aria-haspopup="dialog"
              onClick={() => setDialog("sort")}
              className={`${PILL} ${PILL_OFF}`}
            >
              <span className="mr-[0.5rem] text-soft">Sort by</span>
              {SORT_LABELS[filter.sort]}
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-[0.6667rem]">
            <span className="mr-[0.3333rem] text-[0.9167rem] font-semibold text-soft">Genre</span>
            {topGenres.map((genre) => {
              const selected = filter.genre === genre;
              return (
                <button
                  key={genre}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => onChange({ genre: selected ? null : genre })}
                  className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
                >
                  {genre}
                </button>
              );
            })}
            <button
              type="button"
              aria-haspopup="dialog"
              onClick={() => setDialog("filters")}
              className={`${PILL} ${moreActive ? PILL_ON : PILL_OFF}`}
            >
              More genres
              <span className="ml-[0.4167rem] flex text-soft">
                <ChevronIcon />
              </span>
            </button>
          </div>

          <h2 className="text-[1.25rem] leading-[36px] font-semibold text-ink">{exploreHeading(filter)}</h2>

          {state.status === "loading" ? (
            <TvSkeleton count={14} />
          ) : state.status === "failed" ? (
            <TvStateCard
              icon={<WarningIcon />}
              tone="text-error"
              heading="Cinemeta did not answer"
              body="The catalog took too long to reply. Lists you opened before stay cached for a few hours."
            >
              <button type="button" onClick={onRetry} className={RAISED_ACTION}>
                <RefreshIcon />
                Try again
              </button>
            </TvStateCard>
          ) : items.length === 0 ? (
            <TvStateCard icon={<FilterLinesIcon />} heading={empty.heading} body={empty.body}>
              {empty.remove && (
                <button type="button" onClick={removeLast} className={RAISED_ACTION}>
                  {empty.remove.label}
                </button>
              )}
              <button type="button" onClick={() => onApply(DEFAULT_EXPLORE)} className={QUIET_ACTION}>
                {empty.clear}
              </button>
            </TvStateCard>
          ) : (
            <>
              <div className="py-[0.3333rem]">
                <TvRow items={firstRow} startIndex={0} onFocus={focusItem} />
              </div>
              {activeItem && (
                <div className="flex flex-col gap-[0.25rem]">
                  <h3 className="text-[1.3333rem] leading-[1.2] font-[650] text-ink">{activeItem.name}</h3>
                  <p className="text-[0.9167rem] leading-[1.2] text-soft tabular-nums">{factsOf(activeItem)}</p>
                </div>
              )}
              {remainingRows.length > 0 && (
                <div className="mt-[0.5rem] flex flex-col gap-[1.1667rem]">
                  {remainingRows.map((row, at) => (
                    <TvRow key={at} items={row} startIndex={(at + 1) * 7} onFocus={focusItem} />
                  ))}
                </div>
              )}
              {state.loadingMore && <TvLoadingFooter />}
              {state.moreError && !state.loadingMore && (
                <div
                  role="alert"
                  className="flex flex-wrap items-center justify-center gap-[0.6667rem] text-[0.9167rem] text-soft"
                >
                  <span>More titles did not load.</span>
                  <button type="button" onClick={onRetryMore} className={RAISED_ACTION}>
                    <RefreshIcon />
                    Try again
                  </button>
                </div>
              )}
              {!state.loadingMore && !state.moreError && state.nextCursor === null && (
                <p className="text-center text-[0.9167rem] text-soft">That’s everything for these filters.</p>
              )}
            </>
          )}
        </main>
      </div>

      <TvFilterDialog
        open={dialog === "filters"}
        filter={filter}
        years={years}
        onClose={() => setDialog(null)}
        onApply={(next) => {
          setDialog(null);
          onApply(next);
        }}
      />
      <TvSortDialog
        open={dialog === "sort"}
        sort={filter.sort}
        onClose={() => setDialog(null)}
        onPick={(sort) => {
          setDialog(null);
          onChange({ sort });
        }}
      />
    </div>
  );
}
