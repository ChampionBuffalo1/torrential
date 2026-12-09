import { activity, type Range } from "../../api";
import { type Answer, sharing, useAnswer } from "../../lib/useLatest";
import type { Activity } from "../../wire";
import { useSignOuts } from "./access";

const ask = sharing(([person, range]: [string | null, Range, number]) => activity({ person, range }));

/** `/api/admin/activity` for `person` over `range`, in one request for every section that asks at once. */
export function useActivity(person: string | null, range: Range): Answer<Activity> {
  const again = useSignOuts();
  return useAnswer(() => ask([person, range, again]), [person, range], again);
}
