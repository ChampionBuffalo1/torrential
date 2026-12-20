import { expect, test } from "bun:test";
import { railMetrics } from "./useRail";

test("a rail overflows only when it is more than 2 px wider than its viewport", () => {
  expect(railMetrics(0, 500, 500)).toEqual({ over: false, atStart: true, atEnd: true });
  expect(railMetrics(0, 500, 502).over).toBe(false);
  expect(railMetrics(0, 500, 503)).toEqual({ over: true, atStart: true, atEnd: false });
});

test("the start and end flags allow a 2 px tolerance", () => {
  expect(railMetrics(2, 500, 1000).atStart).toBe(true);
  expect(railMetrics(2.5, 500, 1000).atStart).toBe(false);
  expect(railMetrics(498, 500, 1000)).toEqual({ over: true, atStart: false, atEnd: true });
  expect(railMetrics(497.5, 500, 1000).atEnd).toBe(false);
});
