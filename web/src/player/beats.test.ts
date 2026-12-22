import { afterEach, expect, test } from "bun:test";
import { beatState, watchBeats, type Signals } from "./beats";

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

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

test("closing after the source has gone keeps the last place", () => {
  const sent: { state: string; position: number }[] = [];
  globalThis.fetch = ((_: unknown, init: RequestInit) => {
    sent.push(JSON.parse(String(init.body)));
    return Promise.resolve(Response.json({}));
  }) as unknown as typeof fetch;
  Object.assign(globalThis, { HTMLMediaElement: { HAVE_FUTURE_DATA: 3 } });
  const video = Object.assign(new EventTarget(), {
    paused: false,
    ended: false,
    seeking: false,
    readyState: 4,
    currentTime: 2941,
  });
  const stop = watchBeats(video as unknown as HTMLVideoElement, {
    video: "tt12042730",
    tab: "a1",
    position: () => 2941,
    duration: () => 9382,
  });
  video.dispatchEvent(new Event("playing"));
  video.currentTime = 0;
  stop();
  expect(sent.map(({ state, position }) => [state, position])).toEqual([
    ["playing", 2941],
    ["closed", 2941],
  ]);
});
