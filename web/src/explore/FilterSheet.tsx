import { Fragment, type ReactNode, useEffect, useId, useRef, useState } from "react";
import type { CatalogSort } from "../api";
import { isBack } from "../lib/tv";
import { SegmentedControl, type SegmentedOption } from "../ui/SegmentedControl";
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

const TYPE_OPTIONS: readonly SegmentedOption<ExploreFilter["type"]>[] = [
  { value: "all", label: "All" },
  { value: "movies", label: "Movies" },
  { value: "shows", label: "Shows" },
];

const SORT_OPTIONS: readonly { value: CatalogSort; label: string }[] = [
  { value: "popular", label: "Popular" },
  { value: "featured", label: "Featured" },
  { value: "new", label: "New" },
];

const RATINGS: readonly { value: 6 | 7 | 8 | null; label: string }[] = [
  { value: null, label: "Any" },
  { value: 6, label: "6+" },
  { value: 7, label: "7+" },
  { value: 8, label: "8+" },
];

const PILL = "relative hit-area h-10 shrink-0 cursor-pointer rounded-full px-[13px] text-sm text-ink";
const PILL_CELL = "relative hit-area h-10 min-w-0 flex-1 cursor-pointer rounded-full px-[13px] text-sm text-ink";
const PILL_YEAR = "relative hit-area h-10 min-w-0 flex-1 cursor-pointer rounded-full px-1 text-sm text-ink";
const PILL_ON = "bg-action/14 inset-ring-[1.5px] inset-ring-action";
const PILL_OFF = "bg-raised inset-ring inset-ring-rule hover:bg-white/5";

const spanKey = (span: YearSpan) => `${span.from}-${span.to}`;

function ChevronIcon({ expanded }: { expanded: boolean }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={`size-4 transition-transform motion-reduce:transition-none ${expanded ? "rotate-180" : ""}`}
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

function Section({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2.5">
      <span className="text-[14px] leading-[17px] font-semibold text-soft">{label}</span>
      {children}
    </section>
  );
}

export function FilterSheet({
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
  const dialog = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const titleId = useId();
  const [draft, setDraft] = useState(filter);
  const [expandedSpan, setExpandedSpan] = useState<string | null>(null);

  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    if (!open) {
      if (node.open) node.close();
      return;
    }
    const active = document.activeElement;
    opener.current = active instanceof HTMLElement ? active : null;
    setDraft(filter);
    const span = yearSpanOf(yearSpans(years), filter.year);
    setExpandedSpan(span ? spanKey(span) : null);
    if (!node.open) node.showModal();
    closeButton.current?.focus();
    const root = document.documentElement;
    const overflow = root.style.overflow;
    root.style.overflow = "hidden";
    return () => {
      root.style.overflow = overflow;
    };
  }, [open]);

  const close = () => {
    if (dialog.current?.open) dialog.current.close();
    else onClose();
  };

  const closed = () => {
    const last =
      opener.current?.isConnected === true
        ? opener.current
        : document.querySelector<HTMLElement>("[data-filters-trigger]");
    opener.current = null;
    last?.focus({ preventScroll: true });
    onClose();
  };

  const set = (change: Partial<ExploreFilter>) => setDraft((before) => patchExplore(before, change));
  const spans = yearSpans(years);
  const rows: YearSpan[][] = [];
  for (let at = 0; at < spans.length; at += 2) rows.push(spans.slice(at, at + 2));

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
      className="fixed inset-x-0 bottom-0 top-auto m-0 h-[min(43.125rem,calc(100dvh-9.625rem))] max-h-[calc(100dvh-9.625rem)] w-full max-w-none flex-col overflow-hidden rounded-t-[20px] border-0 bg-sheet p-0 text-ink shadow-[inset_0_1px_0_var(--color-rule),0_-30px_60px_rgba(0,0,0,0.6)] backdrop:bg-black/50 open:flex"
    >
      <div aria-hidden="true" className="flex justify-center pt-2">
        <span className="h-1 w-[38px] rounded-[9px] bg-rule" />
      </div>
      <div className="flex items-center justify-between pt-1 pr-2 pb-0.5 pl-[18px]">
        <h2 id={titleId} className="text-[19px] leading-[23px] font-[650] text-ink">
          Filters
        </h2>
        <button
          ref={closeButton}
          type="button"
          aria-label="Close filters"
          onClick={close}
          className="grid size-11 cursor-pointer place-items-center rounded-[0.625rem] text-soft hover:bg-white/5 hover:text-ink"
        >
          <CloseIcon />
        </button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto overscroll-contain px-[18px] pt-1 pb-3">
        <Section label="Type">
          <SegmentedControl
            label="Type"
            options={TYPE_OPTIONS}
            value={draft.type}
            onChange={(type) => set({ type })}
            fill
          />
        </Section>
        <Section label="Sort by">
          <div className="flex flex-wrap gap-2">
            {SORT_OPTIONS.map((option) => {
              const selected = draft.sort === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => set({ sort: option.value })}
                  className={`${PILL} ${selected ? PILL_ON : PILL_OFF}`}
                >
                  {option.label}
                </button>
              );
            })}
          </div>
        </Section>
        <Section label="Genre">
          <div className="flex flex-wrap gap-2">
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
        </Section>
        <Section label="Year">
          <div className="flex flex-col gap-2">
            <div className="flex">
              <button
                type="button"
                aria-pressed={draft.year === null}
                onClick={() => set({ year: null })}
                className={`${PILL} ${draft.year === null ? PILL_ON : PILL_OFF}`}
              >
                Any
              </button>
            </div>
            {rows.map((row) => {
              const expandedInRow = row.find((span) => spanKey(span) === expandedSpan);
              return (
                <Fragment key={spanKey(row[0]!)}>
                  <div className="grid grid-cols-2 gap-2">
                    {row.map((span) => {
                      const key = spanKey(span);
                      const range = { from: span.from, to: span.to };
                      const selected = sameYearRange(draft.year, range);
                      const openSpan = expandedSpan === key;
                      return (
                        <div key={key} className="flex min-w-0 items-center gap-1">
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
                            className={`grid size-10 shrink-0 cursor-pointer place-items-center rounded-full ${
                              openSpan ? "bg-action/10 text-ink inset-ring-[1.5px] inset-ring-action" : PILL_OFF
                            }`}
                          >
                            <ChevronIcon expanded={openSpan} />
                          </button>
                        </div>
                      );
                    })}
                  </div>
                  {expandedInRow && (
                    <div className="flex gap-2" role="group" aria-label={`${yearRangeLabel(expandedInRow)} years`}>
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
        </Section>
        <Section label="Minimum rating">
          <div className="flex flex-wrap gap-2">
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
        </Section>
      </div>
      <div className="grid shrink-0 grid-cols-2 gap-2.5 border-t border-rule px-[18px] pt-3 pb-[max(20px,env(safe-area-inset-bottom))]">
        <button
          type="button"
          onClick={() => setDraft(DEFAULT_EXPLORE)}
          className="inline-flex h-11 w-full cursor-pointer items-center justify-center rounded-[0.625rem] bg-raised px-[18px] text-[15px] font-semibold text-ink inset-ring inset-ring-rule hover:bg-white/5"
        >
          Clear
        </button>
        <button
          type="button"
          onClick={() => onApply(draft)}
          className="inline-flex h-11 w-full cursor-pointer items-center justify-center rounded-[0.625rem] bg-ink px-[18px] text-[15px] font-semibold text-paper hover:bg-white"
        >
          Show results
        </button>
      </div>
    </dialog>
  );
}
