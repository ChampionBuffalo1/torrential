import { expect, test } from "bun:test";
import { beatState, type Signals } from "./beats";

const STEADY: Signals = {
  paused: false,
  ended: false,
  waiting: false,
  playing: true,
  seeking: false,
};

test("nothing goes out before the video first plays", () => {
  expect(beatState({ ...STEADY, playing: false })).toBeNull();
  expect(beatState({ paused: true, ended: false, waiting: true, playing: false, seeking: false })).toBeNull();
});

test("a video that plays steadily is playing", () => {
  expect(beatState(STEADY)).toBe("playing");
});

test("waiting for data is buffering", () => {
  expect(beatState({ ...STEADY, waiting: true })).toBe("buffering");
});

test("paused and ended are paused, even while waiting", () => {
  expect(beatState({ ...STEADY, paused: true })).toBe("paused");
  expect(beatState({ ...STEADY, ended: true })).toBe("paused");
  expect(beatState({ ...STEADY, paused: true, waiting: true })).toBe("paused");
});

test("a seek is not buffering", () => {
  expect(beatState({ ...STEADY, waiting: true, seeking: true })).toBe("playing");
  expect(beatState({ ...STEADY, seeking: true })).toBe("playing");
  expect(beatState({ ...STEADY, paused: true, seeking: true })).toBe("paused");
});
