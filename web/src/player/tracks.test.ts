import { expect, test } from "bun:test";
import { nextTrack, type SubtitleOption, upgrade } from "./tracks";

/** An online subtitle the engine listed for Sintel's sintel-2048-surround.mp4. */
const online = (id: string, tag: string, exact: boolean): SubtitleOption => ({
  key: `online:${id}`,
  label: tag,
  detail: null,
  language: null,
  tag,
  exact,
  source: { kind: "online", id },
});

const byName = online("6738585", "spa", false);
const byHash = [online("3871796", "eng", true), online("3861485", "spa", true), byName];

test("an exact match replaces a track the player picked by itself and leaves one the person picked", () => {
  expect(upgrade(byName, [], byHash)?.key).toBe("online:3861485");
  expect(upgrade(byName, ["online:3871796"], byHash)?.key).toBe("online:3861485");
  expect(upgrade(byName, ["online:6738585"], byHash)).toBeNull();
});

test("only an exact match in the same language replaces a track", () => {
  expect(upgrade(byName, [], [online("3871796", "eng", true), byName])).toBeNull();
  expect(upgrade(byHash[1]!, [], byHash)).toBeNull();
  expect(upgrade(null, [], byHash)).toBeNull();
  expect(upgrade(byName, [], byHash)?.tag).toBe("spa");
});

test("C cycles through local tracks and English online tracks, then back to off", () => {
  const file = (index: number, language: string): SubtitleOption => ({
    key: `file:${index}`,
    label: language === "en" ? "English" : "Spanish",
    detail: null,
    language,
    tag: language,
    exact: true,
    source: { kind: "file", index },
  });
  const picture: SubtitleOption = { ...file(2, "en"), key: "embedded:2", source: null };
  const englishOnline: SubtitleOption = { ...byHash[0]!, language: "en" };
  const spanishOnline: SubtitleOption = { ...byHash[1]!, language: "es" };
  const options = [picture, file(1, "en"), file(3, "es"), spanishOnline, englishOnline];
  const keyOf = (track: SubtitleOption | null | "none") => (track && track !== "none" ? track.key : track);

  expect(keyOf(nextTrack(null, options))).toBe("file:1");
  expect(keyOf(nextTrack("file:1", options))).toBe("file:3");
  expect(keyOf(nextTrack("file:3", options))).toBe("online:3871796");
  expect(nextTrack("online:3871796", options)).toBeNull();
  expect(keyOf(nextTrack(null, options))).toBe("file:1");
  expect(nextTrack(null, [picture])).toBe("none");
});
