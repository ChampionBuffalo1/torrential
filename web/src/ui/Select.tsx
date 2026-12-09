const FIELD =
  "col-span-full row-start-1 appearance-none rounded-lg bg-raised py-2 pr-8 pl-3 text-base text-ink [color-scheme:dark] inset-ring inset-ring-white/10 hover:bg-white/10 focus-visible:outline-2 focus-visible:-outline-offset-1 focus-visible:outline-action sm:text-sm pointer-coarse:min-h-11 max-sm:w-full tv:focus:outline-[0.1875rem] tv:focus:outline-ink";

/**
 * A select with the app's chevron. `label` shows before it, or only to a screen reader with `hideLabel`.
 * `className` styles the select itself.
 */
export function Select<T extends string>({
  label,
  hideLabel = false,
  value,
  options,
  onChange,
  className = "",
}: {
  label: string;
  hideLabel?: boolean;
  value: T;
  /** Each option's value and its words. */
  options: readonly (readonly [T, string])[];
  onChange: (value: T) => void;
  className?: string;
}) {
  const field = (
    <span className="inline-grid grid-cols-[1fr_--spacing(8)] text-ink">
      <select
        aria-label={hideLabel ? label : undefined}
        value={value}
        onChange={(event) => onChange(event.target.value as T)}
        className={`${FIELD} ${className}`}
      >
        {options.map(([option, words]) => (
          <option key={option} value={option}>
            {words}
          </option>
        ))}
      </select>
      <svg
        viewBox="0 0 8 5"
        width="8"
        height="5"
        fill="none"
        aria-hidden="true"
        className="pointer-events-none col-start-2 row-start-1 place-self-center"
      >
        <path d="M.5.5 4 4 7.5.5" stroke="currentcolor" />
      </svg>
    </span>
  );
  if (hideLabel) return field;
  return (
    <label className="flex items-center gap-2 text-[0.8125rem] text-pencil max-sm:flex-col max-sm:items-stretch max-sm:gap-1">
      {label}
      {field}
    </label>
  );
}
