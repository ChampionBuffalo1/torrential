/** A placeholder block holding the shape of something loading. Decorative, so screen readers skip it. */
export function Skeleton({ className = "", pulse = true }: { className?: string; pulse?: boolean }) {
  return (
    <div
      aria-hidden="true"
      className={`rounded-lg bg-raised ${pulse ? "motion-safe:animate-pulse" : ""} ${className}`}
    />
  );
}
