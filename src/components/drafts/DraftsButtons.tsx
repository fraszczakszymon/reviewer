/** The ways into drafts from elsewhere: a PR header's "Drafts (N)", the sidebar footer's count,
 * and the diff toolbar's "Show drafts" toggle. */
import clsx from "clsx";
import { CommentIcon } from "@primer/octicons-react";
import type { FollowedPr, RepositoryId } from "../../lib/core";
import { usePreference } from "../diff/preferences";
import { Kbd, focusRing } from "../ui";
import { openDraftsPanel, toggleDraftsPanel, useAllDrafts, useDraftsPanel } from "./store";
import { SHOW_DRAFTS } from "./useComments";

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
      type="button"
      title="Your unpublished comments (⌘⇧D shows every PR's)"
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

/** The sidebar footer's entry: every PR's draft count; toggles the panel (⌘⇧D). */
export function DraftsFooterButton({ followed }: { followed: FollowedPr[] | null }) {
  const { count } = useAllDrafts(followed);
  const { open } = useDraftsPanel();
  return (
    <button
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

/** "Drafts" in the diff toolbar: show drafts inline or not, everywhere (a global preference). */
export function ShowDraftsToggle() {
  const [show, setShow] = usePreference(SHOW_DRAFTS, true);
  return (
    <label
      className="flex shrink-0 items-center gap-1.5 text-xs text-muted"
      title="Show your drafts inline in every diff. The comment box shows either way."
    >
      <input
        type="checkbox"
        className="accent-[rgb(var(--accent))]"
        checked={show}
        onChange={(event) => setShow(event.target.checked)}
      />
      Draft comments
    </label>
  );
}
