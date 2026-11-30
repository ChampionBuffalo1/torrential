import type { Change } from "../api";
import { count } from "../lib/format";

/** What removing `name` could not delete, in a sentence, or null when everything went. */
export function stayed(name: string, change: Change): string | null {
  const kept = change.kept ?? [];
  const why = kept[0]?.reason;
  return why ? `${count(kept.length, "file")} of ${name} stayed, for ${why}.` : null;
}
