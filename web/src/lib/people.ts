import type { Role } from "../api";

/** How a role reads on a page. */
export const ROLES: Record<Role, string> = { admin: "Admin", viewer: "Viewer" };

/** Each person's colour comes from their place in the order people were added, and wraps after four. */
export function personColor(place: number): string {
  return `var(--color-person-${(place % 4) + 1})`;
}

export function initial(name: string): string {
  return [...name][0]?.toUpperCase() ?? "";
}

/** 32 letters and digits, with none that reads as another. */
const READABLE = "abcdefghijkmnpqrstuvwxyz23456789";

/** A password an admin hands over, such as `k7dq-m2xa-p9fe`, which the person replaces at their first sign-in. */
export function temporaryPassword(): string {
  const letters = [...crypto.getRandomValues(new Uint8Array(12))].map((byte) => READABLE[byte % 32]);
  return [0, 4, 8].map((at) => letters.slice(at, at + 4).join("")).join("-");
}
