import clsx from "clsx";
import { useState } from "react";
import type { FollowedPr } from "../../lib/core";
import { samePr, type PrKey } from "../prs/FollowedPrsSection";
import { focusRing } from "../ui";

/**
 * The strip of open followed PRs above the main area. Click to switch, middle-click or × to
 * close, drag to reorder. When the repository view is showing, no tab is active.
 */
export function TabStrip({
  tabs,
  active,
  followed,
  onSelect,
  onClose,
  onMove,
}: {
  tabs: PrKey[];
  active: PrKey | null;
  followed: FollowedPr[] | null;
  onSelect: (pr: PrKey) => void;
  onClose: (pr: PrKey) => void;
  onMove: (from: number, to: number) => void;
}) {
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragOver, setDragOver] = useState<number | null>(null);

  if (tabs.length === 0) return null;
  return (
    <div
      role="tablist"
      aria-label="Open pull requests"
      className="flex h-9 shrink-0 items-stretch gap-px overflow-x-auto border-b border-separator bg-sidebar px-1"
    >
      {tabs.map((tab, index) => {
        const pr = followed?.find((f) => samePr(f, tab));
        const isActive = samePr(tab, active);
        return (
          <div
            key={`${tab.repositoryId}#${tab.number}`}
            role="tab"
            aria-selected={isActive}
            draggable
            title={pr ? `${pr.title} #${pr.number}` : `#${tab.number}`}
            onDragStart={(event) => {
              setDragFrom(index);
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("text/plain", String(index));
            }}
            onDragOver={(event) => {
              if (dragFrom === null) return;
              event.preventDefault();
              setDragOver(index);
            }}
            onDrop={(event) => {
              event.preventDefault();
              if (dragFrom !== null) onMove(dragFrom, index);
              setDragFrom(null);
              setDragOver(null);
            }}
            onDragEnd={() => {
              setDragFrom(null);
              setDragOver(null);
            }}
            onMouseDown={(event) => {
              if (event.button === 1) {
                event.preventDefault();
                onClose(tab);
              }
            }}
            className={clsx(
              "group my-1 flex min-w-0 max-w-56 shrink-0 items-center gap-1 rounded-md pl-2.5 pr-1 text-sm",
              isActive ? "bg-raised text-fg shadow-sm" : "text-muted hover:bg-fg/5",
              dragOver === index && dragFrom !== index && "ring-2 ring-accent/60",
              dragFrom === index && "opacity-50",
            )}
          >
            <button
              type="button"
              onClick={() => onSelect(tab)}
              className={clsx("flex min-w-0 items-center gap-1.5 rounded py-1", focusRing)}
            >
              <span className="shrink-0 font-mono text-xs text-subtle">#{tab.number}</span>
              <span className="truncate">{pr?.title ?? ""}</span>
            </button>
            <button
              type="button"
              aria-label={`Close #${tab.number}`}
              title="Close tab (⌘W)"
              onClick={() => onClose(tab)}
              className={clsx(
                "flex h-5 w-5 shrink-0 items-center justify-center rounded text-subtle",
                "opacity-0 hover:bg-fg/10 hover:text-fg group-hover:opacity-100 focus-visible:opacity-100",
                isActive && "opacity-100",
                focusRing,
              )}
            >
              ×
            </button>
          </div>
        );
      })}
    </div>
  );
}
