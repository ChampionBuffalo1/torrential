import { activity, type Range } from "../../api";
import { type Answer, useAnswer } from "../../lib/useLatest";
import type { Activity } from "../../wire";

/** Requests on their way, by person and range. */
const asking = new Map<string, Promise<Activity>>();

/**
 * `/api/admin/activity` for `person` over `range`. The sections that ask for the same at once
 * share one request, which goes on when one of them stops waiting.
 */
export function useActivity(person: string | null, range: Range): Answer<Activity> {
  return useAnswer(() => {
    const key = JSON.stringify([person, range]);
    let answer = asking.get(key);
    if (!answer) {
      answer = activity({ person, range }).finally(() => asking.delete(key));
      asking.set(key, answer);
    }
    return answer;
  }, [person, range]);
}
