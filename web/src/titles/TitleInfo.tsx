import type { ReactNode } from "react";

export interface TitleInfoItem {
  label: string;
  value: ReactNode;
  wide?: boolean;
  numeric?: boolean;
}

function blank(value: ReactNode): boolean {
  return value === null || value === undefined || value === "" || value === false;
}

export function hasInfo(items: TitleInfoItem[]): boolean {
  return items.some((item) => !blank(item.value));
}

export function TitleInfo({ items, columns }: { items: TitleInfoItem[]; columns: "fill" | "two" }) {
  const shown = items.filter((item) => !blank(item.value));
  if (shown.length === 0) return null;
  const wideSpan = columns === "fill" ? "sm:col-span-2" : "col-span-2";
  return (
    <dl
      className={
        columns === "fill"
          ? "grid grid-cols-[repeat(auto-fill,minmax(12.5rem,1fr))] gap-x-8 gap-y-[22px] text-sm leading-[1.45]"
          : "grid grid-cols-2 gap-4 text-sm leading-[1.45]"
      }
    >
      {shown.map((item) => (
        <div key={item.label} className={`flex flex-col gap-1 ${item.wide ? wideSpan : ""}`}>
          <dt className="text-[13px] text-pencil">{item.label}</dt>
          <dd className={`text-sm leading-[1.45] text-ink ${item.numeric ? "tabular-nums" : ""}`}>{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}
