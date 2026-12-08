import { expect, test } from "bun:test";
import { duration } from "./duration";

test("by default each figure steps up from minutes to hours to days, without a zero part", () => {
  expect(duration(0, "auto")).toBe("0 m");
  expect(duration(0.001, "auto")).toBe("<1 m");
  expect(duration(0.75, "auto")).toBe("45 m");
  expect(duration(59.4 / 60, "auto")).toBe("59 m");
  expect(duration(59.6 / 60, "auto")).toBe("1 h");
  expect(duration(1.5, "auto")).toBe("1 h 30 m");
  expect(duration(3, "auto")).toBe("3 h");
  expect(duration(23.99, "auto")).toBe("23 h 59 m");
  expect(duration(24, "auto")).toBe("1 d");
  expect(duration(58, "auto")).toBe("2 d 10 h");
  expect(duration(48, "auto")).toBe("2 d");
  expect(duration(48.2, "auto")).toBe("2 d");
});

test("minutes show every figure in whole minutes", () => {
  expect(duration(0, "m")).toBe("0 m");
  expect(duration(0.001, "m")).toBe("<1 m");
  expect(duration(0.75, "m")).toBe("45 m");
  expect(duration(20.5667, "m")).toBe("1,234 m");
});

test("hours show a tenth under 10, and whole hours from there", () => {
  expect(duration(0, "h")).toBe("0 h");
  expect(duration(0.01, "h")).toBe("<0.1 h");
  expect(duration(1.5, "h")).toBe("1.5 h");
  expect(duration(3, "h")).toBe("3 h");
  expect(duration(12.4, "h")).toBe("12 h");
  expect(duration(1234, "h")).toBe("1,234 h");
});
