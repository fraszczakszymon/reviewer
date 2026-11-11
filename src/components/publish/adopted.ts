/**
 * Your pending review on github.com, adopted (ticket 19): Reviewer imports its comments as drafts
 * and its replies as queued outbox replies, and replaces it when publishing.
 *
 * Checks happen in the core on sync, when the review dialog opens (`checkPendingReview`) and right
 * before publishing. A sync can import comments in the background, so once one finishes every
 * draft and outbox list on screen reloads.
 */
import { useCallback, useEffect, useState } from "react";
import {
  core,
  onSyncProgress,
  type AdoptedReview,
  type PendingReviewCheck,
  type RepositoryId,
} from "../../lib/core";
import { notifyDraftsChanged, useDraftsChanged } from "../drafts/store";
import { notifyOutboxChanged } from "../outbox/store";

let listening = false;

/** Once: after every finished sync, draft and outbox lists reload (it may have imported some). */
function reloadAfterSyncs() {
  if (listening) return;
  listening = true;
  onSyncProgress((progress) => {
    if (progress.syncing) return;
    notifyDraftsChanged();
    notifyOutboxChanged();
  }).catch(() => {
    listening = false;
  });
}

/** Asks GitHub for your pending review on the PR and imports what's new; lists reload if so. */
export async function checkPendingReview(
  repositoryId: RepositoryId,
  number: number,
): Promise<PendingReviewCheck> {
  const check = await core.checkPendingReview(repositoryId, number);
  if (check.importedDrafts > 0 || check.released || check.removed > 0) notifyDraftsChanged();
  if (check.importedReplies > 0 || check.released || check.removed > 0) notifyOutboxChanged();
  return check;
}

/** The PR's adopted pending review (null when there's none), kept current. */
export function useAdoptedReview(repositoryId: RepositoryId, number: number): AdoptedReview | null {
  const [adopted, setAdopted] = useState<AdoptedReview | null>(null);
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  // Imports and releases change drafts too, so this reloads with them.
  useDraftsChanged(reload);
  useEffect(reloadAfterSyncs, []);
  useEffect(() => {
    let cancelled = false;
    core.adoptedReview(repositoryId, number).then(
      (value) => !cancelled && setAdopted(value),
      () => {},
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, generation]);
  return adopted;
}
