/**
 * A dropdown drawn by the app instead of the system's `<select>`: a button showing the choice,
 * opening a list under it (the popover card) with a tick on the current one. Keyboard: ↑ ↓ or
 * Space / ↵ open it; in the list ↑ ↓ move, ↵ picks, Esc closes.
 */
import { CheckIcon, ChevronDownIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import { AnchoredPopover } from "./popover";
import { focusRing } from "./ui";

export interface SelectOption<T extends string | number> {
  value: T;
  label: string;
  disabled?: boolean;
}

export function Select<T extends string | number>({
  value,
  options,
  onChange,
  id,
  label,
  disabled = false,
  size = "md",
  mono = false,
  placeholder = "",
  className,
}: {
  value: T | null;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  /** For a `<label htmlFor>`. */
  id?: string;
  /** Accessible name, when no `<label>` names it. */
  label?: string;
  disabled?: boolean;
  /** `sm`: the compact size of inline forms. */
  size?: "sm" | "md";
  mono?: boolean;
  /** Shown when no option is chosen. */
  placeholder?: string;
  className?: string;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const current = options.find((option) => option.value === value) ?? null;

  return (
    <>
      <button
        ref={button}
        id={id}
        type="button"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        disabled={disabled}
        title={current && current.label.length > 40 ? current.label : undefined}
        onClick={() => setOpen((was) => !was)}
        onKeyDown={(event) => {
          if (["ArrowDown", "ArrowUp"].includes(event.key)) {
            event.preventDefault();
            setOpen(true);
          }
        }}
        className={clsx(
          "inline-flex min-w-0 items-center gap-1.5 rounded-md border border-separator bg-raised text-left shadow-sm transition-colors hover:bg-surface disabled:opacity-50",
          size === "sm" ? "h-6 px-1.5 text-xs" : "h-7 px-2 text-sm",
          open && "ring-2 ring-accent/40",
          mono && "font-mono",
          focusRing,
          className,
        )}
      >
        <span className={clsx("min-w-0 flex-1 truncate", !current && "text-subtle")}>
          {current?.label ?? placeholder}
        </span>
        <ChevronDownIcon size={12} className="shrink-0 text-muted" />
      </button>
      {open && button.current && (
        <AnchoredPopover
          anchor={button.current}
          label={label ?? "Options"}
          onDismiss={() => setOpen(false)}
          matchWidth
          className="max-w-[28rem] overflow-hidden"
        >
          <OptionList
            options={options}
            value={value}
            mono={mono}
            onPick={(picked) => {
              setOpen(false);
              button.current?.focus();
              if (picked !== value) onChange(picked);
            }}
          />
        </AnchoredPopover>
      )}
    </>
  );
}

function OptionList<T extends string | number>({
  options,
  value,
  mono,
  onPick,
}: {
  options: readonly SelectOption<T>[];
  value: T | null;
  mono: boolean;
  onPick: (value: T) => void;
}) {
  const list = useRef<HTMLUListElement>(null);
  const [active, setActive] = useState(() =>
    Math.max(
      0,
      options.findIndex((option) => option.value === value),
    ),
  );

  useEffect(() => {
    list.current?.focus({ preventScroll: true });
  }, []);
  useEffect(() => {
    list.current
      ?.querySelector(`[data-index="${active}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const step = (by: number) =>
    setActive((at) => {
      for (let n = 1; n <= options.length; n++) {
        const index = (at + by * n + options.length * n) % options.length;
        if (!options[index]?.disabled) return index;
      }
      return at;
    });

  return (
    <ul
      ref={list}
      role="listbox"
      tabIndex={-1}
      aria-activedescendant={`option-${active}`}
      className="max-h-72 overflow-y-auto p-1 outline-none"
      onKeyDown={(event) => {
        if (event.key === "ArrowDown") step(1);
        else if (event.key === "ArrowUp") step(-1);
        else if (event.key === "Enter" || event.key === " ") {
          const option = options[active];
          if (option && !option.disabled) onPick(option.value);
        } else return;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      {options.map((option, index) => {
        const selected = option.value === value;
        return (
          <li
            key={String(option.value)}
            id={`option-${index}`}
            data-index={index}
            role="option"
            aria-selected={selected}
            aria-disabled={option.disabled}
            onPointerEnter={() => !option.disabled && setActive(index)}
            onClick={() => !option.disabled && onPick(option.value)}
            className={clsx(
              "flex h-6 cursor-default items-center gap-2 rounded px-2 text-[13px]",
              option.disabled
                ? "text-subtle"
                : index === active
                  ? "bg-accent text-on-accent"
                  : "text-fg",
            )}
          >
            <span className="flex w-3 shrink-0 justify-center">
              {selected && <CheckIcon size={12} />}
            </span>
            <span className={clsx("min-w-0 truncate", mono && "font-mono text-xs")}>
              {option.label}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
