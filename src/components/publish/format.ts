import type { PreviewComment, PublishProgress, ReviewEvent } from "../../lib/core";
import { describeLines } from "../drafts/format";

export const EVENT_LABEL: Record<ReviewEvent, string> = {
  comment: "Comment",
  approve: "Approve",
  requestChanges: "Request changes",
};

export const EVENT_HINT: Record<ReviewEvent, string> = {
  comment: "General feedback, without approving",
  approve: "Good to merge",
  requestChanges: "Must be addressed before merging",
};

/** "Posting 2/5 comments…", for the dialog's footer. */
export function progressText(progress: PublishProgress): string {
  switch (progress.step) {
    case "checking":
      return "Checking the PR on GitHub…";
    case "starting":
      return "Starting the review…";
    case "posting":
      return `Posting ${progress.index}/${progress.total} ${progress.total === 1 ? "comment" : "comments"}…`;
    case "submitting":
      return "Submitting the review…";
    case "rollingBack":
      return "Something failed: removing the half-made review…";
  }
}

/** Where a previewed comment goes: "line 21", "old lines 30–31", "whole file". */
export function previewLocation(comment: PreviewComment): string {
  if (comment.side === null || comment.startLine === null || comment.endLine === null) {
    return "whole file";
  }
  return describeLines(comment.side, comment.startLine, comment.endLine);
}

export function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}
