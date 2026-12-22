import type { ReactNode } from "react";
import { initial, personColor } from "../lib/people";

const HEAD = "pt-1.5 pr-4 pb-2 text-xs font-medium whitespace-nowrap text-pencil last:pr-0";

/** A person's initial in a circle of their colour, by their `place` in the order people were added. */
export function Avatar({ name, place }: { name: string; place: number }) {
  return (
    <span
      aria-hidden="true"
      style={{ backgroundColor: personColor(place) }}
      className="grid size-8 shrink-0 place-items-center rounded-full text-[13px] font-semibold text-paper"
    >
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
  "border-t border-white/[0.07] py-2.5 pr-4 whitespace-nowrap last:pr-0 max-md:border-0 max-md:p-0 max-md:whitespace-normal max-md:wrap-anywhere";
const LABEL = "max-md:before:mr-1.5 max-md:before:text-pencil max-md:before:content-[attr(data-label)]";

/**
 * A table from `md` up, scrolling sideways when it must. On a phone each row stacks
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
    <div className="md:overflow-x-auto">
      <table aria-label={label} className="w-full border-collapse text-left text-sm tabular-nums max-md:block">
        <thead className="max-md:sr-only">
          <tr>
            {columns.map((column, at) => (
              <th
                key={column.head}
                scope="col"
                className={`${HEAD} ${column.numeric ? "text-right" : "text-left"} ${at === 0 ? "md:sticky md:left-0 md:bg-paper" : ""}`}
              >
                {column.label === "hidden" ? <span className="sr-only">{column.head}</span> : column.head}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="max-md:block">
          {rows.map((row) => (
            <tr
              key={keyOf(row)}
              className="max-md:flex max-md:flex-wrap max-md:items-baseline max-md:gap-x-4 max-md:gap-y-1 max-md:border-t max-md:border-white/[0.07] max-md:py-3.5 max-md:first:border-t-0"
            >
              {columns.map((column, at) => {
                const value = column.cell(row);
                const cell = `${CELL} ${column.wrap ? "md:whitespace-normal md:wrap-anywhere" : ""}`;
                if (at === 0) {
                  return (
                    <th
                      key={column.head}
                      scope="row"
                      className={`${cell} text-left font-normal max-md:basis-full md:sticky md:left-0 md:bg-paper`}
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
                    className={`${cell} ${labelled ? LABEL : ""} ${column.label === "hidden" ? "max-md:basis-full" : ""} ${column.numeric ? "md:text-right" : ""} ${value === null ? "max-md:hidden" : ""}`}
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
