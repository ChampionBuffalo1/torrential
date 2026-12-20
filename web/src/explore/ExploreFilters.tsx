import type { CatalogSort, CatalogType } from "../api";
import { FilterChip } from "../ui/FilterChip";
import { FilterMenu, type FilterMenuGroup, type FilterMenuOption } from "../ui/FilterMenu";
import { SegmentedControl, type SegmentedOption } from "../ui/SegmentedControl";
import { activeChips, clearExploreFilters, type ExploreFilter, GENRES, groupYearsByDecade } from "./query";

const TYPE_OPTIONS: readonly SegmentedOption<CatalogType>[] = [
  { value: "all", label: "All" },
  { value: "movies", label: "Movies" },
  { value: "shows", label: "Shows" },
];

const SORT_OPTIONS: readonly FilterMenuOption<CatalogSort>[] = [
  { value: "popular", label: "Popular" },
  { value: "featured", label: "Featured" },
  { value: "new", label: "New" },
];

const SORT_LABELS: Record<CatalogSort, string> = {
  popular: "Popular",
  featured: "Featured",
  new: "New",
};

const RATING_OPTIONS: readonly FilterMenuOption<string>[] = [
  { value: "", label: "Any" },
  { value: "6", label: "6+" },
  { value: "7", label: "7+" },
  { value: "8", label: "8+" },
];

const GENRE_OPTIONS: readonly FilterMenuOption<string>[] = [
  { value: "", label: "Any genre" },
  ...GENRES.map((genre) => ({ value: genre, label: genre })),
];

const ANY_YEAR_OPTIONS: readonly FilterMenuOption<string>[] = [{ value: "", label: "Any year" }];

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
      className="size-4"
    >
      <path d="M4 6h16" />
      <path d="M7 12h10" />
      <path d="M10 18h4" />
    </svg>
  );
}

function ClearAll({ onClear }: { onClear: () => void }) {
  return (
    <button
      type="button"
      onClick={onClear}
      className="inline-flex h-10 cursor-pointer items-center rounded-[0.625rem] px-3.5 text-sm font-medium text-ink inset-ring inset-ring-rule hover:bg-white/5"
    >
      Clear all
    </button>
  );
}

export function ExploreFilters({
  filter,
  years,
  onChange,
  onApply,
  onOpenFilters,
}: {
  filter: ExploreFilter;
  years: readonly number[];
  onChange: (change: Partial<ExploreFilter>) => void;
  onApply: (next: ExploreFilter) => void;
  onOpenFilters: () => void;
}) {
  const chips = activeChips(filter);
  const yearGroups: FilterMenuGroup<string>[] = groupYearsByDecade(years).map((group) => ({
    label: group.label,
    options: group.years.map((year) => ({ value: String(year), label: String(year) })),
  }));

  return (
    <>
      <section
        aria-label="Filters"
        className="hidden flex-col gap-3.5 rounded-2xl bg-raised p-[18px] inset-ring inset-ring-rule sm:flex"
      >
        <div className="flex flex-wrap items-end gap-x-[18px] gap-y-4">
          <div className="flex flex-col gap-[0.4375rem]">
            <span className="text-[13px] font-semibold text-soft">Type</span>
            <SegmentedControl
              label="Type"
              options={TYPE_OPTIONS}
              value={filter.type}
              onChange={(type) => onChange({ type })}
            />
          </div>
          <FilterMenu
            label="Genre"
            valueLabel={filter.genre ?? "Any genre"}
            active={filter.genre !== null}
            placeholder={filter.genre === null}
            header="All Cinemeta genres"
            options={GENRE_OPTIONS}
            value={filter.genre ?? ""}
            onChange={(genre) => onChange({ genre: genre === "" ? null : genre })}
            columns={3}
            className="min-w-[170px]"
          />
          <FilterMenu
            label="Year"
            valueLabel={filter.year !== null ? String(filter.year) : "Any year"}
            active={filter.year !== null}
            placeholder={filter.year === null}
            header="Release year"
            options={ANY_YEAR_OPTIONS}
            groups={yearGroups}
            value={filter.year !== null ? String(filter.year) : ""}
            onChange={(year) => onChange({ year: year === "" ? null : Number(year) })}
            columns={4}
            marker="none"
            className="min-w-[140px]"
          />
          <FilterMenu
            label="Minimum rating"
            valueLabel={filter.rating !== null ? `${filter.rating}+ and up` : "Any rating"}
            active={filter.rating !== null}
            placeholder={filter.rating === null}
            header="Minimum IMDb rating"
            options={RATING_OPTIONS}
            value={filter.rating !== null ? String(filter.rating) : ""}
            onChange={(rating) => onChange({ rating: rating === "" ? null : (Number(rating) as 6 | 7 | 8) })}
            className="min-w-[170px]"
          />
          <FilterMenu<CatalogSort>
            label="Sort by"
            valueLabel={SORT_LABELS[filter.sort]}
            active={filter.sort !== "popular"}
            options={SORT_OPTIONS}
            value={filter.sort}
            onChange={(sort) => onChange({ sort })}
            className="ml-auto min-w-[150px]"
          />
        </div>
        {chips.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-3.5">
            <span className="mr-1 text-[13px] font-semibold text-soft">Active filters</span>
            {chips.map((chip) => (
              <FilterChip key={chip.key} label={chip.label} onRemove={() => onApply(chip.remove(filter))} />
            ))}
            <ClearAll onClear={() => onApply(clearExploreFilters(filter))} />
          </div>
        )}
      </section>

      <div className="flex flex-col gap-4 sm:hidden">
        <SegmentedControl
          label="Type"
          options={TYPE_OPTIONS}
          value={filter.type}
          onChange={(type) => onChange({ type })}
          fill
        />
        <div className="flex items-center justify-between gap-3">
          <button
            type="button"
            data-filters-trigger=""
            onClick={onOpenFilters}
            className="inline-flex h-11 cursor-pointer items-center gap-2 rounded-[0.625rem] bg-raised px-3.5 text-sm font-medium text-ink inset-ring inset-ring-rule hover:bg-white/5"
          >
            <FilterLinesIcon />
            Filters
          </button>
          <FilterMenu<CatalogSort>
            label="Sort by"
            valueLabel={SORT_LABELS[filter.sort]}
            menuLabel="Sort by"
            options={SORT_OPTIONS}
            value={filter.sort}
            onChange={(sort) => onChange({ sort })}
            variant="compact"
            align="end"
          />
        </div>
        {chips.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            {chips.map((chip) => (
              <FilterChip key={chip.key} label={chip.label} onRemove={() => onApply(chip.remove(filter))} />
            ))}
            <ClearAll onClear={() => onApply(clearExploreFilters(filter))} />
          </div>
        )}
      </div>
    </>
  );
}
