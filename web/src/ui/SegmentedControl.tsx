export interface SegmentedOption<T extends string = string> {
  value: T;
  label: string;
}

export function SegmentedControl<T extends string>({
  label,
  options,
  value,
  onChange,
  fill = false,
  className = "",
}: {
  /** Names the group for screen readers, such as `Type`. */
  label: string;
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  /** Spread the segments across the available width, as on a phone. */
  fill?: boolean;
  className?: string;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className={`flex gap-1 rounded-xl bg-field p-1 inset-ring inset-ring-rule ${fill ? "w-full" : "inline-flex"} ${className}`}
    >
      {options.map((option) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            aria-pressed={selected}
            onClick={() => onChange(option.value)}
            className={`relative hit-area flex h-10 cursor-pointer items-center justify-center rounded-lg px-4 text-[0.9375rem] whitespace-nowrap ${
              fill ? "min-w-0 flex-1" : "min-w-[5.5rem]"
            } ${
              selected
                ? "bg-action/16 font-semibold text-ink inset-ring-[1.5px] inset-ring-action"
                : "font-medium text-soft hover:text-ink"
            }`}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
