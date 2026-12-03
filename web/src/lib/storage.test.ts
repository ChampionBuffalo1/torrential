import { beforeEach, expect, test } from "bun:test";
import { forgetHistory, keepHistoryFor, positions, preferences, savePosition, savePreferences } from "./storage";

const kept = new Map<string, string>();
Object.assign(globalThis, {
  localStorage: {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => kept.set(key, value),
    removeItem: (key: string) => kept.delete(key),
  },
});

const play = (id: string) => ({ id, file: 0, name: id, path: `${id}.mkv`, time: 600, duration: 3600 });
const ids = () => positions().map((entry) => entry.id);

beforeEach(() => kept.clear());

test("each person keeps their own link plays, and what no one owned before accounts is dropped", () => {
  kept.set("torrential:positions", JSON.stringify({ "old:0": play("old") }));
  keepHistoryFor("ada");
  expect(kept.has("torrential:positions")).toBe(false);
  savePosition(play("sintel"));
  keepHistoryFor("bo");
  savePosition(play("tears-of-steel"));
  expect(ids()).toEqual(["tears-of-steel"]);
  keepHistoryFor("ada");
  expect(ids()).toEqual(["sintel"]);
});

test("forgetting history forgets only the person's and keeps how the player is set", () => {
  savePreferences({ volume: 0.5 });
  keepHistoryFor("bo");
  savePosition(play("tears-of-steel"));
  keepHistoryFor("ada");
  savePosition(play("sintel"));
  forgetHistory();
  expect(ids()).toEqual([]);
  expect(preferences().volume).toBe(0.5);
  keepHistoryFor("bo");
  expect(ids()).toEqual(["tears-of-steel"]);
});
