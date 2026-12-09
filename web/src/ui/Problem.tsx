import type { ApiError } from "../api";
import { sentence } from "../lib/format";

/** What went wrong, and what to do about it when the engine says. Nothing without a problem. */
export function Problem({ problem }: { problem: ApiError | null }) {
  if (!problem) return null;
  return (
    <p role="alert" className="text-sm text-pretty text-error">
      {sentence(problem.message)}
      {problem.hint && <span className="text-pencil"> {sentence(problem.hint)}</span>}
    </p>
  );
}
