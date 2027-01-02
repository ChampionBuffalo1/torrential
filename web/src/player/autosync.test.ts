import { beforeEach, expect, test } from "bun:test";
import type { SubtitlePart, SubtitleSync, SubtitleSyncCorrection, SubtitleSyncState } from "../wire";
import { OWN, saveAutoSyncUndone, saveHandShift, savePreferences, type HandShift } from "../lib/storage";
import { Syncer, syncNote, syncSource } from "./autosync";

const kept = new Map<string, string>();
Object.assign(globalThis, {
  localStorage: {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => kept.set(key, value),
    removeItem: (key: string) => kept.delete(key),
  },
});

beforeEach(() => {
  kept.clear();
  savePreferences({ autoSync: true });
});

const hand = (shift: number, on = OWN): HandShift => ({ shift, on });
const answer = (shift: number, state: SubtitleSyncState = "synced"): SubtitleSync => ({
  state,
  parts: [{ from: 0, to: 4000, shift, speed: 1 }],
  heard_from: 0,
  heard_to: 700,
  more: false,
  drifts: false,
});
const sliding = (...steps: [from: number, to: number, shift: number][]): SubtitleSync => ({
  ...answer(0),
  parts: steps.map(([from, to, shift]) => ({ from, to, shift, speed: 1 })),
  drifts: true,
});

test("A first timing always says Synced, however small the move", () => {
  expect(
    syncNote({
      before: null,
      now: hand(0, { shift: 0.2, speed: 1 }),
      at: 100,
      first: true,
      jumped: false,
      state: "synced" as const,
      drifts: false,
    }),
  ).toEqual({ title: "Subtitles synced", detail: null });
});

test("A later timing change needs 1 s to speak, and says how the lines now stand", () => {
  const base = { at: 100, first: false, jumped: false, state: "synced" as const, drifts: false };
  expect(syncNote({ ...base, before: hand(0), now: hand(0.5) })).toBeNull();
  expect(syncNote({ ...base, before: hand(0), now: hand(2.1) })).toEqual({
    title: "Subtitles synced",
    detail: "Now 2.1 s later",
  });
  expect(syncNote({ ...base, before: hand(0), now: hand(-2.1) })).toEqual({
    title: "Subtitles synced",
    detail: "Now 2.1 s earlier",
  });
  expect(syncNote({ ...base, before: hand(-2), now: hand(0) })).toEqual({
    title: "Subtitles synced",
    detail: "Now as written",
  });
});

test("A later change on a seek says nothing", () => {
  expect(
    syncNote({
      before: hand(0),
      now: hand(2),
      at: 100,
      first: false,
      jumped: true,
      state: "synced" as const,
      drifts: false,
    }),
  ).toBeNull();
});

test("Undo brings back the timing from before the sync, and it holds", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.shiftBy(-1, 100);
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
  syncer.undo();
  expect(syncer.snapshot().saved).toEqual(hand(-1));
  expect(syncer.snapshot().on).toBe(false);
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().saved).toEqual(hand(-1));
  const again = new Syncer("film", 0, "en", false);
  expect(again.snapshot().saved).toEqual(hand(-1));
  expect(again.snapshot().on).toBe(false);
});

test("Reset goes back to the original timing and holds the same way", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
  syncer.reset();
  expect(syncer.snapshot().saved).toBeNull();
  expect(syncer.snapshot().on).toBe(false);
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().saved).toBeNull();
  const again = new Syncer("film", 0, "en", false);
  expect(again.snapshot().saved).toBeNull();
  expect(again.snapshot().on).toBe(false);
});

test("An answer after the switch went off changes nothing, and the timing stays", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  const saved = syncer.snapshot().saved;
  syncer.setOn(false);
  syncer.heard(answer(3), 100, 100);
  expect(syncer.snapshot().saved).toEqual(saved);
  expect(syncer.snapshot().on).toBe(false);
});

test("A subtitle timed by hand opens with the switch off, and one synced before opens on and synced", () => {
  saveHandShift("film", 0, "hand", hand(-1));
  const byHand = new Syncer("film", 0, "hand", false);
  expect(byHand.snapshot().on).toBe(false);
  expect(byHand.snapshot().synced).toBe(false);

  saveHandShift("film", 0, "synced", hand(0, { shift: 2, speed: 1 }));
  const synced = new Syncer("film", 0, "synced", false);
  expect(synced.snapshot().on).toBe(true);
  expect(synced.snapshot().synced).toBe(true);
});

test("A correction while the note still shows keeps Undo at the timing from before both", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.shiftBy(-1, 100);
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().note).not.toBeNull();
  syncer.heard(answer(5), 100, 100);
  expect(syncer.snapshot().note).not.toBeNull();
  syncer.undo();
  expect(syncer.snapshot().saved).toEqual(hand(-1));
});

test("Undo after a corrected nearby timing goes back to before both", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.dismiss();
  syncer.heard(answer(5, "synced"), 100, 100);
  syncer.undo();
  expect(syncer.snapshot().saved).toBeNull();
});

test("Turning it on again keeps the old timing until an answer is sure", () => {
  saveHandShift("film", 0, "en", hand(0, { shift: 5, speed: 1 }));
  saveAutoSyncUndone("film", 0, "en", true);
  const syncer = new Syncer("film", 0, "en", false);
  expect(syncer.snapshot().on).toBe(false);
  syncer.setOn(true);
  expect(syncer.snapshot().saved?.on.shift).toBe(5);
  syncer.heard(answer(2, "listening"), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(5);
  syncer.heard(answer(2, "synced"), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
});

test("An answer already synced moves by the playhead now, not the place it asked about", () => {
  const syncer = new Syncer("film", 0, "en", false);
  const parts: SubtitlePart[] = [
    { from: 0, to: 600, shift: 0, speed: 1 },
    { from: 600, to: 1200, shift: 3, speed: 1 },
  ];
  const two = { ...answer(0), parts };
  syncer.heard(two, 601, 601);
  syncer.passed(601);
  syncer.shiftBy(0.5, 601);
  syncer.heard(two, 598, 602);
  expect(syncer.snapshot().saved).toEqual({ shift: 0.5, on: { shift: 3, speed: 1 } });
});

test("After a jump no note is made until an answer without a listening state", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.heard(answer(0), 100, 100);
  syncer.dismiss();
  syncer.jumped();
  syncer.heard(answer(3), 100, 100);
  expect(syncer.snapshot().note).toBeNull();
  syncer.heard(answer(6), 100, 100);
  expect(syncer.snapshot().note).not.toBeNull();
});

test("A nearby timing moves the lines at once and stays open until one is sure", () => {
  const syncer = new Syncer("film", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
  expect(syncer.snapshot().synced).toBe(true);
  expect(syncer.snapshot().sure).toBe(false);
  expect(syncer.snapshot().note?.detail).toBe("May still change");

  const note = syncer.snapshot().note;
  syncer.heard(answer(2, "synced"), 100, 100);
  expect(syncer.snapshot().sure).toBe(true);
  expect(syncer.snapshot().note).toBe(note);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);

  const second = new Syncer("film2", 0, "en", false);
  second.heard(answer(2, "nearby"), 100, 100);
  expect(second.snapshot().saved?.on.shift).toBe(2);
  second.heard(answer(5, "synced"), 100, 100);
  expect(second.snapshot().saved?.on.shift).toBe(5);
});

test("A timing the viewer does not keep is counted once", () => {
  const calls: SubtitleSyncCorrection[] = [];
  const syncer = new Syncer("film", 0, "en", false, (how) => calls.push(how));
  syncer.shiftBy(1, 100);
  expect(calls).toEqual([]);
  syncer.heard(answer(2), 100, 100);
  syncer.shiftBy(0.1, 100);
  expect(calls).toEqual([]);
  syncer.shiftBy(0.3, 100);
  expect(calls).toEqual(["shift"]);
  syncer.undo();
  expect(calls).toEqual(["shift"]);

  const second = new Syncer("film2", 0, "en", false, (how) => calls.push(how));
  second.heard(answer(2), 100, 100);
  second.undo();
  expect(calls).toEqual(["shift", "undo"]);
});

test("A nearby timing is not remembered until a synced answer with the same shift", () => {
  const syncer = new Syncer("filmN", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  expect(new Syncer("filmN", 0, "en", false).snapshot().saved).toBeNull();
  syncer.heard(answer(2, "synced"), 100, 100);
  const saved = new Syncer("filmN", 0, "en", false).snapshot().saved;
  expect(saved).not.toBeNull();
  expect(saved?.on.shift).toBe(2);
});

test("A hand shift over 0.2 s beats a nearby answer, and a synced answer replaces it", () => {
  const syncer = new Syncer("filmH", 0, "en", false);
  syncer.shiftBy(1, 100);
  syncer.heard(answer(2, "nearby"), 100, 100);
  expect(syncer.snapshot().saved).toEqual(hand(1));
  expect(syncer.snapshot().synced).toBe(false);
  syncer.heard(answer(2, "synced"), 100, 100);
  expect(syncer.snapshot().synced).toBe(true);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
  expect(syncer.snapshot().saved?.shift).toBe(0);
});

test("A shift already over 0.2 s when it opens is not counted again by one more press", () => {
  saveHandShift("filmO", 0, "en", { shift: 1, on: { shift: 2, speed: 1 } });
  const calls: SubtitleSyncCorrection[] = [];
  const syncer = new Syncer("filmO", 0, "en", false, (how) => calls.push(how));
  syncer.shiftBy(0.1, 100);
  expect(calls).toEqual([]);
});

test("A hand shift over 0.2 s holds a nearby timing even after nearby was in use", () => {
  const syncer = new Syncer("filmP", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.shiftBy(1.5, 100);
  syncer.heard(answer(3, "nearby"), 100, 100);
  syncer.passed(100);
  expect(syncer.snapshot().saved).toEqual(hand(1.5, { shift: 2, speed: 1 }));
  syncer.heard(answer(5, "synced"), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(5);
});

test("Undo after a hand shift on a nearby timing goes back to the viewer's own fix", () => {
  const syncer = new Syncer("filmR", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.shiftBy(1.5, 100);
  const again = new Syncer("filmR", 0, "en", false);
  again.heard(answer(5, "synced"), 100, 100);
  again.undo();
  expect(again.snapshot().saved).toEqual(hand(1.5, { shift: 2, speed: 1 }));
});

test("A hand shift after switching off and on keeps the unsure mark", () => {
  const syncer = new Syncer("filmS", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.setOn(false);
  syncer.setOn(true);
  syncer.shiftBy(0.5, 100);
  const again = new Syncer("filmS", 0, "en", false);
  expect(again.snapshot().sure).toBe(false);
});

test("A hand shift on a nearby timing reopens unsure with its shift", () => {
  const syncer = new Syncer("filmQ", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.shiftBy(0.1, 100);
  const again = new Syncer("filmQ", 0, "en", false);
  expect(again.snapshot().synced).toBe(true);
  expect(again.snapshot().sure).toBe(false);
  expect(again.snapshot().saved).toEqual(hand(0.1, { shift: 2, speed: 1 }));
});

test("A built-in subtitle that is 0.2 s off stays as written and in sync", () => {
  const syncer = new Syncer("film", 0, "en", true);
  syncer.heard(answer(0.2), 100, 100);
  expect(syncer.snapshot().saved).toBeNull();
  expect(syncer.snapshot().note).toBeNull();
  expect(syncer.snapshot().synced).toBe(true);
});

test("A built-in subtitle 4 s off moves with a note, and Undo turns it off", () => {
  const syncer = new Syncer("film", 0, "en", true);
  syncer.heard(answer(4), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(4);
  expect(syncer.snapshot().note).not.toBeNull();
  syncer.undo();
  expect(syncer.snapshot().saved).toBeNull();
  expect(syncer.snapshot().on).toBe(false);
});

test("A built-in subtitle in sync as written moves later by 2 s with a note", () => {
  const syncer = new Syncer("film", 0, "en", true);
  syncer.heard(answer(0.2), 100, 100);
  syncer.dismiss();
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(2);
  expect(syncer.snapshot().note).toEqual({ title: "Subtitles synced", detail: null, id: 1 });
});

test("A picture subtitle is off and cannot be turned on", () => {
  const syncer = new Syncer("film", 0, "en", false, undefined, true);
  expect(syncer.snapshot().on).toBe(false);
  syncer.setOn(true);
  expect(syncer.snapshot().on).toBe(false);
});

test("An embedded source asks for its stream", () => {
  expect(syncSource({ kind: "embedded", stream: 3 })).toEqual({ stream: 3 });
});

test("A guess after a sure timing is a guess and keeps the hand shift", () => {
  const syncer = new Syncer("filmA", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  syncer.shiftBy(1, 100);
  syncer.jumped();
  syncer.heard(answer(5, "nearby"), 100, 100);
  expect(syncer.snapshot().saved).toEqual(hand(1, { shift: 2, speed: 1 }));
  expect(syncer.snapshot().sure).toBe(false);
  expect(new Syncer("filmA", 0, "en", false).snapshot().saved).toEqual(hand(1, { shift: 2, speed: 1 }));
});

test("A guess after a sure timing is not saved over the sure timing", () => {
  const syncer = new Syncer("filmB", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  syncer.jumped();
  syncer.heard(answer(5, "nearby"), 100, 100);
  expect(syncer.snapshot().saved).toEqual(hand(0, { shift: 5, speed: 1 }));
  expect(new Syncer("filmB", 0, "en", false).snapshot().saved).toEqual(hand(0, { shift: 2, speed: 1 }));
});

test("A shift by hand closes the note so undo goes back to before the sure timing", () => {
  const syncer = new Syncer("filmC", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.shiftBy(1.5, 100);
  syncer.heard(answer(5, "synced"), 100, 100);
  syncer.undo();
  expect(syncer.snapshot().saved).toEqual(hand(1.5, { shift: 2, speed: 1 }));
});

test("Switching off keeps a guess that is in use as unsure", () => {
  const syncer = new Syncer("filmD", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.setOn(false);
  const again = new Syncer("filmD", 0, "en", false);
  expect(again.snapshot().saved).toEqual(hand(0, { shift: 2, speed: 1 }));
  expect(again.snapshot().synced).toBe(true);
  expect(again.snapshot().sure).toBe(false);
});

test("A jump clears the state unless it is unreadable", () => {
  const syncer = new Syncer("filmE", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  syncer.jumped();
  expect(syncer.snapshot().state).toBeNull();
  syncer.heard(answer(2, "unreadable"), 100, 100);
  expect(syncer.snapshot().state).toBe("unreadable");
  syncer.jumped();
  expect(syncer.snapshot().state).toBe("unreadable");
});

test("Undo after guesses and a sure timing goes back to before Auto sync", () => {
  const syncer = new Syncer("filmF", 0, "en", false);
  syncer.heard(answer(2, "nearby"), 100, 100);
  syncer.heard(answer(5, "nearby"), 100, 100);
  syncer.heard(answer(9, "synced"), 100, 100);
  syncer.undo();
  expect(syncer.snapshot().saved).toBeNull();
});

test("Undo goes back to the sure timing a silent guess replaced", () => {
  const syncer = new Syncer("filmG", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  const again = new Syncer("filmG", 0, "en", false);
  again.jumped();
  again.heard(answer(5, "nearby"), 100, 100);
  expect(again.snapshot().note).toBeNull();
  again.heard(answer(8), 100, 100);
  again.undo();
  expect(again.snapshot().saved).toEqual(hand(0, { shift: 2, speed: 1 }));
});

test("A sure timing that replaces a fix by hand after a jump says so, and Undo brings the fix back", () => {
  const syncer = new Syncer("filmH", 0, "en", false);
  syncer.heard(answer(2), 100, 100);
  syncer.shiftBy(1.5, 100);
  syncer.jumped();
  syncer.heard(answer(6), 100, 100);
  expect(syncer.snapshot().note?.detail).toBe("Now 6.0 s later");
  syncer.undo();
  expect(syncer.snapshot().saved).toEqual(hand(1.5, { shift: 2, speed: 1 }));
});

test("A hand shift on a built-in subtitle that stays as written holds, until the speech is clearly elsewhere", () => {
  const syncer = new Syncer("filmI", 0, "en", true);
  syncer.heard(answer(0.4), 100, 100);
  syncer.shiftBy(2, 100);
  syncer.passed(101);
  syncer.heard(answer(0.4), 101, 101);
  expect(syncer.snapshot().saved).toEqual(hand(2));
  expect(syncer.snapshot().note).toBeNull();
  syncer.heard(answer(4), 102, 102);
  expect(syncer.snapshot().saved).toEqual(hand(0, { shift: 4, speed: 1 }));
  syncer.undo();
  expect(syncer.snapshot().saved).toEqual(hand(2));
});

test("An answer clears a failed check, and only failures in a row count as often", () => {
  const syncer = new Syncer("filmF", 0, "en", false);
  syncer.failed(true);
  syncer.failed(true);
  expect(syncer.snapshot().trouble).toBe("again");
  syncer.heard(answer(2), 100, 100);
  expect(syncer.snapshot().trouble).toBeNull();
  syncer.failed(true);
  syncer.failed(true);
  expect(syncer.snapshot().trouble).toBe("again");
  syncer.failed(true);
  expect(syncer.snapshot().trouble).toBe("often");
});

test("A drifting subtitle is followed step by step, with one note and only where its timing is known", () => {
  const syncer = new Syncer("filmJ", 0, "en", false);
  syncer.heard(sliding([0, 10, -7], [10, 20, -7.3], [60, 90, -9]), 5, 5);
  expect(syncer.snapshot().saved?.on.shift).toBe(-7);
  const note = syncer.snapshot().note;
  expect(note?.detail).toBe("May still change");
  syncer.passed(12);
  expect(syncer.snapshot().saved?.on.shift).toBe(-7.3);
  // An answer that can't tell if it drifts, in a pause, leaves the drift found ahead in place.
  syncer.heard({ ...answer(3, "nearby"), drifts: null }, 40, 40);
  syncer.passed(40);
  expect(syncer.snapshot().saved?.on.shift).toBe(-7.3);
  syncer.passed(65);
  expect(syncer.snapshot().saved?.on.shift).toBe(-9);
  expect(syncer.snapshot().note).toBe(note);
});

test("A shift by hand stays on top of a drift", () => {
  const syncer = new Syncer("filmK", 0, "en", false);
  syncer.heard(sliding([0, 10, -7], [10, 20, -8]), 5, 5);
  syncer.shiftBy(0.5, 5);
  syncer.passed(12);
  expect(syncer.snapshot().saved).toEqual(hand(0.5, { shift: -8, speed: 1 }));

  // Also when the drift found first left the lines where they were.
  const steady = new Syncer("filmK2", 0, "en", false);
  steady.heard(answer(-7), 5, 5);
  steady.heard(sliding([0, 10, -7.1], [10, 20, -7.5]), 5, 5);
  steady.shiftBy(0.5, 5);
  steady.passed(12);
  expect(steady.snapshot().saved).toEqual(hand(0.5, { shift: -7.5, speed: 1 }));
});

test("Turned on again over a drift, the old timing goes as soon as the playhead is where the drift is known", () => {
  saveHandShift("filmL", 0, "en", hand(0, { shift: -8.3, speed: 1 }));
  const syncer = new Syncer("filmL", 0, "en", false);
  syncer.setOn(false);
  syncer.setOn(true);
  syncer.heard({ ...sliding([110, 130, -7]), state: "unsure" }, 100, 100);
  expect(syncer.snapshot().synced).toBe(false);
  syncer.passed(111);
  expect(syncer.snapshot().saved?.on.shift).toBe(-7);
  expect(syncer.snapshot().synced).toBe(true);
});

test("It is not called synced while the engine can't tell if it drifts", () => {
  const syncer = new Syncer("filmM", 0, "en", false);
  syncer.heard({ ...answer(-8.3), drifts: null }, 100, 100);
  expect(syncer.snapshot().note?.title).toBe("Subtitle timing adjusted");
});

test("A subtitle seen to drift counts as drifting until Auto sync goes off", () => {
  const syncer = new Syncer("filmN2", 0, "en", false);
  syncer.heard(sliding([0, 10, -7]), 5, 5);
  syncer.heard(answer(-7), 200, 200);
  expect(syncer.snapshot().drifts).toBe(true);
  syncer.undo();
  expect(syncer.snapshot().drifts).toBeNull();
});

test("A fix by hand where the drift is not known goes once it is known again", () => {
  const syncer = new Syncer("filmO2", 0, "en", false);
  syncer.heard(sliding([0, 10, -7]), 5, 5);
  syncer.heard(answer(-4), 200, 200);
  syncer.shiftBy(-4, 200);
  syncer.heard(sliding([300, 310, -8]), 305, 305);
  expect(syncer.snapshot().saved).toEqual(hand(0, { shift: -8, speed: 1 }));
});

test("Turned on again, a sure timing a little ahead is used once the playhead is there", () => {
  const syncer = new Syncer("filmP2", 0, "en", false);
  syncer.heard(answer(-8), 100, 100);
  syncer.setOn(false);
  syncer.setOn(true);
  syncer.heard({ ...answer(-3, "unsure"), parts: [{ from: 170, to: 300, shift: -3, speed: 1 }] }, 100, 100);
  syncer.passed(150);
  expect(syncer.snapshot().saved?.on.shift).toBe(-8);
  syncer.passed(171);
  expect(syncer.snapshot().saved?.on.shift).toBe(-3);
});

test("The first sure answer counts between the parts of a drift, so it is not asked for without end", () => {
  const syncer = new Syncer("filmQ2", 0, "en", false);
  syncer.heard({ ...sliding([40, 60, -7], [240, 280, -9]), state: "unsure" }, 100, 100);
  expect(syncer.snapshot().sure).toBe(false);
  syncer.heard({ ...answer(-8), drifts: null }, 100, 100);
  expect(syncer.snapshot().sure).toBe(true);

  // Also once turned on again, when the old timing was sure.
  syncer.setOn(false);
  syncer.setOn(true);
  syncer.heard({ ...sliding([40, 60, -7], [240, 280, -9]), state: "unsure" }, 100, 100);
  syncer.heard({ ...answer(-5), drifts: null }, 100, 100);
  expect(syncer.snapshot().saved?.on.shift).toBe(-5);
});
