import { expect, test } from "bun:test";
import type { HomeTrending } from "../api";
import { discoveryView, type TrendingState } from "./Discovery";

const data = (offline: boolean): HomeTrending => ({ movies: [], shows: [], offline, stale: false });
const state = (kind: TrendingState["kind"], offline = false): TrendingState =>
  kind === "ready"
    ? { kind: "ready", data: data(offline) }
    : kind === "failed"
      ? { kind: "failed", error: { code: "fetch_failed", message: "failed", hint: null } }
      : { kind };

test("discovery hides in link mode, while the engine is offline and when lookups are turned off", () => {
  const ready = state("ready");
  expect(discoveryView({ linkMode: true, offline: false, catalogOnline: true, state: ready })).toBe("hidden");
  expect(discoveryView({ linkMode: false, offline: true, catalogOnline: true, state: ready })).toBe("hidden");
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: false, state: ready })).toBe("hidden");
});

test("discovery shows loading until the trending request answers", () => {
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: null, state: state("idle") })).toBe("loading");
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: true, state: state("loading") })).toBe(
    "loading",
  );
});

test("discovery shows ready or failed, and hides a cached offline answer", () => {
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: true, state: state("ready") })).toBe("ready");
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: true, state: state("ready", true) })).toBe(
    "hidden",
  );
  expect(discoveryView({ linkMode: false, offline: false, catalogOnline: true, state: state("failed") })).toBe(
    "failed",
  );
});
