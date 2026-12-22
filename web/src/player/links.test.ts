import { expect, test } from "bun:test";
import { linkTarget, playerKey, rememberLink } from "./links";

test("the download ID keeps the original link as its player key", () => {
  const ref = "download-id";
  const target = "magnet:?xt=urn:btih:example";
  const key = playerKey(target, 3);
  rememberLink(ref, target);
  expect(linkTarget(ref)).toBe(target);
  expect(playerKey(ref, 3)).toBe(key);
});
