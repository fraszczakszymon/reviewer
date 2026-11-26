//! Moving a review to another revision (spec: user stories 21, 23, 25, 43, 44; Implementation
//! Decisions › Revision tracker; ticket 11).
//!
//! The pinned revision only changes here, when the reviewer asks. Moving re-checks applied state
//! against the new revision (see `review_state::recheck`): blocks whose identity still exists
//! stay applied whatever happened to their line numbers or context, blocks that reworked an
//! applied block **reopen** with the text applied back then (to show what changed since), and the
//! rest are new. It also re-anchors the PR's drafts (see `drafts::triage`): carried drafts move
//! with the review, the rest wait for triage. Everything comes from the clone, so moving works
//! offline.
//!
//! What else follows the pinned revision hooks into [`Core::pinned_revision_moved`].

use serde::Serialize;

use crate::Core;
use crate::drafts::DraftsReanchored;
use crate::error::{CoreError, Result};
use crate::follow::{FollowedPr, RevisionInfo, git_store_failure, store};
use crate::registry::RepositoryId;
use crate::review_state;

/// What moving a review to another revision did, for the one-line summary ("Moved to `f00ba12`:
/// 42 blocks still applied, 3 reopened, 5 new").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveReport {
    /// The revision the review was pinned to.
    pub from: RevisionInfo,
    /// The revision it is pinned to now.
    pub to: RevisionInfo,
    /// Blocks of `to` that are applied: their identity still exists (or another PR of the
    /// repository applied them, with repository-wide matching), or only their identity changed
    /// (their file was renamed, or an identical block above them came or went) and their text
    /// is what was applied there.
    pub carried: u32,
    /// Blocks of `to` that reworked a block applied in `from` and need another look; see
    /// [`crate::ReviewState::reopened`].
    pub reopened: u32,
    /// Blocks of `to` that `from` didn't have and that nothing applied.
    pub new: u32,
    /// All blocks of `to`.
    pub total: u32,
    /// What re-anchoring the PR's drafts onto `to` did: "5 drafts carried over automatically",
    /// "3 drafts need your attention" (then [`Core::draft_triage`]).
    pub drafts: DraftsReanchored,
    /// The PR as it is now, pinned to `to`.
    pub pull_request: FollowedPr,
}

impl Core {
    /// Moves a followed PR's review to its revision `revision` (normally the newest one; any
    /// recorded revision works) and re-checks applied state: see the module docs. Moving to the
    /// pinned revision changes nothing. Works offline.
    pub fn move_to_revision(
        &self,
        repository_id: RepositoryId,
        number: u64,
        revision: u32,
    ) -> Result<MoveReport> {
        // Moves of one PR never interleave with each other, nor with follow, unfollow or sync.
        let _guard = self.follow_guard();
        let followed = self.followed_pull_request(repository_id, number)?;
        let from = followed.pinned_revision.clone();
        let to = self
            .pull_request_revisions(repository_id, number)?
            .into_iter()
            .find(|info| info.number == revision)
            .ok_or(CoreError::RevisionNotFound { number, revision })?;
        let previous = self.revision(repository_id, number, from.number)?;
        let next = self.revision(repository_id, number, to.number)?;

        let previous_diff = self.revision_diff(repository_id, &previous)?;
        let next_diff = self.revision_diff(repository_id, &next)?;
        // How the head's lines moved, to place blocks of the previous revision in the new one.
        let heads = if previous.head == next.head {
            None
        } else {
            let repository = self.repository(repository_id)?;
            let repo = self.open_git_repo_of(&repository)?;
            Some(
                repo.diff(&previous.head, &next.head, |_| false)
                    .map_err(|error| git_store_failure(&repository, error))?,
            )
        };
        let (applied, reopened) =
            self.review_records(repository_id, number, &[&previous_diff, &next_diff])?;
        let recheck = if from.number == to.number {
            // Nothing moves: the reopened blocks stay as they are.
            review_state::recheck(&next_diff, &next_diff, None, &applied, &reopened)
        } else {
            review_state::recheck(
                &previous_diff,
                &next_diff,
                heads.as_ref(),
                &applied,
                &reopened,
            )
        };

        self.store.with(|conn| {
            let tx = conn.transaction()?;
            if !store::move_pinned_revision(&tx, repository_id, number, from.number, to.number)? {
                return Err(CoreError::NotFollowed {
                    repository_id,
                    number,
                });
            }
            review_state::replace_reopened(&tx, repository_id, number, &recheck.records)?;
            tx.commit()?;
            Ok(())
        })?;
        let drafts = self.pinned_revision_moved(repository_id, number, &from, &to);

        Ok(MoveReport {
            from,
            to,
            carried: recheck.carried,
            reopened: recheck.reopened,
            new: recheck.new,
            total: recheck.total,
            drafts,
            pull_request: self.followed_pull_request(repository_id, number)?,
        })
    }

    /// **Hook:** runs after a followed PR's review moved from revision `from` to `to` (and on a
    /// move to the same revision), once the new pinned revision and applied state are stored.
    /// Called with the follow lock held, so it never interleaves with follow, unfollow or sync.
    ///
    /// - Ticket 13 (editor launcher): the PR's managed worktree, if it has one, moves to
    ///   `to.head_oid` (best effort; see `crate::editor`).
    /// - Ticket 16 (re-anchoring): every draft of the PR that isn't on `to` is re-anchored onto
    ///   it (best effort; see `crate::drafts`). Returns what that did, for the move summary.
    fn pinned_revision_moved(
        &self,
        repository_id: RepositoryId,
        number: u64,
        from: &RevisionInfo,
        to: &RevisionInfo,
    ) -> DraftsReanchored {
        self.managed_worktree_follows(repository_id, number, &to.head_oid);
        self.reanchor_drafts_after_move(repository_id, number, from, to)
    }
}
