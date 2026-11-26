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
    case "uploading":
      return "Uploading images and videos…";
    case "replacing":
      return "Replacing your pending review from github.com…";
    case "starting":
      return "Starting the review…";
    case "posting":
      return `Posting ${progress.index}/${progress.total} ${progress.total === 1 ? "comment" : "comments"}…`;
    case "replying":
      return `Posting ${progress.index}/${progress.total} ${progress.total === 1 ? "reply" : "replies"}…`;
    case "submitting":
      return "Submitting the review…";
    case "resolving":
      return `Resolving ${progress.index}/${progress.total} ${progress.total === 1 ? "thread" : "threads"}…`;
    case "commenting":
      return `Posting ${progress.index}/${progress.total} PR ${progress.total === 1 ? "comment" : "comments"}…`;
    case "reacting":
      return `Sending ${progress.index}/${progress.total} ${progress.total === 1 ? "reaction" : "reactions"}…`;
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

/** "Your pending review from github.com (3 comments) will be replaced by this one." */
export function replacementNotice(comments: number): string {
  const held = comments === 0 ? "no comments" : plural(comments, "comment");
  return `Your pending review from github.com (${held}) will be replaced by this one.`;
}
