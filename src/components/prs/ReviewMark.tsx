/**
 * Where a PR stands with its reviewers, as a small mark: an orange dot while waiting, a red cross
 * for changes requested, a green tick once approved. The sidebar's followed PRs, the PR lists and
 * a PR's stack dropdown show it.
 */
import clsx from "clsx";
import type { ReviewStatus } from "../../lib/core";
import { CheckIcon, CrossIcon, DotIcon } from "./icons";

export const REVIEW_LABEL: Record<ReviewStatus, string> = {
  waiting: "Waiting for review",
  changesRequested: "Changes requested",
  approved: "Approved",
};

export function ReviewMark({
  status,
  size = 13,
  className,
}: {
  status: ReviewStatus;
  size?: number;
  className?: string;
}) {
  const Icon =
    status === "approved" ? CheckIcon : status === "changesRequested" ? CrossIcon : DotIcon;
  return (
    <Icon
      width={size}
      height={size}
      role="img"
      aria-hidden={false}
      aria-label={REVIEW_LABEL[status]}
      className={clsx(
        "shrink-0",
        status === "approved" && "text-success",
        status === "changesRequested" && "text-danger",
        status === "waiting" && "text-warning",
        className,
      )}
    />
  );
}
