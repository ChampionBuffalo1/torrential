import type { ReactNode } from "react";
import type { Person } from "../../api";
import { initial } from "../../lib/people";
import type { Section } from "./ActivityPage";

/** A panel of the page. */
export const CARD = "rounded-xl border border-rule bg-raised";

const HEAD = "border-b border-rule px-3 py-2 text-xs font-medium whitespace-nowrap text-pencil";
/** A column heading of a table. */
export const TH = `${HEAD} text-left`;

/** A person's initial in a circle: large and green for the picked person, small and grey in a list. */
export function Avatar({ name, large = false }: { name: string; large?: boolean }) {
  const look = large ? "size-11 bg-action text-lg text-paper" : "size-6.5 bg-white/10 text-xs text-soft";
  return (
    <span aria-hidden="true" className={`grid shrink-0 place-items-center rounded-full font-semibold ${look}`}>
      {initial(name)}
    </span>
  );
}

/**
 * A person's name that shows only them, or everyone again while they are shown. From `sm` up a long name
 * ends in an ellipsis. A TV draws its focus ring through the page's `[data-tv] :focus` rule.
 */
export function PersonButton({ name, person, pick }: { name: string } & Pick<Section, "person" | "pick">) {
  const shown = person === name;
  return (
    <button
      type="button"
      aria-pressed={shown}
      title={shown ? "Show everyone" : `Show only ${name}`}
      onClick={() => pick(shown ? null : name)}
      className="inline-flex max-w-full items-center rounded-sm text-left font-medium text-ink hover:text-action sm:max-w-36 pointer-coarse:min-h-11 pointer-coarse:min-w-11"
    >
      <span className="sm:truncate">{name}</span>
    </button>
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
  /** The column that names the person, left out while one person is picked. */
  person?: boolean;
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
  picked = null,
  sort,
}: {
  /** The table's name for a screen reader. */
  label: string;
  columns: Column<Row>[];
  rows: Row[];
  keyOf: (row: Row) => string | number;
  picked?: Person | null;
  /**
   * Makes each heading a button that sorts by its column: `by` is the heading sorted by now, `down` says
   * largest first, and `press` gets the heading pressed. The caller orders `rows` to match. A phone hides the
   * headings, so its caller offers another way to sort.
   */
  sort?: { by: string; down: boolean; press: (head: string) => void };
}) {
  const shown = picked === null ? columns : columns.filter((column) => !column.person);
  return (
    <div className="sm:overflow-x-auto">
      <table aria-label={label} className="w-full border-collapse text-left text-sm tabular-nums max-sm:block">
        <thead className="max-sm:sr-only">
          <tr>
            {shown.map((column, at) => (
              <th
                key={column.head}
                scope="col"
                aria-sort={sort?.by === column.head ? (sort.down ? "descending" : "ascending") : undefined}
                className={`${HEAD} ${column.numeric ? "text-right" : "text-left"} ${at === 0 ? "sm:sticky sm:left-0 sm:bg-raised" : ""}`}
              >
                {column.label === "hidden" ? (
                  <span className="sr-only">{column.head}</span>
                ) : sort ? (
                  <>
                    <button
                      type="button"
                      onClick={() => sort.press(column.head)}
                      className="relative inline-flex items-center rounded-sm hover:text-ink max-sm:hidden pointer-coarse:min-h-11 pointer-coarse:min-w-11"
                    >
                      {column.head}
                      {sort.by === column.head && (
                        // In the cell's padding, so the arrow widens no column and moving it shifts nothing.
                        <span
                          aria-hidden="true"
                          className={`absolute text-soft ${column.numeric ? "right-full mr-0.5" : "left-full ml-0.5"}`}
                        >
                          {sort.down ? "↓" : "↑"}
                        </span>
                      )}
                    </button>
                    <span className="sm:hidden">{column.head}</span>
                  </>
                ) : (
                  column.head
                )}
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
              {shown.map((column, at) => {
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
