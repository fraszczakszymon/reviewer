/**
 * The small ways into triage and the drafts warnings: "Resume triage (N)" in the PR header, the
 * "Needs triage" badge on a draft, and the warning for unpublished drafts on a merged or closed
 * PR (ticket 16).
 */
import clsx from "clsx";
import { AlertIcon, GitCompareIcon } from "@primer/octicons-react";
import type { Draft, FollowedPr } from "../../lib/core";
import { focusRing } from "../ui";
import { plural } from "./format";
import { openDraftTriage } from "./store";

/** "Resume triage (N)": shown while drafts of the PR wait for triage. */
export function ResumeTriageButton({
  pr,
  drafts,
}: {
  pr: Pick<FollowedPr, "repositoryId" | "number">;
  /** The PR's drafts; null while loading. */
  drafts: Draft[] | null;
}) {
  const waiting = drafts?.filter((draft) => draft.needsTriage).length ?? 0;
  if (waiting === 0) return null;
  return (
    <button
      type="button"
      onClick={() => openDraftTriage(pr)}
      title={`${plural(waiting, "draft")} couldn't be carried over to this revision on their own. They aren't published until you confirm, move, dismiss or convert them.`}
      className={clsx(
        "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-warning/50 bg-warning/10 px-2.5 text-sm font-medium text-warning transition-colors hover:bg-warning/20",
        focusRing,
      )}
    >
      <GitCompareIcon size={14} />
      Resume triage <span className="tabular-nums">({waiting})</span>
    </button>
  );
}

/** On a draft card: it waits for triage; clicking opens the flow at it. */
export function NeedsTriageBadge({ draft }: { draft: Draft }) {
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation();
        openDraftTriage(draft, { draftId: draft.id });
      }}
      title={`Written on ${draft.headOid.slice(0, 7)}, and the review moved: confirm, move, dismiss or convert it. It isn't published until then.`}
      className={clsx(
        "inline-flex items-center gap-1 rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning hover:bg-warning/25",
        focusRing,
      )}
    >
      <GitCompareIcon size={10} />
      Needs triage
    </button>
  );
}

/** On a draft card: turned into a general PR comment. */
export function PrCommentBadge({ draft }: { draft: Draft }) {
  return (
    <span
      className="rounded bg-fg/[0.08] px-1.5 py-px text-2xs font-medium text-muted"
      title={`A general PR comment: published in the review summary, quoting where it was written (${draft.path} at ${draft.headOid.slice(0, 7)}).`}
    >
      PR comment
    </span>
  );
}

/** "3 unpublished drafts" on a merged or closed PR, in its header. */
export function UnpublishedDraftsWarning({ pr }: { pr: FollowedPr }) {
  if (!pr.unpublishedDraftsWarning) return null;
  return (
    <span
      role="status"
      title={`#${pr.number} was ${pr.state === "merged" ? "merged" : "closed"} and you still have ${plural(pr.drafts, "unpublished draft")} on it. Publish them, or they stay on this Mac only.`}
      className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-warning/15 px-2.5 text-sm font-medium text-warning"
    >
      <AlertIcon size={14} />
      {plural(pr.drafts, "unpublished draft")}
    </span>
  );
}

/** The sidebar row's mark for the same warning. */
export function UnpublishedDraftsMark({ pr }: { pr: FollowedPr }) {
  if (!pr.unpublishedDraftsWarning) return null;
  return (
    <span
      title={`${plural(pr.drafts, "unpublished draft")} on a ${pr.state} PR`}
      aria-label={`${plural(pr.drafts, "unpublished draft")}`}
      className="inline-flex items-center gap-0.5 rounded bg-warning/15 px-1 text-2xs font-medium tabular-nums text-warning"
    >
      <AlertIcon size={10} />
      {pr.drafts}
    </span>
  );
}
