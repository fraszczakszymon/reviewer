import { CommentIcon } from "@primer/octicons-react";
import type { FollowedPr } from "../../lib/core";
import { Badge } from "../ui";

/** "3 new replies": review thread comments since you last opened the PR (ticket 14). */
export function newRepliesText(count: number): string {
  return `${count} new ${count === 1 ? "reply" : "replies"}`;
}

/**
 * The "new replies" badge of a followed PR; nothing without new replies. `compact` is the
 * sidebar's mark (an icon and the count), otherwise the PR list's badge.
 */
export function NewRepliesBadge({
  pr,
  compact = false,
}: {
  pr: Pick<FollowedPr, "newReplies">;
  compact?: boolean;
}) {
  const count = pr.newReplies;
  if (count <= 0) return null;
  const title = `${newRepliesText(count)} in review threads since you last opened this PR`;
  if (compact) {
    return (
      <span
        title={title}
        aria-label={newRepliesText(count)}
        className="inline-flex items-center gap-0.5 rounded bg-accent/15 px-1 text-2xs font-medium tabular-nums text-accent"
      >
        <CommentIcon size={10} />
        {count}
      </span>
    );
  }
  return (
    <span title={title}>
      <Badge tone="accent">
        <CommentIcon size={11} />
        {newRepliesText(count)}
      </Badge>
    </span>
  );
}
