import type { ReactNode } from "react";
import type { ApiError } from "../../api";
import { Link, titlePath } from "../../router";
import { ACTIONS, actionFailed, loadFailed, plays as playCount, STATE_FILTER_LABEL, stateTab, TITLES } from "./words";
import { type PlayKind } from "./ranges";

/** A section heading, with its "See more" link or toggle when it has one. */
export function SectionHeading({
  id,
  title,
  more,
  children,
  className = "",
}: {
  id: string;
  title: string;
  /** "See more": a link to another page, or a button that opens more in place. */
  more?:
    | { kind: "link"; href: string; label: string }
    | { kind: "toggle"; expanded: boolean; label: string; onToggle: () => void };
  /** Controls beside the heading, such as a range picker. */
  children?: ReactNode;
  className?: string;
}) {
  const control =
    "inline-flex min-h-8 items-center gap-[5px] text-[13px] font-medium whitespace-nowrap text-action hover:text-ink pointer-coarse:min-h-11 max-sm:order-2";
  const chevron = (path: string, rotated: boolean) => (
    <svg
      aria-hidden="true"
      width="12"
      height="12"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={`size-3 shrink-0 ${rotated ? "rotate-180" : ""}`}
    >
      <path d={path} />
    </svg>
  );
  return (
    <div className={`flex min-h-9 flex-wrap items-center justify-between gap-x-4 gap-y-1 ${className}`}>
      <h2 id={id} className="m-0 text-lg leading-[1.4] font-semibold text-ink">
        {title}
      </h2>
      {(children || more) && (
        <div className="flex flex-wrap items-center gap-4 max-sm:contents">
          {children}
          {more &&
            (more.kind === "link" ? (
              <Link href={more.href} aria-label={more.label} className={control}>
                <span>{ACTIONS.seeMore}</span>
                {chevron("M6 3.5 10.5 8 6 12.5", false)}
              </Link>
            ) : (
              <button
                type="button"
                aria-expanded={more.expanded}
                aria-label={more.label}
                onClick={more.onToggle}
                className={control}
              >
                <span>{more.expanded ? ACTIONS.seeLess : ACTIONS.seeMore}</span>
                {chevron("M3.5 6 8 10.5 12.5 6", more.expanded)}
              </button>
            ))}
        </div>
      )}
    </div>
  );
}

/** The range picker used by Watching and What was played. */
export function RangeControl<T extends string>({
  label,
  value,
  options,
  onChange,
  className = "",
}: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
  className?: string;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className={`flex gap-0.5 rounded-[10px] bg-raised p-[3px] shadow-[inset_0_0_0_1px_var(--color-rule)] max-sm:order-3 max-sm:w-full max-sm:box-border ${className}`}
    >
      {options.map((option) => {
        const pressed = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            aria-pressed={pressed}
            onClick={() => onChange(option.value)}
            className={`min-h-[30px] rounded-[7px] px-3 text-[13px] font-medium whitespace-nowrap ${
              pressed ? "bg-white/10 text-ink" : "text-soft hover:bg-white/10 hover:text-ink"
            } max-sm:flex-1 max-sm:min-h-[38px] max-sm:px-0`}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

/** The search field on the three long lists. The caller decides when to ask. */
export function SearchBox({
  label,
  placeholder,
  value,
  onChange,
  compact = false,
  className = "",
}: {
  label: string;
  placeholder: string;
  value: string;
  onChange: (value: string) => void;
  /** The shorter 32 px field with 10 px padding that `/admin/played` uses. */
  compact?: boolean;
  className?: string;
}) {
  return (
    <input
      type="search"
      aria-label={label}
      placeholder={placeholder}
      value={value}
      onChange={(event) => onChange(event.target.value)}
      className={`min-h-[34px] min-w-0 rounded-lg border-0 bg-field text-[13px] text-ink inset-ring inset-ring-white/12 placeholder:text-pencil max-sm:min-h-11 max-sm:rounded-[10px] max-sm:text-base ${
        compact ? "px-[10px] sm:min-h-[32px]" : "px-3"
      } ${className}`}
    />
  );
}

/** All / Buffering / Paused on the Playing now list. Zero-count states are left out. */
export function StateFilter({
  value,
  counts,
  onChange,
}: {
  value: PlayKind;
  counts: Record<PlayKind, number>;
  onChange: (kind: PlayKind) => void;
}) {
  const kinds: PlayKind[] = (["all", "buffering", "paused"] as PlayKind[]).filter(
    (kind) => kind === "all" || counts[kind] > 0,
  );
  return (
    <div
      role="group"
      aria-label={STATE_FILTER_LABEL}
      className="flex flex-wrap gap-1.5 max-sm:no-scrollbar max-sm:-mx-4 max-sm:flex-nowrap max-sm:overflow-x-auto max-sm:px-4"
    >
      {kinds.map((kind) => {
        const pressed = value === kind;
        return (
          <button
            key={kind}
            type="button"
            aria-pressed={pressed}
            onClick={() => onChange(kind)}
            className={`shrink-0 rounded-[16px] px-3 text-[13px] font-medium whitespace-nowrap min-h-8 ${
              pressed
                ? "bg-ink text-paper"
                : "bg-transparent text-soft inset-ring inset-ring-white/15 hover:bg-white/10 hover:text-ink"
            } max-sm:min-h-9 max-sm:rounded-[18px]`}
          >
            {stateTab(kind, counts[kind])}
          </button>
        );
      })}
    </div>
  );
}

/** The link back to the overview from the three long lists. */
export function BackLink({
  href = "/admin",
  label = TITLES.analytics,
  gap = 5,
}: {
  href?: string;
  label?: string;
  /** The page design's gap between the chevron and the label: 5 px, or 6 px on Playing now. */
  gap?: 5 | 6;
}) {
  return (
    <Link
      href={href}
      className={`inline-flex min-h-8 items-center text-[13px] font-medium whitespace-nowrap text-action hover:text-ink pointer-coarse:min-h-11 ${
        gap === 6 ? "gap-1.5" : "gap-[5px]"
      }`}
    >
      <svg
        aria-hidden="true"
        width="12"
        height="12"
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        strokeWidth={2}
        strokeLinecap="round"
        strokeLinejoin="round"
        className="size-3 shrink-0"
      >
        <path d="M10 3.5 5.5 8 10 12.5" />
      </svg>
      {label}
    </Link>
  );
}

/** A day's heading in What was played, over its rows. */
export function DayHeading({ day, plays }: { day: string; plays: number }) {
  return (
    <tr className="max-sm:py-2.5 max-sm:pb-3">
      <th
        colSpan={4}
        scope="colgroup"
        className="pt-5 pb-2 text-left text-[13px] font-semibold text-ink max-sm:col-span-full max-sm:pt-2.5 max-sm:text-[15px]"
      >
        {day}
        <span className="ml-2 text-xs font-normal text-pencil">{playCount(plays)}</span>
      </th>
    </tr>
  );
}

/** A failed ask, saying what did not load or what action failed, in the engine's own words. */
export function Problem({
  problem,
  what,
  doing = false,
  className = "",
}: {
  problem: ApiError | null;
  /** What failed to load, or the action that failed when `doing` is true. */
  what: string;
  doing?: boolean;
  className?: string;
}) {
  if (!problem) return null;
  return (
    <p role="alert" className={`text-sm text-pretty text-error ${className}`}>
      {(doing ? actionFailed : loadFailed)(what, problem.message)}
      {problem.hint && <span className="text-pencil"> {problem.hint}</span>}
    </p>
  );
}

/** Links its content to the title's page. A link play or a private session has no page, so it stays plain. */
export function TitleLink({
  title,
  decorative = false,
  className = "",
  children,
}: {
  title: string | null | undefined;
  /** For artwork beside a link with the title's name: clickable, but skipped by Tab and screen readers. */
  decorative?: boolean;
  className?: string;
  children: ReactNode;
}) {
  if (!title) return <span className={className}>{children}</span>;
  return (
    <Link href={titlePath(title)} className={className} {...(decorative ? { tabIndex: -1, "aria-hidden": true } : {})}>
      {children}
    </Link>
  );
}

/** A thin progress or time bar. Decorative: the words beside it carry its value. */
export function Bar({
  fraction,
  tone = "action",
  className = "",
}: {
  fraction: number;
  tone?: "action" | "warn" | "pencil";
  className?: string;
}) {
  const filled = Math.min(1, Math.max(0, fraction));
  const fill = tone === "warn" ? "bg-warn" : tone === "pencil" ? "bg-pencil" : "bg-action";
  return (
    <span aria-hidden="true" className={`block h-[3px] rounded-[2px] bg-white/12 ${className}`}>
      <span className={`block h-full rounded-[2px] ${fill}`} style={{ width: `${filled * 100}%` }} />
    </span>
  );
}

export type TableVariant = "live" | "played" | "screens";

export type TableColumn = {
  /** The heading, or a screen-reader-only label such as the Sign out column's. */
  label: ReactNode;
  width?: string;
  align?: "left" | "right";
};

/** The classes of a row's th and td cells at each size, shared by the row components. */
export const CELL: Record<TableVariant, string> = {
  live: "border-t border-white/[0.07] py-2.5 pr-4 last:pr-0 max-sm:border-0 max-sm:p-0",
  played: "border-t border-white/[0.07] py-[9px] pr-4 last:pr-0 max-sm:border-0 max-sm:p-0",
  screens: "border-t border-white/[0.07] py-1.5 pr-4 last:pr-0 max-sm:border-0 max-sm:p-0",
};

const STACK: Record<TableVariant, string> = {
  live: `max-sm:block max-sm:min-w-0 [&_thead]:max-sm:hidden [&_tbody]:max-sm:block
    [&_tbody_tr]:max-sm:grid [&_tbody_tr]:max-sm:items-center [&_tbody_tr]:max-sm:grid-cols-[auto_1fr_auto] [&_tbody_tr]:max-sm:gap-y-[3px] [&_tbody_tr]:max-sm:py-3.5
    [&_tbody_td]:max-sm:min-w-0 [&_tbody_th]:max-sm:min-w-0`,
  played: `max-sm:block max-sm:min-w-0 [&_thead]:max-sm:hidden [&_tbody]:max-sm:block
    [&_tbody_tr:not(:has(th[colspan]))]:max-sm:grid [&_tbody_tr:not(:has(th[colspan]))]:max-sm:items-center [&_tbody_tr:not(:has(th[colspan]))]:max-sm:grid-cols-[88px_auto_1fr_auto] [&_tbody_tr:not(:has(th[colspan]))]:max-sm:gap-0 [&_tbody_tr:not(:has(th[colspan]))]:max-sm:py-3.5
    [&_tbody_tr:has(th[colspan])]:max-sm:block [&_tbody_tr:has(th[colspan])]:max-sm:py-2.5 [&_tbody_tr:has(th[colspan])]:max-sm:pb-3
    [&_tbody_th[colspan]]:max-sm:col-span-full [&_tbody_th[colspan]]:max-sm:p-0 [&_tbody_th[colspan]]:max-sm:pt-2.5 [&_tbody_th[colspan]]:max-sm:text-[15px]
    [&_tbody_td]:max-sm:min-w-0 [&_tbody_th]:max-sm:min-w-0`,
  screens: `max-sm:block max-sm:min-w-0 [&_thead]:max-sm:hidden [&_tbody]:max-sm:block
    [&_tbody_tr]:max-sm:grid [&_tbody_tr]:max-sm:items-center [&_tbody_tr]:max-sm:grid-cols-[1fr_auto] [&_tbody_tr]:max-sm:gap-x-3 [&_tbody_tr]:max-sm:gap-y-0.5 [&_tbody_tr]:max-sm:py-2.5
    [&_tbody_td]:max-sm:min-w-0 [&_tbody_th]:max-sm:min-w-0`,
};

/**
 * The table shared by the Playing now, What was played and Signed in lists. On a phone its rows
 * stack into grids; the row components place their cells with `max-sm:` grid classes.
 */
export function RowTable({
  label,
  variant,
  columns,
  children,
}: {
  label: string;
  variant: TableVariant;
  columns: TableColumn[];
  /** The body's `<tr>` elements. */
  children: ReactNode;
}) {
  return (
    <div className="no-scrollbar overflow-x-auto">
      <table
        aria-label={label}
        className={`w-full border-separate border-spacing-0 text-left tabular-nums ${STACK[variant]} [&_tbody_tr:hover_td]:bg-white/[0.025] [&_tbody_tr:hover_th]:bg-white/[0.025]`}
      >
        <thead className="max-sm:hidden">
          <tr>
            {columns.map((column, at) => (
              <th
                key={at}
                scope="col"
                style={column.width === undefined ? undefined : { width: column.width }}
                className={`pt-1.5 pr-4 pb-2 text-xs leading-[1.45] font-medium text-pencil last:pr-0 ${
                  column.align === "right" ? "text-right" : "text-left"
                }`}
              >
                {column.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="max-sm:block">{children}</tbody>
      </table>
    </div>
  );
}
