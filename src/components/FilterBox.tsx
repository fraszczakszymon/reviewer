/**
 * The PR lists' title filter (Home, a repository's Pull requests; also Settings › About's list of
 * open-source software): a search field with an × that clears it, and `⌘F` shown while empty. Esc
 * clears it, or leaves it when it's empty. `useFilterShortcut` focuses it on ⌘F while its list is
 * on screen; ↓ goes on to the list's first row.
 */
import { SearchIcon, XIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { forwardRef, useEffect, type RefObject } from "react";
import { Kbd, focusRing } from "./ui";

export const FilterBox = forwardRef<
  HTMLInputElement,
  {
    value: string;
    onChange: (value: string) => void;
    placeholder?: string;
    /** What it filters, for VoiceOver. */
    label?: string;
    className?: string;
  }
>(function FilterBox(
  {
    value,
    onChange,
    placeholder = "Filter by title or #number",
    label = "Filter pull requests by title or number",
    className,
  },
  ref,
) {
  const input = ref as RefObject<HTMLInputElement> | null;
  return (
    <label
      className={clsx(
        "flex h-7 w-80 max-w-full items-center gap-1.5 rounded-md border border-separator bg-raised px-2",
        "focus-within:border-accent/60",
        className,
      )}
    >
      <SearchIcon size={13} className="shrink-0 text-subtle" />
      <input
        ref={ref}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            if (value) onChange("");
            else input?.current?.blur();
          }
        }}
        placeholder={placeholder}
        // ↓ goes to the list's first row (`prs/rowNavigation.ts`).
        data-list-filter
        aria-label={label}
        spellCheck={false}
        className="min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-subtle"
      />
      {value ? (
        <button
          type="button"
          onClick={() => {
            onChange("");
            input?.current?.focus();
          }}
          aria-label="Clear the filter"
          title="Clear (Esc)"
          className={clsx(
            "-mr-1 inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-muted hover:bg-fg/10 hover:text-fg",
            focusRing,
          )}
        >
          <XIcon size={12} />
        </button>
      ) : (
        <Kbd>⌘F</Kbd>
      )}
    </label>
  );
});

/** ⌘F focuses (and selects) the filter while `active`. */
export function useFilterShortcut(input: RefObject<HTMLInputElement>, active: boolean) {
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "f") {
        event.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [input, active]);
}
