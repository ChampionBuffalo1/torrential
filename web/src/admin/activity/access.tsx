import type { Section } from "./ActivityPage";

/** Access: sign-ins and IPs, with Sign out for each session. The page wraps it in the `#access` anchor. */
export function Access(_props: Section) {
  return null;
}

/** The picked person's last IP in their card's `<dl>`: `<div>`s, each a `<dt>` and its `<dd>`. */
export function AccessFacts(_props: Section) {
  return null;
}

/** The picked person's card button that ends all their sessions, after a confirm dialog. */
export function SignOutEverywhere(_props: Section) {
  return null;
}
