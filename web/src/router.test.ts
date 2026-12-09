import { expect, test } from "bun:test";
import { adminPath, adminView } from "./router";

const view = (path: string) => adminView(new URL(path, "http://torrential.test").searchParams);

test("the Activity page opens on everyone and 30 days", () => {
  expect(view("/admin")).toEqual({ person: null, range: "30d" });
  expect(adminPath({ person: null, range: "30d" })).toBe("/admin");
});

test("a person and a range in the address open the same view", () => {
  for (const shown of [
    { person: "Ava", range: "90d" },
    { person: null, range: "7d" },
    { person: "Ben Ng", range: "year" },
    { person: "Chloé&co", range: "30d" },
  ] as const) {
    expect(view(adminPath(shown))).toEqual(shown);
  }
  expect(adminPath({ person: "Ava", range: "90d" })).toBe("/admin?person=Ava&range=90d");
});

test("an older address's 4 and 12 weeks open 30 and 90 days, and an unknown range 30 days", () => {
  expect(view("/admin?range=4w").range).toBe("30d");
  expect(view("/admin?range=12w").range).toBe("90d");
  expect(view("/admin?range=year").range).toBe("year");
  expect(view("/admin?range=2w").range).toBe("30d");
  expect(view("/admin?person=").person).toBeNull();
});
