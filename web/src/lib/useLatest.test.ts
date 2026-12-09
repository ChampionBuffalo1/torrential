import { expect, test } from "bun:test";
import { ENGINE_UNREACHABLE } from "../api";
import { answerFor, latest, sharing } from "./useLatest";

const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

test("an ask hands on its answer, or its failure as an engine error", async () => {
  const answered: number[] = [];
  const failed: string[] = [];
  latest(
    async () => 7,
    (value) => answered.push(value),
    (error) => failed.push(error.code),
  );
  latest(
    () => Promise.reject(new TypeError("Failed to fetch")),
    (value) => answered.push(value),
    (error) => failed.push(error.code),
  );
  await settled();
  expect(answered).toEqual([7]);
  expect(failed).toEqual([ENGINE_UNREACHABLE]);
});

test("an ask stopped before it answers aborts its request and hands on nothing", async () => {
  const answers: unknown[] = [];
  let asked: AbortSignal | undefined;
  const stop = latest(
    async (signal) => {
      asked = signal;
      return 7;
    },
    (value) => answers.push(value),
    (error) => answers.push(error),
  );
  stop();
  await settled();
  expect(asked?.aborted).toBe(true);
  expect(answers).toEqual([]);
});

test("an answer shows only for the deps it was asked for", () => {
  const asking = { value: null, problem: null };
  const answer = { value: "Ava", problem: null };
  expect(answerFor(null, ["Ava", "30d"])).toEqual(asking);
  expect(answerFor({ deps: ["Ava", "30d"], answer }, ["Ava", "30d"])).toBe(answer);
  expect(answerFor({ deps: ["Ava", "30d"], answer }, ["Ava", "7d"])).toEqual(asking);
  expect(answerFor({ deps: ["Ava"], answer }, ["Ava", "30d"])).toEqual(asking);
});

test("asks for one key at once share a request, and a later ask makes a new one", async () => {
  const asked: string[] = [];
  const ask = sharing(async (name: string) => {
    asked.push(name);
    return name.length;
  });
  const [ava, again, bo] = [ask("Ava"), ask("Ava"), ask("Bo")];
  expect(again).toBe(ava);
  expect(await Promise.all([ava, bo])).toEqual([3, 2]);
  await ask("Ava");
  expect(asked).toEqual(["Ava", "Bo", "Ava"]);
});
