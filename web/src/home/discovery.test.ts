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
const view = ({
  linkMode = false,
  offline = false,
  catalogOnline = true,
  catalogFailed = false,
  trending = state("ready"),
}: {
  linkMode?: boolean;
  offline?: boolean;
  catalogOnline?: boolean | null;
  catalogFailed?: boolean;
  trending?: TrendingState;
} = {}) => discoveryView({ linkMode, offline, catalogOnline, catalogFailed, state: trending });

test("discovery hides in link mode, while the engine is offline and when lookups are turned off", () => {
  expect(view({ linkMode: true })).toBe("hidden");
  expect(view({ offline: true })).toBe("hidden");
  expect(view({ catalogOnline: false })).toBe("hidden");
  expect(view({ catalogOnline: false, catalogFailed: true })).toBe("hidden");
});

test("discovery shows loading until the trending request answers", () => {
  expect(view({ catalogOnline: null, trending: state("idle") })).toBe("loading");
  expect(view({ trending: state("loading") })).toBe("loading");
});

test("discovery shows ready or failed, and hides a cached offline answer", () => {
  expect(view({ trending: state("ready") })).toBe("ready");
  expect(view({ trending: state("ready", true) })).toBe("hidden");
  expect(view({ trending: state("failed") })).toBe("failed");
});

test("discovery shows a failed catalog with its own retry", () => {
  expect(view({ catalogOnline: null, catalogFailed: true, trending: state("idle") })).toBe("failed");
});
