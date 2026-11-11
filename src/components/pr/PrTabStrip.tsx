import clsx from "clsx";
import type { KeyboardEvent } from "react";
import { focusRing } from "../ui";
import { PR_TABS, type PrTab } from "./prTabs";

/** Counts shown on the tabs; null while unknown. */
export type PrTabCounts = Partial<Record<PrTab, number | null>>;

const idPart = (prKey: string) => prKey.replace(/[^\w-]/g, "-");
export const tabId = (prKey: string, tab: PrTab) => `pr-${idPart(prKey)}-tab-${tab}`;
export const panelId = (prKey: string, tab: PrTab) => `pr-${idPart(prKey)}-panel-${tab}`;

/** Overview · Commits · Discussions · Changes, under the PR header. */
export function PrTabStrip({
  prKey,
  tab,
  counts,
  onSelect,
}: {
  /** `repositoryId#number`, for element ids. */
  prKey: string;
  tab: PrTab;
  counts: PrTabCounts;
  onSelect: (tab: PrTab) => void;
}) {
  // Arrow keys move between tabs, as in any tab list.
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const index = PR_TABS.findIndex((t) => t.id === tab);
    const step = event.key === "ArrowRight" ? 1 : -1;
    const next = PR_TABS[(index + step + PR_TABS.length) % PR_TABS.length].id;
    onSelect(next);
    document.getElementById(tabId(prKey, next))?.focus();
  };

  return (
    <div
      role="tablist"
      aria-label="Pull request"
      onKeyDown={onKeyDown}
      className="flex h-9 shrink-0 items-stretch gap-1 border-b border-separator px-3"
    >
      {PR_TABS.map(({ id, label, shortcut }) => {
        const selected = id === tab;
        const count = counts[id];
        return (
          <button
            key={id}
            id={tabId(prKey, id)}
            type="button"
            role="tab"
            aria-selected={selected}
            aria-controls={panelId(prKey, id)}
            tabIndex={selected ? 0 : -1}
            title={`${label} (${shortcut})`}
            onClick={() => onSelect(id)}
            className={clsx(
              "-mb-px flex items-center gap-1.5 border-b-2 px-2.5 text-sm transition-colors",
              selected
                ? "border-accent font-medium text-fg"
                : "border-transparent text-muted hover:text-fg",
              focusRing,
            )}
          >
            {label}
            {count !== undefined && count !== null && (
              <span className="rounded-full bg-fg/[0.08] px-1.5 text-2xs tabular-nums text-muted">
                {count}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}
