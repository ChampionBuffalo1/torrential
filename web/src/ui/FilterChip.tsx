export function FilterChip({
  label,
  onRemove,
  removeLabel = `Remove ${label}`,
}: {
  label: string;
  onRemove: () => void;
  /** The remove button's accessible name; `Remove <label>` by default. */
  removeLabel?: string;
}) {
  return (
    <span className="inline-flex h-10 items-center gap-1.5 rounded-full bg-action/12 pr-1.5 pl-3.5 text-sm font-medium text-ink inset-ring inset-ring-action/[0.533]">
      {label}
      <button
        type="button"
        aria-label={removeLabel}
        onClick={onRemove}
        className="relative hit-area grid size-7.5 shrink-0 cursor-pointer place-items-center rounded-full hover:bg-white/10"
      >
        <svg
          aria-hidden="true"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.6}
          strokeLinecap="round"
          strokeLinejoin="round"
          className="size-3.5"
        >
          <path d="M6 6l12 12M18 6 6 18" />
        </svg>
      </button>
    </span>
  );
}
