/** The end screen stops counting down after this many episodes in a row that started by themselves. */
export const UNATTENDED_MAX = 3;

/** Episodes in a row that started by themselves, with no key, click or seek since. */
let unattended = 0;

/** An end screen's countdown ran out and played the next episode. */
export function startedByItself(): void {
  unattended += 1;
}

/** A key, a click or a tap: someone is there. */
export function attended(): void {
  unattended = 0;
}

/** Whether to ask "Still watching?" in place of counting down. */
export function stillWatching(): boolean {
  return unattended >= UNATTENDED_MAX;
}
