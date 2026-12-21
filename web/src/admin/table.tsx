import type { ReactNode } from "react";
import { initial } from "../lib/people";

/** A panel of the page. */
export const CARD = "rounded-xl border border-rule bg-raised";

const HEAD = "border-b border-rule px-3 py-2 text-xs font-medium whitespace-nowrap text-pencil";

/** A person's initial in a circle: large and green for the picked person, small and grey in a list. */
export function Avatar({ name, large = false }: { name: string; large?: boolean }) {
  const look = large ? "size-11 bg-action text-lg text-paper" : "size-6.5 bg-white/10 text-xs text-soft";
  return (
    <span aria-hidden="true" className={`grid shrink-0 place-items-center rounded-full font-semibold ${look}`}>
      {initial(name)}
    </span>
  );
}

export type Column<Row> = {
  head: string;
  /** The row's value, or null for none: a dash in the table, left out on a phone. */
  cell: (row: Row) => ReactNode;
  /**
   * How a phone shows the column: its heading as a label before the value (the default), the value
   * alone where it explains itself, or for a column of buttons, its heading hidden everywhere.
   */
  label?: "shown" | "bare" | "hidden";
  /** Figures, lined up on the right. */
  numeric?: boolean;
  /** Long text, such as a release name, that may break anywhere so the table fits its card. */
  wrap?: boolean;
};

const CELL =
  "border-t border-white/6 px-3 py-2.5 whitespace-nowrap max-sm:border-0 max-sm:p-0 max-sm:whitespace-normal max-sm:wrap-anywhere";
const LABEL = "max-sm:before:mr-1.5 max-sm:before:text-pencil max-sm:before:content-[attr(data-label)]";

/**
 * A table from `sm` up, scrolling sideways inside its card when it must. On a phone each row stacks
 * instead: its first column as a title, then each value after its heading, so nothing scrolls sideways.
 */
export function Table<Row>({
  label,
  columns,
  rows,
  keyOf,
}: {
  /** The table's name for a screen reader. */
  label: string;
  columns: Column<Row>[];
  rows: Row[];
  keyOf: (row: Row) => string | number;
}) {
  return (
    <div className="sm:overflow-x-auto">
      <table aria-label={label} className="w-full border-collapse text-left text-sm tabular-nums max-sm:block">
        <thead className="max-sm:sr-only">
          <tr>
            {columns.map((column, at) => (
              <th
                key={column.head}
                scope="col"
                className={`${HEAD} ${column.numeric ? "text-right" : "text-left"} ${at === 0 ? "sm:sticky sm:left-0 sm:bg-raised" : ""}`}
              >
                {column.label === "hidden" ? <span className="sr-only">{column.head}</span> : column.head}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="max-sm:block">
          {rows.map((row) => (
            <tr
              key={keyOf(row)}
              className="max-sm:flex max-sm:flex-wrap max-sm:items-baseline max-sm:gap-x-4 max-sm:gap-y-1 max-sm:border-t max-sm:border-white/6 max-sm:px-4 max-sm:py-3 max-sm:first:border-t-0"
            >
              {columns.map((column, at) => {
                const value = column.cell(row);
                const cell = `${CELL} ${column.wrap ? "sm:whitespace-normal sm:wrap-anywhere" : ""}`;
                if (at === 0) {
                  return (
                    <th
                      key={column.head}
                      scope="row"
                      className={`${cell} text-left font-normal max-sm:basis-full sm:sticky sm:left-0 sm:bg-raised`}
                    >
                      {value}
                    </th>
                  );
                }
                const labelled = (column.label ?? "shown") === "shown";
                return (
                  <td
                    key={column.head}
                    data-label={labelled ? column.head : undefined}
                    className={`${cell} ${labelled ? LABEL : ""} ${column.label === "hidden" ? "max-sm:ml-auto" : ""} ${column.numeric ? "sm:text-right" : ""} ${value === null ? "max-sm:hidden" : ""}`}
                  >
                    {value ?? "—"}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
