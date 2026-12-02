import { expect, test } from "bun:test";
import { signInPath } from "./api";

test("signing in comes back to the page and query that were asked for", () => {
  expect(signInPath("/title/tt0903747?season=3&sources=tt0903747:3:5")).toBe(
    "/login?next=%2Ftitle%2Ftt0903747%3Fseason%3D3%26sources%3Dtt0903747%3A3%3A5",
  );
  expect(new URL(signInPath("/watch/a%20b?file=2"), "http://x").searchParams.get("next")).toBe("/watch/a%20b?file=2");
});
