import { expect, test } from "bun:test";
import { amount, gridStep, unitFor } from "./chart";

test("gridlines fall every 10 hours, or at a round step that draws 3 to 5 of them", () => {
  expect(gridStep(32)).toBe(10);
  expect(gridStep(48)).toBe(10);
  expect(gridStep(8)).toBe(2);
  expect(gridStep(0.4)).toBe(0.1);
  for (const tallest of [0.07, 0.4, 3, 8, 12, 55, 130, 900, 4000]) {
    const lines = Math.ceil(tallest / gridStep(tallest));
    expect(lines).toBeGreaterThanOrEqual(3);
    expect(lines).toBeLessThanOrEqual(5);
  }
});

test("a page reads in the largest unit that leaves no figure under one", () => {
  const minutes = unitFor([96, 0.05, 0]);
  expect([minutes.name, amount(96, minutes), amount(0.05, minutes), amount(0.004, minutes)]).toEqual([
    "Minutes",
    "5,760 min",
    "3 min",
    "<1 min",
  ]);
  expect(amount(1.25, unitFor([1.25, 30]))).toBe("1.3 h");
  expect(amount(36, unitFor([36, 48]))).toBe("1.5 d");
  expect(unitFor([0, 0]).name).toBe("Hours");
});
