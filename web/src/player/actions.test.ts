import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import { GATHER_MS, PlayerActions } from "./actions";
import { Scrub } from "./context";
import { FeedbackStore } from "./feedback";

let element: { currentTime: number; paused: boolean };
let seeks: number[];
let scrub: Scrub;
let actions: PlayerActions;

beforeEach(() => {
  jest.useFakeTimers();
  seeks = [];
  let time = 100;
  element = {
    paused: true,
    get currentTime() {
      return time;
    },
    set currentTime(value: number) {
      time = value;
      seeks.push(value);
    },
  };
  scrub = new Scrub();
  const timeline = { duration: 1000, fps: 25, chapters: [] };
  actions = new PlayerActions(element as HTMLVideoElement, new FeedbackStore(), scrub, () => timeline);
});

afterEach(() => {
  jest.useRealTimers();
});

test("a lone seek goes at once", () => {
  actions.seekTo(300);
  expect(seeks).toEqual([300]);
  jest.advanceTimersByTime(GATHER_MS);
  expect(seeks).toEqual([300]);
});

test("a held skip key seeks once more, where it stops, and the bar shows the way there", () => {
  for (let i = 0; i < 30; i++) {
    actions.seekBy(5);
    jest.advanceTimersByTime(33);
  }
  expect(seeks).toEqual([105]);
  expect(scrub.value).toBe(250);
  jest.advanceTimersByTime(GATHER_MS);
  expect(seeks).toEqual([105, 250]);
  expect(scrub.value).toBeNull();
});

test("clicks along the bar further apart than the gathering each seek", () => {
  for (const at of [200, 300, 400]) {
    actions.seekTo(at);
    jest.advanceTimersByTime(GATHER_MS + 1);
  }
  expect(seeks).toEqual([200, 300, 400]);
});

test("stepping a frame makes a gathered seek first, then steps from there", () => {
  actions.seekTo(200);
  actions.seekTo(300);
  actions.step(1);
  expect(seeks).toEqual([200, 300, 300.04]);
});
