import { type KeyboardEvent, Fragment, useEffect, useId, useRef, useState } from "react";
import { isBack } from "../lib/tv";
import { gridTarget } from "../ui/FilterMenu";
import { sameYearRange, type YearRange, yearRangeLabel, type YearSpan, yearSpanOf, yearSpans } from "./query";

const spanKey = (span: YearSpan) => `${span.from}-${span.to}`;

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
      className={`size-4 transition-transform motion-reduce:transition-none ${expanded ? "rotate-180" : ""}`}
    >
      <path d="m6 9 6 6 6-6" />
    </svg>
  );
}

export function YearMenu({
  label,
  header,
  menuLabel,
  years,
  value,
  onChange,
  align = "start",
  className = "",
}: {
  label: string;
  header?: string;
  menuLabel?: string;
  years: readonly number[];
  value: YearRange | null;
  onChange: (value: YearRange | null) => void;
  align?: "start" | "end";
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const labelId = useId();
  const valueId = useId();
  const menuId = useId();
  const spans = yearSpans(years);
  const rows: YearSpan[][] = [];
  for (let at = 0; at < spans.length; at += 2) rows.push(spans.slice(at, at + 2));

  useEffect(() => {
    if (!open) return;
    const current = menu.current;
    if (!current) return;
    const span = expanded ? current.querySelector<HTMLElement>(`[data-year-span="${expanded}"]`) : null;
    span?.scrollIntoView({ block: "nearest" });
    const checked = current.querySelector<HTMLButtonElement>('[role="menuitemradio"][aria-checked="true"]');
    const first = current.querySelector<HTMLButtonElement>('[role="menuitemradio"]');
    const target = checked ?? span ?? first;
    target?.focus({ preventScroll: true });
    if (target && target !== span) target.scrollIntoView({ block: "nearest" });
    const away = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    addEventListener("pointerdown", away);
    return () => removeEventListener("pointerdown", away);
  }, [open]);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  };

  const toggle = () => {
    if (!open) {
      const span = yearSpanOf(spans, value);
      setExpanded(span ? spanKey(span) : null);
    }
    setOpen(!open);
  };

  const choose = (next: YearRange | null) => {
    if (!sameYearRange(next, value)) onChange(next);
    close(true);
  };

  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!open) return;
    if (isBack(event.nativeEvent)) {
      event.preventDefault();
      event.stopPropagation();
      close(true);
      return;
    }
    if (event.key === "Tab") {
      setOpen(false);
      trigger.current?.focus();
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    const year = active?.dataset.year;
    if (year !== undefined) {
      if (event.key === "ArrowLeft" || event.key === "ArrowRight" || event.key === "ArrowUp") {
        event.preventDefault();
        if (event.key === "ArrowUp") {
          const group = active?.closest<HTMLElement>("[data-year-group]")?.dataset.yearGroup;
          const span = group ? menu.current?.querySelector<HTMLButtonElement>(`[data-year-span="${group}"]`) : null;
          span?.focus();
          return;
        }
        const cells = [...(active?.parentElement?.querySelectorAll<HTMLButtonElement>("[data-year]") ?? [])];
        const at = cells.indexOf(active as HTMLButtonElement);
        const next = event.key === "ArrowLeft" ? at - 1 : at + 1;
        cells[Math.max(0, Math.min(cells.length - 1, next))]?.focus();
        return;
      }
    }
    const spansEls = [...(menu.current?.querySelectorAll<HTMLButtonElement>("[data-year-span]") ?? [])];
    if (spansEls.length === 0) return;
    const expandKey = active?.dataset.yearExpand;
    const activeSpan = expandKey
      ? spansEls.find((span) => span.dataset.yearSpan === expandKey)
      : active?.dataset.yearSpan !== undefined
        ? (active as HTMLButtonElement)
        : null;
    const at = activeSpan ? spansEls.indexOf(activeSpan) : -1;
    if (event.key === "Home") {
      event.preventDefault();
      spansEls[0]?.focus();
      return;
    }
    if (event.key === "End") {
      event.preventDefault();
      spansEls[spansEls.length - 1]?.focus();
      return;
    }
    if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    if (event.key === "ArrowRight" && at >= 0) {
      const key = spansEls[at]?.dataset.yearSpan;
      if (key && key !== expanded) {
        event.preventDefault();
        setExpanded(key);
        return;
      }
    }
    event.preventDefault();
    gridTarget(spansEls, at, event.key)?.focus();
  };

  const active = value !== null;
  const placeholder = value === null;
  const fieldLook = active
    ? "bg-action/10 text-ink inset-ring-[1.5px] inset-ring-action"
    : "bg-field text-soft inset-ring inset-ring-rule";

  return (
    <div ref={root} onKeyDown={keys} className={`relative flex flex-col gap-[0.4375rem] ${className}`}>
      <span id={labelId} className="text-[0.8125rem] font-semibold text-soft">
        {label}
      </span>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        aria-labelledby={`${labelId} ${valueId}`}
        onClick={toggle}
        className={`flex h-12 cursor-pointer items-center justify-between gap-3 rounded-[0.6875rem] pr-3 pl-4 text-left text-[0.9375rem] focus-visible:-outline-offset-2 ${fieldLook}`}
      >
        <span id={valueId} className={`truncate ${active || !placeholder ? "font-semibold text-ink" : ""}`}>
          {yearRangeLabel(value)}
        </span>
        <svg
          aria-hidden="true"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.6}
          strokeLinecap="round"
          strokeLinejoin="round"
          className="size-4 shrink-0 text-soft"
        >
          <path d="m6 9 6 6 6-6" />
        </svg>
      </button>
      {open && (
        <div
          ref={menu}
          id={menuId}
          role="menu"
          aria-label={menuLabel ?? label}
          data-overlay=""
          className={`absolute top-full z-30 mt-[0.59375rem] flex w-[22rem] animate-pop flex-col gap-1.5 rounded-[0.875rem] bg-menu p-2.5 shadow-[0_24px_48px_-12px_rgba(0,0,0,0.7)] inset-ring inset-ring-rule motion-reduce:animate-none ${
            align === "end" ? "right-0" : "left-0"
          }`}
        >
          {header && <div className="shrink-0 px-2.5 pt-1 pb-1.5 text-[0.8125rem] text-soft">{header}</div>}
          <div className="flex max-h-[22.5rem] flex-col gap-0.5 overflow-y-auto overscroll-contain">
            <button
              type="button"
              role="menuitemradio"
              aria-checked={value === null}
              tabIndex={-1}
              onClick={() => choose(null)}
              className={`flex h-11 min-w-0 cursor-pointer items-center rounded-[0.5625rem] px-2.5 text-left text-[0.90625rem] text-ink focus-visible:bg-white/5 ${
                value === null ? "bg-action/10" : "hover:bg-white/5"
              }`}
            >
              Any year
            </button>
            {rows.map((row) => {
              const expandedInRow = row.find((span) => spanKey(span) === expanded);
              const key = spanKey(row[0]!);
              return (
                <Fragment key={key}>
                  <div className="grid grid-cols-2 gap-0.5">
                    {row.map((span) => {
                      const spanId = spanKey(span);
                      const selected = sameYearRange(value, { from: span.from, to: span.to });
                      const openSpan = expanded === spanId;
                      return (
                        <div key={spanId} className="flex min-w-0 items-center gap-0.5">
                          <button
                            type="button"
                            role="menuitemradio"
                            aria-checked={selected}
                            tabIndex={-1}
                            data-year-span={spanId}
                            onClick={() => choose({ from: span.from, to: span.to })}
                            className={`flex h-11 min-w-0 flex-1 cursor-pointer items-center rounded-[0.5625rem] px-2.5 text-left text-[0.90625rem] text-ink focus-visible:bg-white/5 ${
                              selected ? "bg-action/10" : "hover:bg-white/5"
                            }`}
                          >
                            <span className="truncate">{yearRangeLabel({ from: span.from, to: span.to })}</span>
                          </button>
                          <button
                            type="button"
                            data-year-expand={spanId}
                            aria-expanded={openSpan}
                            aria-controls={openSpan ? `${menuId}-${spanId}` : undefined}
                            aria-label={`${openSpan ? "Hide" : "Show"} years in ${yearRangeLabel({
                              from: span.from,
                              to: span.to,
                            })}`}
                            tabIndex={-1}
                            onClick={() => setExpanded(openSpan ? null : spanId)}
                            className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-[0.5rem] text-soft hover:bg-white/5 hover:text-ink"
                          >
                            <ChevronIcon expanded={openSpan} />
                          </button>
                        </div>
                      );
                    })}
                  </div>
                  {expandedInRow && (
                    <div
                      id={`${menuId}-${spanKey(expandedInRow)}`}
                      role="group"
                      aria-label={`${yearRangeLabel({ from: expandedInRow.from, to: expandedInRow.to })} years`}
                      data-year-group={spanKey(expandedInRow)}
                      className="flex gap-0.5"
                    >
                      {expandedInRow.years.map((year) => {
                        const selected = sameYearRange(value, { from: year, to: year });
                        return (
                          <button
                            key={year}
                            type="button"
                            role="menuitemradio"
                            aria-checked={selected}
                            tabIndex={-1}
                            data-year={year}
                            onClick={() => choose({ from: year, to: year })}
                            className={`h-11 min-w-0 flex-1 cursor-pointer rounded-[0.5625rem] px-1 text-center text-[0.90625rem] text-ink focus-visible:bg-white/5 ${
                              selected ? "bg-action/10" : "hover:bg-white/5"
                            }`}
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
        </div>
      )}
    </div>
  );
}
