import type { Section } from "./ActivityPage";

/** Sign-ins and IPs: each open session, the last seen first, with a Sign out for each. */
export function Access(_props: Section) {
  return null;
}

/** The picked person's last IP in their card. */
export function AccessFacts(_props: Section) {
  return null;
}

/** Ends every session of the person picked, once the admin says so. */
export function SignOutEverywhere(_props: Section) {
  return null;
}
