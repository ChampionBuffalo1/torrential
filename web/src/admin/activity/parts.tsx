import { initial } from "../../lib/people";
import type { Section } from "./ActivityPage";

/** A panel of the page. */
export const CARD = "rounded-xl border border-rule bg-raised";

/** A column heading of a section's table. */
export const TH = "border-b border-rule px-3 py-2 text-left text-xs font-medium whitespace-nowrap text-pencil";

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
 * A person's name that shows only them, or everyone again while they are shown.
 * A TV draws its focus ring through the page's `[data-tv] :focus` rule.
 */
export function PersonButton({ name, person, pick }: { name: string } & Pick<Section, "person" | "pick">) {
  const shown = person === name;
  return (
    <button
      type="button"
      aria-pressed={shown}
      title={shown ? "Show everyone" : `Show only ${name}`}
      onClick={() => pick(shown ? null : name)}
      className="rounded-sm text-left font-medium text-ink hover:text-action pointer-coarse:py-2"
    >
      {name}
    </button>
  );
}
