import { beforeEach, expect, test } from "bun:test";

const kept = new Map<string, string>();
const ended: string[] = [];
let reachable = false;
Object.assign(globalThis, {
  localStorage: {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => kept.set(key, value),
    removeItem: (key: string) => kept.delete(key),
  },
  fetch: async (_path: string, init: RequestInit) => {
    if (!reachable) throw new TypeError("Failed to fetch");
    ended.push((JSON.parse(init.body as string) as { session: string }).session);
    return new Response("{}");
  },
});

const { incognitoSession, setIncognito } = await import("./incognito");
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  reachable = true;
  setIncognito(false);
  await settled();
  kept.clear();
  ended.length = 0;
});

test("each time incognito turns on it is a new session, and turning it off ends that one", async () => {
  setIncognito(true);
  const first = incognitoSession();
  setIncognito(false);
  setIncognito(true);
  const second = incognitoSession();
  setIncognito(false);
  await settled();
  expect(first).not.toBe(second);
  expect(ended).toEqual([first!, second!]);
  expect(incognitoSession()).toBeNull();
});

test("a session the engine could not hear end is ended again once it can", async () => {
  reachable = false;
  setIncognito(true);
  const session = incognitoSession()!;
  setIncognito(false);
  await settled();
  expect(JSON.parse(kept.get("torrential:incognito-ending")!)).toEqual([session]);
  reachable = true;
  setIncognito(true);
  setIncognito(false);
  await settled();
  expect(ended[0]).toBe(session);
  expect(kept.has("torrential:incognito-ending")).toBe(false);
});
