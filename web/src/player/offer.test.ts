import { expect, test } from "bun:test";
import { others } from "./offer";
import type { SubtitleOption } from "./tracks";

const option = (key: string, tag: string, more: Partial<SubtitleOption> = {}): SubtitleOption => ({
  key,
  label: key,
  detail: null,
  language: tag.slice(0, 2),
  tag,
  exact: false,
  source: { kind: "online", id: key },
  ...more,
});

test("Offers the same language only, its own regional form first, and never one that cannot show the dialogue", () => {
  const found = [
    option("fr", "fr"),
    option("plain", "pt"),
    option("showing", "pt-br"),
    option("short", "pt-br", { few: 3 }),
    option("signs", "pt-br", { partial: true }),
    option("drifted", "pt-br"),
    option("regional", "pt-br"),
  ];
  const keys = others(found[2]!, found, new Set(["drifted"])).map((other) => other.key);
  expect(keys).toEqual(["regional", "plain"]);
});
