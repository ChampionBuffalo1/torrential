import { expect, test } from "bun:test";
import { byItself, counted, goBack, nextTrack, type SubtitleOption, upgrade } from "./tracks";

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

test("a track in the video with one advert gives way to an online one, and C skips it", () => {
  const advert: SubtitleOption = {
    ...byHash[0]!,
    key: "embedded:2",
    language: "en",
    source: { kind: "embedded", stream: 2 },
    few: 1,
  };
  const whole: SubtitleOption = { ...advert, key: "embedded:3", few: undefined };
  const found: SubtitleOption = { ...byHash[0]!, language: "en" };

  expect(byItself(advert, [advert], "en")).toBeNull();
  expect(byItself(advert, [advert, found], "en")).toBe(found);
  expect(byItself(whole, [whole, found], "en")).toBe(whole);
  expect(nextTrack(null, [advert, found])).toBe(found);
});

test("an exact match with too few lines never takes the place of a whole one", () => {
  const exact: SubtitleOption = { ...byHash[1]!, few: 1 };
  expect(upgrade(byName, [], [exact, byName])).toBeNull();
});

test("C moves on from a track that turned out to have too few lines", () => {
  const english = (id: string): SubtitleOption => ({ ...online(id, "eng", false), language: "en" });
  const options = [english("1"), { ...english("2"), few: 1 }, english("3")];
  expect(nextTrack("online:2", options)).toBe(options[2]!);
  expect(nextTrack("online:2", [options[1]!])).toBeNull();
});

test("a subtitle has too few lines only in a long video and when it is not short on purpose", () => {
  const few = (lines: number | null, duration: number | null, partial = false) =>
    counted({ ...byName, partial }, lines, duration).few;
  expect(few(1, 5400)).toBe(1);
  expect(few(49, 5400)).toBe(49);
  expect(few(50, 5400)).toBeUndefined();
  expect(few(12, 1320)).toBe(12);
  expect(few(26, 1320)).toBeUndefined();
  expect(few(null, 5400)).toBeUndefined();
  expect(few(1, 120)).toBeUndefined();
  expect(few(1, null)).toBeUndefined();
  expect(few(12, 5400, true)).toBeUndefined();
});

test("an exact match with too few lines gives way to the track it replaced", () => {
  const exchange = { from: byName.key, to: byHash[1]!.key };
  const advert: SubtitleOption = { ...byHash[1]!, few: 1 };
  expect(goBack(advert, exchange, [advert, byName])).toBe(byName);
  expect(goBack(byHash[1]!, exchange, byHash)).toBeNull();
  expect(goBack(advert, null, [advert, byName])).toBeNull();
  expect(goBack(advert, exchange, [advert, { ...byName, few: 2 }])).toBeNull();
});
