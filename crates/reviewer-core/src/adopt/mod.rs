//! Adopting a pending review started on github.com (spec: user story 78; Implementation
//! Decisions › Publisher (pending review on GitHub); catalog operations R8, R10, W5; ticket 19).
//!
//! GitHub allows one pending review per user per PR, so a review you started on the website would
//! stand in the way of publishing from Reviewer. Instead of refusing, Reviewer adopts it: your
//! comments end up in one review.
//!
//! - **Detect.** [`Core::check_pending_review`] asks GitHub (R10) for your pending review on a
//!   followed PR. Sync runs it for every PR it finds changed, the review dialog when it opens, and
//!   publishing right before it writes ([`crate::publisher`]). A pending review this app started
//!   (the audit log has its W1) is never adopted: it's a leftover the publisher deletes.
//! - **Import.** Each comment that starts a thread becomes a draft marked imported
//!   ([`crate::Draft::imported`]). It is anchored with `reviewer-anchor` on the commit it was
//!   written against (the review's commit): exactly on a recorded revision with that head, or on
//!   that commit's own three-dot diff when it never was a recorded revision (the PR is fetched the
//!   way sync fetches when the commit isn't in the clone), or from the comment's diff hunk when the
//!   commit can't be read (force-pushed away before Reviewer saw it). A draft written elsewhere than
//!   the pinned revision is then re-anchored onto it by the drafts' re-anchoring (ticket 16):
//!   carried drafts are placed at once, probable and orphaned ones wait for triage like any draft
//!   after a move.
//! - **Replies** the review adds to existing threads become queued outbox replies (ticket 18,
//!   [`crate::outbox`]), sent inside the new review (W3).
//! - **Idempotent.** The adopted review's id and every imported comment's id are stored: checking
//!   again only imports comments added on the website since, and never brings back a draft or
//!   reply deleted here.
//! - **Gone.** When GitHub has no pending review of yours any more (deleted on the website), the
//!   adoption is released: what was imported stays, as ordinary drafts and replies. If the review
//!   was submitted there instead (R8 shows it under the same id), its comments are on GitHub now,
//!   so the copies that weren't edited here are removed rather than published twice.
//! - **Publish** ([`Core::replace_adopted_review`], from the publisher's R10 step): the adopted
//!   review is deleted (W5) right before W1, and what was imported goes out with the rest. If its
//!   comments changed since the last check (new ones imported now, or it was submitted on the
//!   website), the publish stops before writing anything, so the preview shows what changed. Once
//!   W5 went through, the adoption is released: a publish failing after that leaves the imported
//!   drafts and replies here, and its message says so.

mod store;

use std::collections::BTreeSet;

use reviewer_anchor::{Anchor, RevisionRef, RevisionView, Subject, ThreadLocation};
use reviewer_git as git;
use reviewer_github::{PendingReview, PrRef, RepoRef, ReviewComment, ReviewState, ReviewThread};
use serde::Serialize;

use crate::Core;
use crate::audit;
use crate::drafts::DraftId;
use crate::error::Result;
use crate::follow::{FollowedPr, RevisionInfo};
use crate::github::github_failure;
use crate::outbox::OutboxItemId;
use crate::publisher::{PublishError, PublishProgress, delete_pending};
use crate::registry::RepositoryId;

/// The revision number an imported draft is stored on when the commit it was written against
/// isn't a recorded revision of the PR (those count from 1). Like any draft off the pinned
/// revision, it is re-anchored onto it straight away.
const UNRECORDED: u32 = 0;

/// Your pending review on github.com, adopted on a followed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptedReview {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// Its node id on GitHub.
    pub review_id: String,
    /// The commit it was started at.
    pub commit_oid: Option<String>,
    /// Its summary as written on github.com (usually empty): publishing replaces it, so the review
    /// dialog offers it as the summary.
    pub body: String,
    /// How many comments it holds on GitHub (as of the last check): "(N comments)".
    pub comments: u32,
    /// Drafts imported from it that are still here.
    pub drafts: u32,
    /// Queued replies imported from it that are still here.
    pub replies: u32,
    pub adopted_at: String,
    /// When GitHub was last asked about it.
    pub checked_at: String,
}

/// What one check for your pending review did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingReviewCheck {
    /// The adopted review after the check; `None` when GitHub has none of yours.
    pub adopted: Option<AdoptedReview>,
    /// Drafts this check imported (comments starting a thread).
    pub imported_drafts: u32,
    /// Queued replies this check imported (comments on existing threads).
    pub imported_replies: u32,
    /// Of the imported drafts, those waiting for triage: written on another revision, and
    /// re-anchoring couldn't carry them over on its own.
    pub needs_triage: u32,
    /// The review adopted before isn't pending on GitHub any more: what was imported from it stays
    /// as ordinary drafts and replies.
    pub released: bool,
    /// It was submitted on github.com: imported drafts and replies that weren't edited here were
    /// removed, since their comments are on GitHub now.
    pub removed: u32,
}

impl PendingReviewCheck {
    fn imported(&self) -> u32 {
        self.imported_drafts + self.imported_replies
    }
}

/// The adopted review a publish deleted (W5) to replace it.
pub(crate) struct ReplacedReview {
    comments: u32,
}

impl ReplacedReview {
    /// A publish that failed after the adopted review was deleted: its message says that what was
    /// imported from it is still here.
    pub(crate) fn note(&self, error: PublishError) -> PublishError {
        let comments = match self.comments {
            0 => String::new(),
            1 => " Its comment is".to_owned(),
            n => format!(" Its {n} comments are"),
        };
        let note = if comments.is_empty() {
            " Your pending review from github.com was already deleted to make way for this one; it held no comments, so nothing is lost.".to_owned()
        } else {
            format!(
                " Your pending review from github.com was already deleted to make way for this one.{comments} still here as drafts and queued replies, so nothing is lost."
            )
        };
        match error {
            PublishError::Failed { message } => PublishError::Failed {
                message: message + &note,
            },
            PublishError::RollbackFailed { message } => PublishError::RollbackFailed {
                message: message + &note,
            },
            PublishError::Unconfirmed { message } => PublishError::Unconfirmed {
                message: message + &note,
            },
            other => other,
        }
    }
}

/// Something to import, as stored.
pub(super) enum Import<'a> {
    /// A comment starting a thread: a draft on revision `revision`, at `anchor`.
    Draft {
        comment_id: &'a str,
        revision: u32,
        anchor: Box<Anchor>,
        body: &'a str,
    },
    /// A reply to an existing thread: a queued outbox reply.
    Reply {
        comment_id: &'a str,
        thread_id: &'a str,
        body: &'a str,
    },
}

/// What one import stored.
#[derive(Default)]
pub(super) struct Imported {
    pub drafts: Vec<DraftId>,
    pub replies: Vec<OutboxItemId>,
}

impl Core {
    /// Your pending review on github.com adopted on a followed PR, as of the last check (from this
    /// machine; works offline). `None` when there's none.
    pub fn adopted_review(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Option<AdoptedReview>> {
        self.followed_pull_request(repository_id, number)?;
        self.store
            .with(|conn| store::load(conn, repository_id, number))
    }

    /// Asks GitHub for your pending review on a followed PR (R10) and adopts it: see the module
    /// docs. Needs GitHub; writes nothing there.
    pub fn check_pending_review(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<PendingReviewCheck> {
        let repository = self.repository(repository_id)?;
        let pr = RepoRef::new(&repository.owner, &repository.name).pr(number);
        let pending = self
            .github
            .pending_review(&pr)
            .map_err(|error| github_failure("check for your pending review on GitHub", &error))?;
        self.adopt(repository_id, &pr, pending.as_ref())
    }

    /// The publisher's R10 step when the pending review there (if any) isn't a leftover of this
    /// app's: see the module docs. `planned` holds the drafts and outbox items the publish sends.
    /// Returns the adopted review it deleted (W5), if there was one.
    pub(crate) fn replace_adopted_review(
        &self,
        repository_id: RepositoryId,
        pr: &PrRef,
        pending: Option<&PendingReview>,
        planned: &(Vec<DraftId>, Vec<OutboxItemId>),
        progress: &mut dyn FnMut(PublishProgress),
    ) -> Result<Option<ReplacedReview>, PublishError> {
        let number = pr.number;
        let check = self.adopt(repository_id, pr, pending)?;
        // Imported but not in this publish: a check running alongside got there first.
        let (drafts, replies) = self
            .store
            .with(|conn| store::imported_here(conn, repository_id, number))?;
        let unplanned = drafts.iter().filter(|id| !planned.0.contains(id)).count()
            + replies.iter().filter(|id| !planned.1.contains(id)).count();
        if check.imported() > 0 || check.removed > 0 || unplanned > 0 {
            return Err(PublishError::PendingReviewChanged {
                message: changed_message(number, &check, unplanned as u32),
            });
        }
        let Some(adopted) = check.adopted else {
            return Ok(None);
        };
        progress(PublishProgress::Replacing);
        delete_pending(self.github.as_ref(), pr, &adopted.review_id).map_err(|error| {
            PublishError::Failed {
                message: format!(
                    "Couldn't replace your pending review from github.com on #{number} ({error}). Nothing new was sent, and your drafts are kept: try again in a moment."
                ),
            }
        })?;
        // Gone from GitHub: what was imported from it goes out with this review, and stays here as
        // ordinary drafts and replies if the publish fails. The next check would release it
        // anyway, so a storage failure here changes nothing.
        let _ = self
            .store
            .with(|conn| store::release(conn, repository_id, number, &adopted.review_id, false));
        Ok(Some(ReplacedReview {
            comments: adopted.comments,
        }))
    }

    /// Adopts `pending` (R10's answer) on PR `pr`: releases a review adopted before that isn't
    /// pending any more, then imports what's new.
    fn adopt(
        &self,
        repository_id: RepositoryId,
        pr: &PrRef,
        pending: Option<&PendingReview>,
    ) -> Result<PendingReviewCheck> {
        let number = pr.number;
        let followed = self.followed_pull_request(repository_id, number)?;
        // One this app started is a leftover of a publish, which the publisher deletes.
        let pending = match pending {
            Some(review)
                if self
                    .store
                    .with(|conn| audit::started_here(conn, &review.id))? =>
            {
                None
            }
            other => other,
        };
        let mut check = PendingReviewCheck::default();
        if let Some(adopted) = self.adopted_review(repository_id, number)?
            && pending.is_none_or(|review| review.id != adopted.review_id)
        {
            check.removed = self.release_gone(repository_id, pr, &adopted)?;
            check.released = true;
        }
        if let Some(pending) = pending {
            self.import(repository_id, &followed, pending, &mut check)?;
        }
        check.adopted = self.adopted_review(repository_id, number)?;
        Ok(check)
    }

    /// The adopted review isn't pending on GitHub any more. Deleted on the website: what was
    /// imported stays as ordinary drafts and replies. Submitted there (R8 still shows it, under the
    /// same id): the copies of its comments that weren't edited here are removed, since they're on
    /// GitHub now. Returns how many were removed.
    fn release_gone(
        &self,
        repository_id: RepositoryId,
        pr: &PrRef,
        adopted: &AdoptedReview,
    ) -> Result<u32> {
        // If GitHub can't say, nothing is removed: a duplicate beats a lost comment.
        let submitted = self.github.reviews(pr).is_ok_and(|reviews| {
            reviews.iter().any(|review| {
                review.id == adopted.review_id && review.state != ReviewState::Pending
            })
        });
        self.store.with(|conn| {
            store::release(
                conn,
                repository_id,
                pr.number,
                &adopted.review_id,
                submitted,
            )
        })
    }

    /// Adopts `pending` and imports its comments that weren't imported yet.
    fn import(
        &self,
        repository_id: RepositoryId,
        followed: &FollowedPr,
        pending: &PendingReview,
        check: &mut PendingReviewCheck,
    ) -> Result<()> {
        let number = followed.number;
        let comments = (pending.new_threads().count() + pending.replies().count()) as u32;
        let seen = self.store.with(|conn| {
            store::adopt(conn, repository_id, number, pending, comments)?;
            store::imported_comments(conn, repository_id, number)
        })?;
        let threads: Vec<&ReviewThread> = pending
            .new_threads()
            .filter(|thread| {
                thread
                    .comments
                    .first()
                    .is_some_and(|first| !seen.contains(&first.id))
            })
            .collect();
        let replies: Vec<(&ReviewThread, &ReviewComment)> = pending
            .replies()
            .filter(|(_, reply)| !seen.contains(&reply.id))
            .collect();
        if threads.is_empty() && replies.is_empty() {
            return Ok(());
        }

        let anchors = if threads.is_empty() {
            Vec::new()
        } else {
            self.source_anchors(repository_id, followed, pending, &threads)?
        };
        let mut imports = Vec::with_capacity(threads.len() + replies.len());
        for (thread, (revision, anchor)) in threads.iter().zip(anchors) {
            let first = &thread.comments[0];
            imports.push(Import::Draft {
                comment_id: &first.id,
                revision,
                anchor: Box::new(anchor),
                body: body_of(first),
            });
        }
        for (thread, reply) in &replies {
            imports.push(Import::Reply {
                comment_id: &reply.id,
                thread_id: &thread.id,
                body: body_of(reply),
            });
        }
        let imported = self
            .store
            .with(|conn| store::insert(conn, repository_id, number, &imports))?;

        // Drafts written elsewhere than the pinned revision move onto it as after a move: carried
        // ones at once, the others wait for triage. Best effort, as after a move: whatever isn't
        // re-anchored now is when triage opens.
        let pinned = &followed.pinned_revision;
        let moving: Vec<_> = imported
            .drafts
            .iter()
            .filter_map(|id| self.draft(*id).ok())
            .filter(|draft| draft.needs_triage)
            .collect();
        if !moving.is_empty() {
            let _ = self.reanchor_drafts(repository_id, number, pinned, &moving, None);
        }
        check.imported_drafts = imported.drafts.len() as u32;
        check.imported_replies = imported.replies.len() as u32;
        check.needs_triage = imported
            .drafts
            .iter()
            .filter(|id| self.draft(**id).is_ok_and(|draft| draft.needs_triage))
            .count() as u32;
        Ok(())
    }

    /// Where each of `threads` was written: the revision to store its draft on
    /// ([`UNRECORDED`] for a commit that isn't a recorded revision) and its anchor there.
    fn source_anchors(
        &self,
        repository_id: RepositoryId,
        followed: &FollowedPr,
        pending: &PendingReview,
        threads: &[&ReviewThread],
    ) -> Result<Vec<(u32, Anchor)>> {
        let pinned = &followed.pinned_revision;
        let locations: Vec<ThreadLocation> = threads
            .iter()
            .map(|thread| {
                let mut location = ThreadLocation::from(*thread);
                if location.original_commit.is_none() {
                    location.original_commit = pending.commit_oid.clone();
                }
                location
            })
            .collect();
        let commits: BTreeSet<String> = locations
            .iter()
            .flat_map(|location| [&location.original_commit, &location.commit])
            .flatten()
            .map(|commit| commit.to_ascii_lowercase())
            .collect();

        // The pinned revision, plus every commit the comments were written on: a recorded
        // revision with that head, or the commit's own diff.
        let repo = self.open_git_repo(repository_id)?;
        let recorded = self.pull_request_revisions(repository_id, followed.number)?;
        let mut sources = vec![pinned.clone()];
        let mut fetched = false;
        for commit in &commits {
            if pinned.head_oid.eq_ignore_ascii_case(commit) {
                continue;
            }
            if let Some(info) = recorded
                .iter()
                .rev()
                .find(|info| info.head_oid.eq_ignore_ascii_case(commit))
            {
                sources.push(info.clone());
                continue;
            }
            let Ok(oid) = git::Oid::new(commit) else {
                continue;
            };
            if !fetched && !repo.has_commit(&oid).unwrap_or(false) {
                fetched = true;
                self.fetch_for_import(&repo, followed);
            }
            if let Some(info) = unrecorded(&repo, pinned, &oid) {
                sources.push(info);
            }
        }

        let mut loaded = Vec::with_capacity(sources.len());
        for info in &sources {
            let mut revision = match self.load_revision(repository_id, info) {
                Ok(revision) => revision,
                // Its commits are gone from the clone: those comments fall back to their diff hunks.
                Err(_) if info.number != pinned.number => continue,
                Err(error) => return Err(error),
            };
            let requests: Vec<_> = locations
                .iter()
                .filter(|location| written_on(location, &info.head_oid))
                .flat_map(|location| location.texts_needed(&revision.diff.files))
                .collect();
            revision.read(&repo, requests)?;
            loaded.push(revision);
        }
        let views: Vec<RevisionView<'_>> = loaded.iter().map(|revision| revision.view()).collect();
        Ok(locations
            .iter()
            .map(|location| {
                let anchor = location
                    .source_anchor(&views)
                    .unwrap_or_else(|| file_anchor(location));
                // Captured on a recorded revision, its id is that revision's number.
                let revision = anchor.revision.id.parse().unwrap_or(UNRECORDED);
                (revision, anchor)
            })
            .collect())
    }

    /// Brings the PR's current commits into the clone the way sync fetches them (into
    /// `refs/reviewer/pr/<N>/…`), for a comment written on a commit the clone doesn't have yet.
    /// Best effort: a commit force-pushed away isn't fetched this way, and such a comment is
    /// anchored from its diff hunk instead.
    fn fetch_for_import(&self, repo: &git::Repo, followed: &FollowedPr) {
        let Ok(repository) = self.repository(followed.repository_id) else {
            return;
        };
        // Refs of one PR change with its rows, never half-way through an unfollow.
        let _guard = self.follow_guard();
        if self
            .followed_pull_request(followed.repository_id, followed.number)
            .is_err()
        {
            return;
        }
        let _ = repo.fetch_pr(
            &repository.remote_name,
            followed.number,
            &followed.base_ref_name,
        );
    }
}

/// Commit `oid`, which isn't a recorded revision, as a revision of its own: its three-dot diff
/// against the pinned revision's base (what GitHub showed when the comment was written, unless
/// the base moved since). `None` when the commit isn't in the clone.
fn unrecorded(repo: &git::Repo, pinned: &RevisionInfo, oid: &git::Oid) -> Option<RevisionInfo> {
    if !repo.has_commit(oid).ok()? {
        return None;
    }
    let base = git::Oid::new(&pinned.base_oid).ok()?;
    let merge_base = repo.merge_base(&base, oid).ok()?;
    Some(RevisionInfo {
        number: UNRECORDED,
        head_oid: oid.to_string(),
        base_oid: pinned.base_oid.clone(),
        merge_base_oid: merge_base.to_string(),
        base_ref_name: pinned.base_ref_name.clone(),
        fetched_at: String::new(),
    })
}

/// Whether a comment was written on (or GitHub positions it on) commit `head`.
fn written_on(location: &ThreadLocation, head: &str) -> bool {
    [&location.commit, &location.original_commit]
        .into_iter()
        .flatten()
        .any(|commit| commit.eq_ignore_ascii_case(head))
}

/// The whole file, when not even the diff hunk says where a comment was: re-anchoring then finds
/// the file, or orphans it for triage.
fn file_anchor(location: &ThreadLocation) -> Anchor {
    let commit = location
        .original_commit
        .clone()
        .or_else(|| location.commit.clone())
        .unwrap_or_default();
    Anchor {
        revision: RevisionRef::new(UNRECORDED.to_string(), commit),
        old_path: Some(location.path.clone()),
        new_path: Some(location.path.clone()),
        file_in_diff: true,
        subject: Subject::File,
    }
}

/// A comment's text as a draft or reply keeps it.
fn body_of(comment: &ReviewComment) -> &str {
    let body = comment.body.trim_end();
    if body.trim().is_empty() {
        &comment.body
    } else {
        body
    }
}

/// Why a publish stopped because your pending review on github.com changed.
fn changed_message(number: u64, check: &PendingReviewCheck, unplanned: u32) -> String {
    let mut message = String::new();
    if check.removed > 0 {
        let copies = if check.removed == 1 {
            "the copy of 1 comment".to_owned()
        } else {
            format!("the copies of {} comments", check.removed)
        };
        message.push_str(&format!(
            "Your pending review on #{number} was submitted on github.com, so its comments are on GitHub already: Reviewer removed {copies} it had imported. "
        ));
    }
    // What this check imported isn't in the publish either: `unplanned` counts it too.
    let new = check.imported().max(unplanned);
    if new > 0 {
        let comments = if new == 1 {
            "1 new comment".to_owned()
        } else {
            format!("{new} new comments")
        };
        message.push_str(&format!(
            "Your pending review on #{number} on github.com had {comments}, imported now."
        ));
        match check.needs_triage {
            0 => message.push(' '),
            1 => message.push_str(" 1 needs triage: it was written on another revision. "),
            n => message.push_str(&format!(
                " {n} need triage: they were written on another revision. "
            )),
        }
    }
    message.push_str("Nothing was sent: look your review over again, then publish.");
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_review_says_what_changed() {
        let check = PendingReviewCheck {
            imported_drafts: 1,
            imported_replies: 1,
            needs_triage: 1,
            ..PendingReviewCheck::default()
        };
        assert_eq!(
            changed_message(7, &check, 0),
            "Your pending review on #7 on github.com had 2 new comments, imported now. 1 needs triage: it was written on another revision. Nothing was sent: look your review over again, then publish."
        );
        let check = PendingReviewCheck {
            removed: 1,
            ..PendingReviewCheck::default()
        };
        assert_eq!(
            changed_message(7, &check, 0),
            "Your pending review on #7 was submitted on github.com, so its comments are on GitHub already: Reviewer removed the copy of 1 comment it had imported. Nothing was sent: look your review over again, then publish."
        );
    }
}
