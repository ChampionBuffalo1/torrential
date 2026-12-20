/**
 * Runs `task` once the browser is idle after the first paint, and stops it from running if the
 * returned cancel is called first.
 */
export function afterPaint(task: () => void): () => void {
  if (typeof requestIdleCallback === "function") {
    const id = requestIdleCallback(task, { timeout: 1500 });
    return () => cancelIdleCallback(id);
  }
  const id = setTimeout(task, 0);
  return () => clearTimeout(id);
}
