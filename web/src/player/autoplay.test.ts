import { expect, test } from "bun:test";
import { attended, startedByItself, stillWatching, UNATTENDED_MAX } from "./autoplay";

test("The end screen asks whether anyone is still watching after episodes in a row that started by themselves", () => {
  attended();
  for (let n = 1; n < UNATTENDED_MAX; n++) startedByItself();
  expect(stillWatching()).toBe(false);
  startedByItself();
  expect(stillWatching()).toBe(true);
});

test("Any input starts the count again", () => {
  for (let n = 0; n < UNATTENDED_MAX; n++) startedByItself();
  attended();
  expect(stillWatching()).toBe(false);
});
