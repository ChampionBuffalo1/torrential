import { type KeyboardEvent, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { isBack } from "../lib/tv";

export interface FilterMenuOption<T extends string = string> {
  value: T;
  label: string;
}

export interface FilterMenuGroup<T extends string = string> {
  /** The small muted heading above this group of choices. */
  label: string;
  options: readonly FilterMenuOption<T>[];
}

export interface FilterMenuProps<T extends string = string> {
  /** The visible label above the field, or inline before the value in the compact variant. */
  label: string;
  valueLabel: string;
  /** The field has a non-default filter set, so its selected look shows. */
  active?: boolean;
  /** Names the menu for screen readers; the label by default. */
  menuLabel?: string;
  /** A line at the top of the menu, such as `All Cinemeta genres`. */
  header?: string;
  options: readonly FilterMenuOption<T>[];
  /** Labelled sections of choices shown below `options`, such as decade groups. */
  groups?: readonly FilterMenuGroup<T>[];
  value: T;
  onChange: (value: T) => void;
  /** Number of columns in the menu's choice grid. */
  columns?: 1 | 3 | 4;
  /** Hide the radio circle, as in a compact grid picker. */
  marker?: "radio" | "none";
  /** Width of the menu, such as `w-[32.5rem]`. */
  widthClass?: string;
  /** Which edge of the trigger the menu lines up with. */
  align?: "start" | "end";
  /** `compact` is the phone's inline `Sort by Popular` button with no label above it. */
  variant?: "field" | "compact";
  /** The value is the unfiltered placeholder (`Any genre`), shown in soft text. */
  placeholder?: boolean;
  className?: string;
  triggerClassName?: string;
}

function gridTarget(items: HTMLButtonElement[], at: number, key: string): HTMLButtonElement | undefined {
  const current = items[at];
  if (!current) return key === "ArrowUp" || key === "ArrowLeft" ? items[items.length - 1] : items[0];
  const from = current.getBoundingClientRect();
  const fromX = from.left + from.width / 2;
  const fromY = from.top + from.height / 2;
  if (key === "ArrowLeft" || key === "ArrowRight") {
    let best: HTMLButtonElement | undefined;
    let bestSecondary = Infinity;
    for (const candidate of items) {
      if (candidate === current) continue;
      const rect = candidate.getBoundingClientRect();
      const dx = rect.left + rect.width / 2 - fromX;
      const dy = rect.top + rect.height / 2 - fromY;
      if (Math.abs(dy) > from.height / 2) continue;
      const delta = key === "ArrowRight" ? dx : -dx;
      if (delta > 0 && delta < bestSecondary) {
        best = candidate;
        bestSecondary = delta;
      }
    }
    return best;
  }
  const rows = items
    .filter((item) => item !== current)
    .map((item) => ({ item, rect: item.getBoundingClientRect() }))
    .map((entry) => {
      const dy = entry.rect.top + entry.rect.height / 2 - fromY;
      return { ...entry, delta: key === "ArrowDown" ? dy : -dy };
    })
    .filter((entry) => entry.delta > 0);
  if (rows.length === 0) return undefined;
  const nearest = Math.min(...rows.map((entry) => entry.delta));
  const nextRow = rows.filter((entry) => Math.abs(entry.delta - nearest) < 1);
  const widest = Math.max(...nextRow.map((entry) => entry.rect.width));
  if (from.width > widest * 1.5) {
    return nextRow.sort((a, b) => a.rect.left - b.rect.left)[0]?.item;
  }
  const fullWidth = nextRow.find((entry) => entry.rect.width > from.width * 1.5);
  if (fullWidth) return fullWidth.item;
  return nextRow.sort(
    (a, b) => Math.abs(a.rect.left + a.rect.width / 2 - fromX) - Math.abs(b.rect.left + b.rect.width / 2 - fromX),
  )[0]?.item;
}

function placeMenu(menu: HTMLDivElement, root: HTMLDivElement, trigger: HTMLButtonElement, vw: number, vh: number) {
  menu.style.left = "";
  menu.style.right = "";
  menu.style.top = "";
  menu.style.maxWidth = "";
  menu.style.maxHeight = "";
  menu.style.marginTop = "";

  const gutter = vw >= 640 ? 24 : 16;
  let box = menu.getBoundingClientRect();
  const maxWidth = vw - gutter * 2;
  if (box.width > maxWidth) {
    menu.style.maxWidth = `${maxWidth}px`;
    box = menu.getBoundingClientRect();
  }
  const rootBox = root.getBoundingClientRect();
  const triggerBox = trigger.getBoundingClientRect();
  if (box.left < -0.5 || box.right > vw + 0.5) {
    let left = rootBox.right - box.width;
    if (left < gutter) left = gutter;
    else if (left + box.width > vw - gutter) left = vw - gutter - box.width;
    menu.style.left = `${left - rootBox.left}px`;
    menu.style.right = "auto";
  }
  if (box.top >= -0.5 && box.bottom <= vh + 0.5) return;

  const gap = parseFloat(getComputedStyle(menu).marginTop) || 0;
  const spaceBelow = vh - gutter - (triggerBox.bottom + gap);
  const spaceAbove = triggerBox.top - gap - gutter;
  let maxHeight = box.height;
  let top: number;
  if (spaceBelow < box.height && spaceAbove > spaceBelow) {
    maxHeight = Math.min(box.height, Math.max(0, spaceAbove));
    top = triggerBox.top - gap - maxHeight;
  } else {
    maxHeight = Math.min(box.height, Math.max(0, spaceBelow));
    top = triggerBox.bottom + gap;
  }
  menu.style.marginTop = "0px";
  menu.style.top = `${top - rootBox.top}px`;
  menu.style.maxHeight = `${maxHeight}px`;
}

/** An anchored radio menu: a button showing the value, and a list of mutually exclusive choices. */
export function FilterMenu<T extends string>({
  label,
  valueLabel,
  active = false,
  menuLabel,
  header,
  options,
  groups,
  value,
  onChange,
  columns = 1,
  marker = "radio",
  widthClass,
  align = "start",
  variant = "field",
  placeholder = false,
  className = "",
  triggerClassName = "",
}: FilterMenuProps<T>) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const viewport = useRef({ width: 0, height: 0 });
  const labelId = useId();
  const valueId = useId();
  const menuId = useId();
  const compact = variant === "compact";

  useLayoutEffect(() => {
    if (!open) return;
    const current = menu.current;
    const rootNode = root.current;
    const triggerNode = trigger.current;
    if (!current || !rootNode || !triggerNode) return;
    const place = (width?: number, height?: number) => {
      if (width !== undefined && height !== undefined) viewport.current = { width, height };
      placeMenu(
        current,
        rootNode,
        triggerNode,
        viewport.current.width || document.documentElement.clientWidth,
        viewport.current.height || window.innerHeight,
      );
    };
    place();
    const resized = () => place(document.documentElement.clientWidth, window.innerHeight);
    addEventListener("resize", resized);
    return () => removeEventListener("resize", resized);
  }, [open, align]);

  useEffect(() => {
    if (!open) return;
    const current = menu.current;
    if (!current) return;
    const checked = current.querySelector<HTMLButtonElement>('[role="menuitemradio"][aria-checked="true"]');
    const first = current.querySelector<HTMLButtonElement>('[role="menuitemradio"]');
    const chosen = checked ?? first;
    if (chosen) {
      chosen.focus({ preventScroll: true });
      chosen.scrollIntoView({ block: "nearest" });
    }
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

  const choose = (next: T) => {
    if (next !== value) onChange(next);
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
    const gridKeys =
      columns > 1
        ? ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"]
        : ["ArrowDown", "ArrowUp", "Home", "End"];
    if (!gridKeys.includes(event.key)) return;
    const items = [...(menu.current?.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]') ?? [])];
    if (items.length === 0) return;
    event.preventDefault();
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    let target: HTMLButtonElement | undefined;
    if (event.key === "Home") target = items[0];
    else if (event.key === "End") target = items[items.length - 1];
    else if (columns > 1) target = gridTarget(items, at, event.key);
    else {
      let next = 0;
      if (event.key === "ArrowDown") next = at < 0 ? 0 : (at + 1) % items.length;
      else next = at < 0 ? items.length - 1 : (at - 1 + items.length) % items.length;
      target = items[next];
    }
    target?.focus();
  };

  const wide = columns !== 1;
  const grouped = Boolean(groups?.length);
  const grid = wide
    ? columns === 3
      ? "grid grid-cols-3 gap-0.5"
      : "grid grid-cols-4 gap-0.5"
    : "flex flex-col gap-0.5";
  const fieldLook = active
    ? "bg-action/10 text-ink inset-ring-[1.5px] inset-ring-action"
    : "bg-field text-soft inset-ring inset-ring-rule";
  const triggerLook = compact
    ? "flex h-11 cursor-pointer items-center gap-2 rounded-[0.625rem] bg-raised pr-3 pl-3.5 text-sm text-soft inset-ring inset-ring-rule hover:bg-white/5"
    : `flex h-12 cursor-pointer items-center justify-between gap-3 rounded-[0.6875rem] pr-3 pl-4 text-left text-[0.9375rem] focus-visible:-outline-offset-2 ${fieldLook}`;

  const optionButton = (option: FilterMenuOption<T>, centered: boolean) => {
    const selected = option.value === value;
    return (
      <button
        key={option.value}
        type="button"
        role="menuitemradio"
        aria-checked={selected}
        tabIndex={-1}
        onClick={() => choose(option.value)}
        className={`flex ${columns === 3 ? "h-10 pointer-coarse:h-11" : "h-11"} min-w-0 cursor-pointer items-center rounded-[0.5625rem] text-[0.90625rem] text-ink focus-visible:bg-white/5 ${
          wide ? "px-2.5" : "px-3"
        } ${centered ? "justify-center text-center" : `text-left ${marker === "radio" ? "gap-3" : ""}`} ${
          selected ? "bg-action/10" : "hover:bg-white/5"
        }`}
      >
        {marker === "radio" && (
          <span
            aria-hidden="true"
            className={`size-[1.125rem] shrink-0 rounded-full border ${
              selected ? "border-[0.28125rem] border-action" : "border-[0.09375rem] border-soft"
            }`}
          />
        )}
        <span className="truncate">{option.label}</span>
      </button>
    );
  };

  return (
    <div ref={root} onKeyDown={keys} className={`relative flex flex-col gap-[0.4375rem] ${className}`}>
      {!compact && (
        <span id={labelId} className="text-[0.8125rem] font-semibold text-soft">
          {label}
        </span>
      )}
      <button
        ref={trigger}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        aria-labelledby={compact ? undefined : `${labelId} ${valueId}`}
        onClick={() => {
          if (!open) viewport.current = { width: document.documentElement.clientWidth, height: window.innerHeight };
          setOpen(!open);
        }}
        className={`${triggerLook} ${triggerClassName}`}
      >
        {compact ? (
          <>
            <span>{label}</span>
            <b id={valueId} className="font-semibold text-ink">
              {valueLabel}
            </b>
          </>
        ) : (
          <span id={valueId} className={`truncate ${active || !placeholder ? "font-semibold text-ink" : ""}`}>
            {valueLabel}
          </span>
        )}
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
          className={`absolute top-full z-30 mt-[0.59375rem] flex animate-pop flex-col rounded-[0.875rem] bg-menu shadow-[0_24px_48px_-12px_rgba(0,0,0,0.7)] inset-ring inset-ring-rule motion-reduce:animate-none ${
            wide ? "gap-1.5 p-2.5" : "gap-0.5 p-2"
          } ${align === "end" ? "right-0" : "left-0"} ${widthClass ?? (wide ? "w-[32.5rem]" : "w-[14.375rem]")}`}
        >
          {header && (
            <div className={`shrink-0 text-[0.8125rem] text-soft ${wide ? "px-2.5 pt-1 pb-1.5" : "px-3 pt-1.5 pb-2"}`}>
              {header}
            </div>
          )}
          <div
            className={`max-h-[22.5rem] min-h-0 overflow-y-auto overscroll-contain ${grouped ? "flex flex-col gap-2" : grid}`}
          >
            {grouped ? (
              <>
                {options.length > 0 && (
                  <div className="flex flex-col gap-0.5">{options.map((option) => optionButton(option, false))}</div>
                )}
                {groups?.map((group) => (
                  <div key={group.label} role="group" aria-label={group.label} className="flex flex-col gap-0.5">
                    <div className="px-2.5 pt-1 pb-0.5 text-[0.75rem] font-semibold text-soft">{group.label}</div>
                    <div className={grid}>
                      {group.options.map((option) => optionButton(option, wide && marker === "none"))}
                    </div>
                  </div>
                ))}
              </>
            ) : (
              options.map((option) => optionButton(option, wide && marker === "none"))
            )}
          </div>
        </div>
      )}
    </div>
  );
}
