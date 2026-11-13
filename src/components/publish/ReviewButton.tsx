/**
 * Publishing from a followed PR (ticket 17): the header's "Review (N)" button, `⌘↵` (when no
 * comment box is focused), the review dialog, and the toast once the review is on GitHub.
 *
 * `useReviewDialog` owns the dialog and toast; the PR view puts `button` in its header and
 * renders `element` once.
 */
import { recheckAttachments } from "../conversation/attachments";
import clsx from "clsx";
import { CodeReviewIcon } from "@primer/octicons-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { core, type FollowedPr, type MoveReport, type PublishedReview } from "../../lib/core";
import { CloseIcon } from "../icons";
import { openDraftTriage } from "../triage/store";
import { IconButton, focusRing } from "../ui";
import { AdoptedReviewMark } from "./AdoptedReviewMark";
import { useAdoptedReview } from "./adopted";
import { useOffline } from "./online";
import { ReviewDialog } from "./ReviewDialog";

const TOAST_MS = 8000;

export function useReviewDialog({
  pr,
  draftCount,
  active,
  onMoved,
  onSynced,
}: {
  pr: FollowedPr;
  /** Drafts plus queued outbox items (ticket 18); null while loading. */
  draftCount: number | null;
  /** The PR view is visible and takes keyboard shortcuts. */
  active: boolean;
  /** The review moved to another revision from the dialog. */
  onMoved: (report: MoveReport) => void;
  /** The PR was synced after publishing: reload what shows it (its threads, discussions, review
   * status). */
  onSynced?: () => void;
}): { button: ReactNode; element: ReactNode } {
  const [open, setOpen] = useState(false);
  const [published, setPublished] = useState<PublishedReview | null>(null);
  const onSyncedRef = useRef(onSynced);
  onSyncedRef.current = onSynced;
  const offline = useOffline();
  const close = useCallback(() => setOpen(false), []);
  // Your pending review on github.com, adopted (ticket 19): marked next to the button.
  const adopted = useAdoptedReview(pr.repositoryId, pr.number);

  // Drafts waiting for triage (after "Move to …", or a refusal): the dialog steps aside for the
  // triage flow (ticket 16) and comes back once every draft is triaged.
  const { repositoryId, number } = pr;
  const triage = useCallback(() => {
    setOpen(false);
    openDraftTriage(
      { repositoryId, number },
      { onDone: (end) => end === "finished" && setOpen(true) },
    );
  }, [repositoryId, number]);

  // ⌘↵ opens the dialog when no comment box (or other field) has focus; inside a comment box it
  // saves the draft instead, and inside the dialog it publishes.
  useEffect(() => {
    if (!active || open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const commandEnter =
        event.metaKey && !event.shiftKey && !event.altKey && !event.ctrlKey && event.key === "Enter";
      if (commandEnter && !isEditable(event.target)) {
        event.preventDefault();
        setOpen(true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, open]);

  // The toast fades on its own (a partial publish's stays until dismissed).
  useEffect(() => {
    if (!published || published.partial) return;
    const timer = window.setTimeout(() => setPublished(null), TOAST_MS);
    return () => window.clearTimeout(timer);
  }, [published]);

  const button = (
    <>
      {adopted && <AdoptedReviewMark adopted={adopted} />}
      <button
        type="button"
        onClick={() => setOpen(true)}
        title="Review (⌘↵)"
        className={clsx(
          "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-sm font-medium transition-colors",
          draftCount
            ? "bg-accent text-on-accent hover:bg-accent/90"
            : "border border-separator bg-raised text-fg shadow-sm hover:bg-surface",
          focusRing,
        )}
      >
        <CodeReviewIcon size={14} />
        Review{draftCount !== null && draftCount > 0 && <span className="tabular-nums">({draftCount})</span>}
      </button>
    </>
  );

  const element = (
    <>
      {open && (
        <ReviewDialog
          pr={pr}
          offline={offline}
          onClose={close}
          onPublished={(review) => {
            setOpen(false);
            setPublished(review);
            // What was published shows here at once: the PR is read again from GitHub.
            core
              .syncFollowedPullRequest(review.repositoryId, review.number)
              .then(
                () => {
                  recheckAttachments();
                  onSyncedRef.current?.();
                },
                () => onSyncedRef.current?.(),
              );
          }}
          onMoved={(report) => {
            onMoved(report);
            if (report.drafts.needsTriage > 0) triage();
          }}
          onTriage={triage}
        />
      )}
      {published && (
        <PublishedToast review={published} pr={pr} onDismiss={() => setPublished(null)} />
      )}
    </>
  );

  return { button, element };
}

/** "Review published on #12", with a link to it on GitHub. */
function PublishedToast({
  review,
  pr,
  onDismiss,
}: {
  review: PublishedReview;
  pr: FollowedPr;
  onDismiss: () => void;
}) {
  const url = review.url ?? pr.url;
  const web = /^https?:\/\//i.test(url);
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-4 z-40 flex justify-center px-6">
      <div
        role="status"
        className="pointer-events-auto flex max-w-xl items-center gap-2 rounded-lg border border-separator bg-raised px-3 py-2 text-sm shadow-lg"
      >
        <p className="flex-1">
          <span className="font-medium">
            {review.reviewId === null
              ? `Outbox sent on #${review.number}.`
              : `Review published on #${review.number}.`}
          </span>
          {review.partial && <span className="selectable text-warning"> {review.partial}</span>}
          {review.draftsKept > 0 && (
            <span className="text-muted">
              {" "}
              {review.draftsKept === 1
                ? "1 draft edited while publishing was kept."
                : `${review.draftsKept} drafts edited while publishing were kept.`}
            </span>
          )}
        </p>
        {web && (
          <a
            href={url}
            onClick={(event) => {
              event.preventDefault();
              void core.openUrl(url).catch(() => {});
            }}
            className={clsx("shrink-0 rounded-sm text-accent hover:underline", focusRing)}
          >
            Open on GitHub
          </a>
        )}
        <IconButton label="Dismiss" onClick={onDismiss} className="-my-0.5 -mr-1">
          <CloseIcon width={12} height={12} />
        </IconButton>
      </div>
    </div>
  );
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
