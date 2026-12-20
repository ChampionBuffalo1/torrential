import { beforeEach, expect, test } from "bun:test";
import { setIncognito } from "./incognito";
import { headerBorder, headerLine, setLinkMode } from "./linkMode";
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

test("the header's bottom line is a one pixel rule at rest, two pixels when active, and incognito wins", () => {
  expect(headerBorder(false, false)).toBe("border-b border-rule");
  expect(headerBorder(false, true)).toBe("border-b-2 border-action");
  expect(headerBorder(true, true)).toBe("border-b-2 border-incognito");
  expect(headerBorder(false, false, true)).toBe("border-b-2 border-error");
  expect(headerBorder(true, false, true)).toBe("border-b-2 border-incognito");
  expect(headerBorder(false, true, true)).toBe("border-b-2 border-action");
});

test("once incognito is off, only the plays made with it off are kept", () => {
  setLinkMode(true);
  setIncognito(true);
  savePosition(play("sintel"));
  setIncognito(false);
  savePosition(play("tears-of-steel"));
  expect(positions().map((entry) => entry.id)).toEqual(["tears-of-steel"]);
});
