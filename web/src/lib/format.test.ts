import { spawnSync } from "node:child_process";
import { expect, test } from "bun:test";
import vectors from "../../../crates/core/tests/fixtures/format.json";
import { age, bytes, clock, day, dayMonth, percent, twelveHour, when } from "./format";
import { isFinished } from "./storage";

test("sizes, ages, percents and clocks read as the shared vectors say", () => {
  for (const { bytes: count, text } of vectors.size) expect([count, bytes(count)]).toEqual([count, text]);
  for (const { seconds, text } of vectors.age) expect([seconds, age(0, seconds)]).toEqual([seconds, text]);
  for (const { done, size, web } of vectors.percent)
    expect([done, size, percent(done / size)]).toEqual([done, size, web]);
  for (const { seconds, text } of vectors.clock) expect([seconds, clock(seconds)]).toEqual([seconds, text]);
});

test("a video is finished where the shared vectors say", () => {
  for (const { position, duration, finished } of vectors.finished) {
    expect([position, duration, isFinished(position, duration)]).toEqual([position, duration, finished]);
  }
});

test("an hour reads on a 12-hour clock, with its minute when given", () => {
  expect([twelveHour(0), twelveHour(12), twelveHour(21), twelveHour(25)]).toEqual(["12 am", "12 pm", "9 pm", "1 am"]);
  expect([twelveHour(9, 5), twelveHour(23, 59)]).toEqual(["9:05 am", "11:59 pm"]);
});

test("calendar dates are written in UTC in a western time zone", () => {
  const at = Date.UTC(2026, 4, 29) / 1000;
  expect(day(at)).toBe("29 May 2026");
  expect(dayMonth(at)).toBe("29 May");
  const source = new URL("./format.ts", import.meta.url).pathname;
  const program = `import { day, dayMonth } from ${JSON.stringify(source)};
const at = Date.UTC(2026, 4, 29) / 1000;
console.log([day(at), dayMonth(at), new Date(at * 1000).getHours()].join("|"));`;
  const result = spawnSync(process.execPath, ["-e", program], {
    encoding: "utf8",
    env: { ...process.env, TZ: "America/Los_Angeles" },
  });
  expect({ status: result.status, stdout: result.stdout.trim(), stderr: result.stderr }).toEqual({
    status: 0,
    stdout: "29 May 2026|29 May|17",
    stderr: "",
  });
});

test("a time reads as today, yesterday, a day this year, or a day in another year", () => {
  // Local times, so the test reads the same in any time zone.
  const at = (...parts: [number, number, number, number?, number?]) =>
    new Date(parts[0], parts[1], parts[2], parts[3] ?? 0, parts[4] ?? 0).getTime() / 1000;
  const now = at(2026, 11, 9, 21, 30);
  expect(when(at(2026, 11, 9, 20, 14), now)).toBe("Today, 8:14 pm");
  expect(when(at(2026, 11, 9, 0, 5), now)).toBe("Today, 12:05 am");
  expect(when(at(2026, 11, 8, 22, 31), now)).toBe("Yesterday, 10:31 pm");
  expect(when(at(2026, 11, 8, 12, 0), now)).toBe("Yesterday, 12:00 pm");
  expect(when(at(2026, 11, 7, 23, 59), now)).toBe("Dec 7");
  expect(when(at(2026, 0, 2, 9, 0), now)).toBe("Jan 2");
  expect(when(at(2025, 11, 5, 9, 0), now)).toBe("Dec 5, 2025");
});
