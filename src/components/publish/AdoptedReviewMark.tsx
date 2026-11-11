/**
 * "Includes your pending review from github.com" (ticket 19): in the PR header next to "Review
 * (N)", and in the review dialog, while a pending review you started on the website is adopted.
 */
import clsx from "clsx";
import { MarkGithubIcon } from "@primer/octicons-react";
import type { AdoptedReview } from "../../lib/core";
import { plural, replacementNotice } from "./format";

const ADOPTED_LABEL = "Includes your pending review from github.com";

/** What was imported from it, for tooltips: "3 drafts and 1 queued reply came from it." */
export function adoptedDetails(adopted: AdoptedReview): string {
  const parts = [
    adopted.drafts > 0 ? plural(adopted.drafts, "draft") : null,
    adopted.replies > 0 ? `${adopted.replies} queued ${adopted.replies === 1 ? "reply" : "replies"}` : null,
  ].filter(Boolean);
  const imported = parts.length > 0 ? `${parts.join(" and ")} came from it. ` : "";
  return `${imported}${replacementNotice(adopted.comments)}`;
}

export function AdoptedReviewMark({
  adopted,
  className,
}: {
  adopted: AdoptedReview;
  className?: string;
}) {
  return (
    <span
      role="status"
      title={adoptedDetails(adopted)}
      className={clsx(
        "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-fg/[0.06] px-2.5 text-xs font-medium text-muted",
        className,
      )}
    >
      <MarkGithubIcon size={12} />
      {ADOPTED_LABEL}
    </span>
  );
}
