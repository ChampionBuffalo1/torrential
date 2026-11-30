import { describe, expect, test } from "bun:test";
import { stayed } from "./stayed";

const change = { id: "ab12", name: "Sintel", result: "removed" };

describe("stayed", () => {
  test("says nothing when every file was deleted", () => {
    expect(stayed("Sintel", { ...change, deleted: ["/dl/Sintel/sintel.mkv"] })).toBeNull();
    expect(stayed("Sintel", change)).toBeNull();
  });

  test("names what stayed and why", () => {
    const kept = [{ path: "/dl/Sintel/sintel.mkv", reason: "another download uses it" }];
    expect(stayed("Sintel", { ...change, deleted: ["/dl/Sintel/sintel.srt"], kept })).toBe(
      "1 file of Sintel stayed, for another download uses it.",
    );
  });
});
