import clsx from "clsx";
import type { ReactNode } from "react";
import { focusRing } from "../ui";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  /** What the choice does, shown in the tooltip under the label. */
  title?: string;
  /** Shown instead of the label (which then names the button for screen readers). */
  icon?: ReactNode;
  /** Its keyboard shortcut, shown in the tooltip after the label. */
  shortcut?: string;
}

/** A small segmented control for toolbar choices (Tree · Guided), as text or as icons. */
export function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  /** Accessible name of the group. */
  label: string;
  value: T;
  options: readonly SegmentedOption<T>[];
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
            aria-label={option.icon ? option.label : undefined}
            title={
              option.shortcut
                ? `${option.label} (${option.shortcut})`
                : option.icon
                ? option.title
                  ? `${option.label}\n${option.title}`
                  : option.label
                : option.title
            }
            className={clsx(
              "flex h-5 items-center justify-center whitespace-nowrap rounded text-xs font-medium transition-colors",
              option.icon ? "w-6" : "px-2",
              focusRing,
              selected ? "bg-raised text-accent shadow-sm" : "text-muted hover:text-fg",
            )}
            onClick={() => !selected && onChange(option.value)}
          >
            {option.icon ?? option.label}
          </button>
        );
      })}
    </div>
  );
}
