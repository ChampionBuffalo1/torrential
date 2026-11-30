import { beforeEach, expect, test } from "bun:test";
import { setIncognito } from "./incognito";
import { headerLine, setLinkMode } from "./linkMode";
import { positions, savePosition } from "./storage";

const kept = new Map<string, string>();
Object.assign(globalThis, {
  localStorage: {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => kept.set(key, value),
    removeItem: (key: string) => kept.delete(key),
  },
});

const play = (id: string) => ({ id, file: 0, name: id, path: `${id}.mkv`, time: 600, duration: 3600 });

beforeEach(() => {
  kept.clear();
  setIncognito(false);
  setLinkMode(false);
});

test("with link mode and incognito both on, nothing is kept and the line is purple", () => {
  setLinkMode(true);
  setIncognito(true);
  savePosition(play("sintel"));
  expect(positions()).toEqual([]);
  expect(headerLine(true, true)).toBe("border-incognito");
  expect(headerLine(false, true)).toBe("border-action");
  expect(headerLine(false, false)).toBe("border-transparent");
});

test("once incognito is off, only the plays made with it off are kept", () => {
  setLinkMode(true);
  setIncognito(true);
  savePosition(play("sintel"));
  setIncognito(false);
  savePosition(play("tears-of-steel"));
  expect(positions().map((entry) => entry.id)).toEqual(["tears-of-steel"]);
});
