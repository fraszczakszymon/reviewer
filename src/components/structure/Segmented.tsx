import clsx from "clsx";
import { focusRing } from "../ui";

/** A small segmented control for toolbar choices (Tree · Top to bottom). */
export function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  /** Accessible name of the group. */
  label: string;
  value: T;
  options: readonly { value: T; label: string; title?: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className="flex shrink-0 items-center rounded-md bg-fg/[0.06] p-0.5"
    >
      {options.map((option) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={selected}
            title={option.title}
            className={clsx(
              "h-5 whitespace-nowrap rounded px-2 text-xs font-medium transition-colors",
              focusRing,
              selected ? "bg-raised text-fg shadow-sm" : "text-muted hover:text-fg",
            )}
            onClick={() => !selected && onChange(option.value)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
