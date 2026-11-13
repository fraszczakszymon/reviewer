/** The ways into drafts from elsewhere: a PR header's "Drafts (N)", the sidebar footer's count,
 * and the diff toolbar's "Show drafts" toggle. */
import clsx from "clsx";
import { CommentIcon } from "@primer/octicons-react";
import type { FollowedPr, RepositoryId } from "../../lib/core";
import { Kbd, focusRing } from "../ui";
import { openDraftsPanel, toggleDraftsPanel, useAllDrafts, useDraftsPanel } from "./store";

/** "Drafts (N)" in a followed PR's header: opens the panel at this PR. */
export function DraftsHeaderButton({
  repositoryId,
  number,
  count,
}: {
  repositoryId: RepositoryId;
  number: number;
  /** Null while loading. */
  count: number | null;
}) {
  return (
    <button
      data-drafts-toggle
      type="button"
      title="Drafts (⌘⇧D)"
      onClick={() => openDraftsPanel({ repositoryId, number })}
      className={clsx(
        "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-dashed px-2.5 text-sm font-medium transition-colors",
        count ? "border-accent/60 text-accent hover:bg-accent/10" : "border-separator text-muted hover:bg-fg/[0.05]",
        focusRing,
      )}
    >
      <CommentIcon size={14} />
      Drafts{count !== null && <span className="tabular-nums">({count})</span>}
    </button>
  );
}

/** The sidebar footer's entry: every PR's draft count; toggles the panel (⌘⇧D). `compact`: the
 * collapsed sidebar's icon, the count on it. */
export function DraftsFooterButton({
  followed,
  compact = false,
}: {
  followed: FollowedPr[] | null;
  compact?: boolean;
}) {
  const { count } = useAllDrafts(followed);
  const { open } = useDraftsPanel();
  if (compact) {
    return (
      <button
        data-drafts-toggle
        type="button"
        onClick={toggleDraftsPanel}
        aria-pressed={open}
        aria-label={`Drafts${count > 0 ? ` (${count})` : ""}`}
        title={`Drafts${count > 0 ? `: ${count}` : ""} (⌘⇧D)`}
        className={clsx(
          "relative inline-flex h-8 w-8 items-center justify-center rounded-md text-muted",
          open ? "bg-accent/15 text-fg" : "hover:bg-fg/10 hover:text-fg",
          focusRing,
        )}
      >
        <CommentIcon size={16} />
        {count > 0 && (
          <span className="absolute -right-0.5 -top-0.5 min-w-[14px] rounded-full bg-accent px-1 text-center text-2xs font-semibold tabular-nums leading-[14px] text-on-accent">
            {count}
          </span>
        )}
      </button>
    );
  }
  return (
    <button
      data-drafts-toggle
      type="button"
      onClick={toggleDraftsPanel}
      aria-pressed={open}
      className={clsx(
        "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left",
        open ? "bg-accent/15" : "hover:bg-fg/[0.05]",
        focusRing,
      )}
    >
      <CommentIcon size={14} className="text-muted" />
      <span className="flex-1">Drafts</span>
      {count > 0 && <span className="text-xs tabular-nums text-accent">{count}</span>}
      <Kbd>⌘⇧D</Kbd>
    </button>
  );
}
