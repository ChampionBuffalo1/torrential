import { expect, test } from "bun:test";
import type { Job, Storage } from "../api";
import { moving, starter } from "./jobs";

test("a download moves only while it downloads with its network interface up", () => {
  expect(moving({ state: "downloading", waiting_for: null } as Job)).toBe(true);
  expect(moving({ state: "downloading", waiting_for: "wg0" } as Job)).toBe(false);
  expect(moving({ state: "metadata", waiting_for: null } as Job)).toBe(false);
});

test("whoever played a download first started it", () => {
  const job = { id: "ab12" } as Job;
  const shared = { played_by: { ab12: ["ava", "ben"] } } as unknown as Storage;
  expect(starter(job, shared)).toBe("ava");
  expect(starter({ id: "cd34" } as Job, shared)).toBeNull();
  expect(starter(job, null)).toBeNull();
});
