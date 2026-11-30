import { beforeEach, expect, test } from "bun:test";
import { setIncognito } from "./incognito";
import { headerLine, linkPlays, setLinkMode, unlisted } from "./linkMode";
import { savePosition } from "./storage";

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

test("with link mode and incognito both on, nothing is kept, the list is hidden and the line is purple", () => {
  setLinkMode(true);
  setIncognito(true);
  savePosition(play("sintel"));
  expect(linkPlays(true)).toBeNull();
  expect(linkPlays(false)).toEqual([]);
  expect(headerLine(true, true)).toBe("border-incognito");
  expect(headerLine(false, true)).toBe("border-action");
  expect(headerLine(false, false)).toBe("border-transparent");
});

test("once incognito is off, the list shows only the plays made with it off", () => {
  setLinkMode(true);
  setIncognito(true);
  savePosition(play("sintel"));
  setIncognito(false);
  savePosition(play("tears-of-steel"));
  expect(linkPlays(false)?.map((entry) => entry.id)).toEqual(["tears-of-steel"]);
});

test("a download started from a link or in incognito stays off the Downloads page", () => {
  expect(unlisted()).toBe(false);
  setLinkMode(true);
  expect(unlisted()).toBe(true);
  setLinkMode(false);
  setIncognito(true);
  expect(unlisted()).toBe(true);
});
