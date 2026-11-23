//! Sync and new revisions (spec: user stories 12, 13, 15–17, 22, 24, 187; Implementation
//! Decisions › Sync engine, Revision tracker, Git store (cleanup); catalog operations R5, R6,
//! R13).
//!
//! One sync:
//! 1. polls every followed PR whose refs are still kept with **one** aliased GraphQL query (R5);
//! 2. for each PR whose head, base, base branch, state or `updatedAt` differ from what is stored,
//!    reloads its details (R6), conversation (R8, R9) and review threads (R7). When the head,
//!    base or base branch of an open PR moved, it also fetches the PR into
//!    `refs/reviewer/pr/<N>/` and records the next revision (`refs/reviewer/pr/<N>/rev/<n>`), so
//!    earlier revisions stay readable after a force-push. It then checks for your pending review
//!    on the PR (R10) and adopts it ([`crate::adopt`], ticket 19);
//! 3. when one PR is refreshed ([`Core::sync_followed_pull_request`]: its header's Refresh, ⌘R,
//!    after publishing), downloads the images and videos its comments link that aren't on this
//!    machine yet (R13, then each file from its signed link; [`crate::attachments`]). The
//!    background sync of every followed PR downloads none: attachments come with following a PR
//!    and with refreshing it. Best effort: it never fails the sync or adds a problem;
//! 4. unfollows PRs merged or closed at least [`UNFOLLOW_AFTER_HOURS`] hours ago, as Unfollow
//!    does (managed worktree, refs and everything stored about them go), unless unfinished work
//!    holds them: unpublished drafts or outbox items. They no longer show in the PR lists, so they
//!    don't linger in the sidebar either;
//! 5. deletes the refs of the merged or closed PRs that stayed (for their drafts or outbox) at
//!    least [`REFS_KEPT_DAYS`] days ago, keeping their stored data, marked
//!    ([`crate::FollowedPr::refs_deleted_at`]).
//!
//! Nothing else is fetched: a PR the poll shows unchanged costs nothing but its alias (once, a
//! PR followed before review threads were cached also gets its threads).
//!
//! Being offline is a normal state, not an error: the sync reports [`SyncStatus::Offline`] and
//! changes nothing. The pinned revision never changes here; moving to a newer revision is the
//! reviewer's decision. [`Core::newer_revision`] has the banner data for a newer revision.
//!
//! The caller decides when to sync (the app: a background loop every few minutes, and "Sync
//! now"). Syncs never overlap: a second call waits for the running one to finish.

mod newer;
mod store;
mod time;

pub(crate) use store::{followed_pr_id, latest_heads};
pub(crate) use time::rfc3339;

pub use newer::NewerRevision;

use std::sync::atomic::Ordering;
use std::time::SystemTime;

use reviewer_git::{Repo, Revision};
use reviewer_github::{Error as GitHubError, PrSnapshot};
use serde::Serialize;

use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::{PrState, first_line, git_store_failure, looks_offline};
use crate::github::github_failure;
use crate::registry::{Repository, RepositoryId};

use store::{NewRevision, Target};

/// How many hours after it was merged or closed a PR is unfollowed, when no unpublished drafts or
/// outbox items hold it.
pub const UNFOLLOW_AFTER_HOURS: u32 = 24;

/// How many days a merged or closed PR that stays followed (for its drafts or outbox) keeps its
/// refs (`refs/reviewer/pr/<N>/…`) in the clone.
pub const REFS_KEPT_DAYS: u32 = 14;

/// The outcome of one sync, for the UI: whether GitHub answered, and what changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub status: SyncStatus,
    /// Why GitHub couldn't be asked, for the user (`Offline` and `Failed` only).
    pub message: Option<String>,
    /// When this sync ran (UTC, RFC 3339).
    pub ran_at: String,
    /// The most recent time a followed PR was synced (by this sync, or an earlier one when this
    /// one couldn't reach GitHub). `None` with no followed PRs.
    pub last_synced_at: Option<String>,
    /// How many followed PRs were polled.
    pub checked: usize,
    /// PRs where something changed, and what.
    pub updated: Vec<SyncedPr>,
    /// PRs that couldn't be synced this time. Nothing was stored for them; the next sync tries
    /// again.
    pub problems: Vec<SyncProblem>,
    /// PRs unfollowed because they were merged or closed at least [`UNFOLLOW_AFTER_HOURS`] hours
    /// ago with no unfinished work on them.
    pub unfollowed: Vec<FollowedPrId>,
    /// PRs whose refs were deleted because they were merged or closed at least
    /// [`REFS_KEPT_DAYS`] days ago.
    pub refs_deleted: Vec<FollowedPrId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncStatus {
    /// GitHub answered the poll.
    Online,
    /// GitHub can't be reached. Nothing changed; everything on this machine still works.
    Offline,
    /// GitHub answered with an error (not logged in, rate limited…). Nothing changed.
    Failed,
    /// There was nothing to poll (no followed PRs with refs), so GitHub wasn't asked.
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowedPrId {
    pub repository_id: RepositoryId,
    pub number: u64,
}

/// A followed PR where the sync found something new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedPr {
    pub repository_id: RepositoryId,
    pub number: u64,
    pub state: PrState,
    /// The revision this sync recorded, when the head or base moved.
    pub new_revision: Option<u32>,
}

/// A followed PR the sync couldn't bring up to date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProblem {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// For the user.
    pub message: String,
}

impl Core {
    /// Brings every followed PR up to date with GitHub and the clone's remote, now. See the
    /// module docs. Fails only when local storage fails; GitHub being unreachable is reported in
    /// the [`SyncReport`].
    pub fn sync_followed_pull_requests(&self) -> Result<SyncReport> {
        self.sync_followed_pull_requests_at(SystemTime::now())
    }

    /// [`Core::sync_followed_pull_requests`] as if the clock said `now`: it decides which merged
    /// or closed PRs are old enough to lose their refs, and is stored as the sync time.
    pub fn sync_followed_pull_requests_at(&self, now: SystemTime) -> Result<SyncReport> {
        self.sync_at(now, None)
    }

    /// Brings one followed PR up to date now, whether or not the poll shows it changed (GitHub's
    /// `updatedAt` can lag a write): after publishing a review, so its threads, conversation and
    /// review status show at once. Polls only this PR (R5), then reads it as a changed PR is
    /// read; nothing else is synced and no refs are deleted.
    pub fn sync_followed_pull_request(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<SyncReport> {
        self.sync_at(SystemTime::now(), Some((repository_id, number)))
    }

    /// [`Core::sync_followed_pull_request`] as if the clock said `now` (when attachments that
    /// failed are tried again).
    pub fn sync_followed_pull_request_at(
        &self,
        repository_id: RepositoryId,
        number: u64,
        now: SystemTime,
    ) -> Result<SyncReport> {
        self.sync_at(now, Some((repository_id, number)))
    }

    /// Every followed PR, or (`only`) one, always read in full.
    fn sync_at(&self, now: SystemTime, only: Option<(RepositoryId, u64)>) -> Result<SyncReport> {
        let _sync = self
            .sync_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let clock = now;
        let now = time::rfc3339(now);
        let mut report = SyncReport {
            status: SyncStatus::Idle,
            message: None,
            ran_at: now.clone(),
            last_synced_at: None,
            checked: 0,
            updated: Vec::new(),
            problems: Vec::new(),
            unfollowed: Vec::new(),
            refs_deleted: Vec::new(),
        };

        let mut targets = self.store.with(|conn| store::targets(conn))?;
        if let Some((repository_id, number)) = only {
            targets
                .retain(|target| target.repository_id == repository_id && target.number == number);
        }
        if !targets.is_empty() {
            let prs: Vec<_> = targets.iter().map(Target::pr_ref).collect();
            let polls = match self.github.poll_pull_requests(&prs) {
                Ok(polls) => polls,
                Err(error) => {
                    report.status = if error.is_offline() {
                        SyncStatus::Offline
                    } else {
                        SyncStatus::Failed
                    };
                    report.message = Some(poll_failure(&error));
                    report.last_synced_at = self.store.with(|conn| store::last_synced_at(conn))?;
                    return Ok(report);
                }
            };
            report.status = SyncStatus::Online;
            report.checked = targets.len();

            let mut unchanged = Vec::new();
            // PRs GitHub answered for (refreshing one PR: its attachments are checked once it's
            // up to date).
            let mut polled = Vec::new();
            // PRs followed before review threads were cached get theirs now, changed or not.
            let without_threads = self
                .store
                .with(|conn| crate::threads::never_fetched(conn))?;
            // Results come back in request order.
            for (target, poll) in targets.iter().zip(polls) {
                let Some(snapshot) = poll.snapshot else {
                    report.problems.push(problem(
                        target.repository_id,
                        target.number,
                        format!(
                            "GitHub doesn't show PR #{} of {}/{} any more: it was deleted, or your `gh` login lost access to it.",
                            target.number, target.owner, target.name
                        ),
                    ));
                    continue;
                };
                polled.push(target.followed_pr_id);
                if only.is_none() && target.seen.matches(&snapshot) {
                    unchanged.push(target.followed_pr_id);
                    // PRs synced before the review status was read get it now (R6, once).
                    if !target.review_status_known
                        && let Err(error) = self.refresh_details(target)
                    {
                        report.problems.push(problem(
                            target.repository_id,
                            target.number,
                            error.to_string(),
                        ));
                    }
                    if without_threads.contains(&target.followed_pr_id)
                        && let Err(error) =
                            self.fetch_threads(&target.pr_ref()).and_then(|threads| {
                                self.save_threads(
                                    target.repository_id,
                                    target.number,
                                    &threads,
                                    &now,
                                )
                            })
                    {
                        report.problems.push(problem(
                            target.repository_id,
                            target.number,
                            error.to_string(),
                        ));
                    }
                    continue;
                }
                match self.sync_changed(target, &snapshot, &now) {
                    Ok(Some(synced)) => {
                        // Your pending review on github.com, adopted (ticket 19, `crate::adopt`).
                        if let Err(error) =
                            self.check_pending_review(target.repository_id, target.number)
                        {
                            report.problems.push(problem(
                                target.repository_id,
                                target.number,
                                error.to_string(),
                            ));
                        }
                        report.updated.push(synced);
                    }
                    // Unfollowed while the sync ran.
                    Ok(None) => {}
                    Err(error) => report.problems.push(problem(
                        target.repository_id,
                        target.number,
                        error.to_string(),
                    )),
                }
            }
            self.store
                .with(|conn| store::mark_synced(conn, &unchanged, &now))?;
            // Refreshing one PR brings its attachments; the background sync leaves them to
            // following and refreshing. Best effort: what failed is recorded per attachment.
            if only.is_some() {
                let _ = self.cache_attachments(&polled, clock);
            }
        }
        // Also when nothing was polled: PRs whose refs are gone aren't, but can be unfollowed.
        if only.is_none() {
            report.unfollowed = self.unfollow_finished(&now, &mut report.problems)?;
            report.refs_deleted = self.delete_expired_refs(&now, &mut report.problems)?;
            // The attachments only unfollowed PRs linked; and once after the app starts.
            let first = !self.attachments.swept.swap(true, Ordering::Relaxed);
            if first || !report.unfollowed.is_empty() {
                self.sweep_attachments_quietly();
            }
        }
        report.last_synced_at = self.store.with(|conn| store::last_synced_at(conn))?;
        Ok(report)
    }

    /// Reads and stores a PR's details (R6) again, nothing else.
    fn refresh_details(&self, target: &Target) -> Result<()> {
        let number = target.number;
        let details = self
            .github
            .pull_request_details(&target.pr_ref())
            .map_err(|error| github_failure(&format!("sync PR #{number}"), &error))?;
        let _guard = self.follow_guard();
        let still_followed = self
            .store
            .with(|conn| store::followed_pr_id(conn, target.repository_id, number))?;
        if still_followed == Some(target.followed_pr_id) {
            self.store
                .with(|conn| crate::follow::save_details(conn, target.followed_pr_id, &details))?;
        }
        Ok(())
    }

    /// Brings one PR that the poll shows changed up to date. `None` if it was unfollowed
    /// meanwhile. On failure nothing is stored, so the next sync tries again.
    fn sync_changed(
        &self,
        target: &Target,
        snapshot: &PrSnapshot,
        now: &str,
    ) -> Result<Option<SyncedPr>> {
        let number = target.number;
        let details = self
            .github
            .pull_request_details(&target.pr_ref())
            .map_err(|error| github_failure(&format!("sync PR #{number}"), &error))?;
        // The PR changed, so its conversation (R8, R9) and review threads (R7) may have.
        let conversation = self.fetch_conversation(&target.pr_ref())?;
        let threads = self.fetch_threads(&target.pr_ref())?;
        let state = PrState::from(&details);
        let base_ref_name = details.summary.base_ref_name.as_str();

        // Refs and rows of one PR change together, never half-way through an unfollow.
        let _guard = self.follow_guard();
        let still_followed = self
            .store
            .with(|conn| store::followed_pr_id(conn, target.repository_id, number))?;
        if still_followed != Some(target.followed_pr_id) {
            return Ok(None);
        }

        // A merged or closed PR keeps the revisions it has: there's nothing left to review.
        let mut recorded: Option<(u32, Revision)> = None;
        if target.seen.git_moved(snapshot) && state == PrState::Open {
            let repository = self.repository(target.repository_id)?;
            let repo = self.open_git_repo_of(&repository)?;
            let fetched = repo
                .fetch_pr(&repository.remote_name, number, base_ref_name)
                .map_err(|error| fetch_failure(&repository, number, error))?;
            let latest = self
                .store
                .with(|conn| store::latest_revision(conn, target.followed_pr_id))?;
            if latest.differs(&fetched, base_ref_name) {
                let next = next_revision_number(&repo, number, latest.number, &fetched)
                    .and_then(|next| {
                        repo.record_revision(number, next, &fetched)?;
                        Ok(next)
                    })
                    .map_err(|error| git_store_failure(&repository, error))?;
                recorded = Some((next, fetched));
            }
        }

        let new = recorded.as_ref().map(|(number, revision)| NewRevision {
            number: *number,
            revision,
            base_ref_name,
        });
        // Stored first: if recording fails, the next poll still sees the PR as changed.
        self.save_conversation(target.repository_id, number, &conversation, now)?;
        self.save_threads(target.repository_id, number, &threads, now)?;
        self.store
            .with(|conn| store::record(conn, target.followed_pr_id, &details, new, now))?;
        Ok(Some(SyncedPr {
            repository_id: target.repository_id,
            number,
            state,
            new_revision: recorded.map(|(number, _)| number),
        }))
    }

    /// Unfollows PRs merged or closed at least [`UNFOLLOW_AFTER_HOURS`] hours before `now` that
    /// hold no unpublished drafts or outbox items, as [`Core::unfollow_pull_request`] does: their
    /// managed worktree, refs and stored data go. A PR whose refs can't be deleted stays followed
    /// and is reported; the next sync tries again.
    fn unfollow_finished(
        &self,
        now: &str,
        problems: &mut Vec<SyncProblem>,
    ) -> Result<Vec<FollowedPrId>> {
        let finished = self
            .store
            .with(|conn| store::finished(conn, now, UNFOLLOW_AFTER_HOURS))?;
        let mut unfollowed = Vec::new();
        for pr in finished {
            let _guard = self.follow_guard();
            let still_followed = self
                .store
                .with(|conn| store::followed_pr_id(conn, pr.repository_id, pr.number))?;
            if still_followed != Some(pr.followed_pr_id) {
                continue;
            }
            let cleaned = self.repository(pr.repository_id).and_then(|repository| {
                self.remove_managed_worktree(&repository, pr.number);
                self.delete_pr_refs(&repository, pr.number)
            });
            if let Err(error) = cleaned {
                problems.push(problem(
                    pr.repository_id,
                    pr.number,
                    format!(
                        "Couldn't unfollow PR #{} (merged or closed over a day ago): {error}",
                        pr.number
                    ),
                ));
                continue;
            }
            // A draft or outbox item written meanwhile keeps the PR: it stays, without its refs.
            if self
                .store
                .with(|conn| store::delete_finished(conn, pr.followed_pr_id))?
            {
                unfollowed.push(FollowedPrId {
                    repository_id: pr.repository_id,
                    number: pr.number,
                });
            } else {
                self.store
                    .with(|conn| store::mark_refs_deleted(conn, pr.followed_pr_id, now))?;
            }
        }
        Ok(unfollowed)
    }

    /// Deletes the refs of PRs merged or closed at least [`REFS_KEPT_DAYS`] days before `now`,
    /// and marks them. Their stored data stays.
    fn delete_expired_refs(
        &self,
        now: &str,
        problems: &mut Vec<SyncProblem>,
    ) -> Result<Vec<FollowedPrId>> {
        let expired = self
            .store
            .with(|conn| store::expired(conn, now, REFS_KEPT_DAYS))?;
        let mut deleted = Vec::new();
        for pr in expired {
            let _guard = self.follow_guard();
            let still_followed = self
                .store
                .with(|conn| store::followed_pr_id(conn, pr.repository_id, pr.number))?;
            if still_followed != Some(pr.followed_pr_id) {
                continue;
            }
            let cleaned = self
                .repository(pr.repository_id)
                .and_then(|repository| self.delete_pr_refs(&repository, pr.number));
            match cleaned {
                Ok(()) => {
                    self.store
                        .with(|conn| store::mark_refs_deleted(conn, pr.followed_pr_id, now))?;
                    deleted.push(FollowedPrId {
                        repository_id: pr.repository_id,
                        number: pr.number,
                    });
                }
                Err(error) => problems.push(problem(
                    pr.repository_id,
                    pr.number,
                    format!(
                        "Couldn't delete the refs of PR #{} (merged or closed {REFS_KEPT_DAYS} days ago): {error}",
                        pr.number
                    ),
                )),
            }
        }
        Ok(deleted)
    }
}

/// The number for a revision recorded after revision `latest`: normally `latest + 1`. A revision
/// ref above the latest stored revision is left over from a sync that recorded it but couldn't
/// store it. It is reused when it holds the same head, and skipped otherwise, since revision refs
/// are immutable.
fn next_revision_number(
    repo: &Repo,
    pr: u64,
    latest: u32,
    revision: &Revision,
) -> reviewer_git::Result<u32> {
    let mut next = latest + 1;
    // By number, ascending.
    for (number, head) in repo.revision_refs(pr)? {
        if number < next {
            continue;
        }
        if number == next && head == revision.head {
            return Ok(next);
        }
        next = number + 1;
    }
    Ok(next)
}

fn problem(repository_id: RepositoryId, number: u64, message: String) -> SyncProblem {
    SyncProblem {
        repository_id,
        number,
        message,
    }
}

/// Why the poll failed, for the sidebar.
fn poll_failure(error: &GitHubError) -> String {
    if error.is_offline() {
        "GitHub can't be reached. Everything on this machine still works; followed PRs sync once you're back online.".into()
    } else {
        github_failure("sync followed PRs", error).to_string()
    }
}

fn fetch_failure(repository: &Repository, number: u64, error: reviewer_git::Error) -> CoreError {
    match error {
        reviewer_git::Error::Fetch { remote, stderr } if looks_offline(&stderr) => {
            CoreError::Offline {
                message: format!(
                    "Couldn't reach `{remote}` ({}) to fetch PR #{number}'s new commits; the next sync tries again. ({})",
                    repository.remote_url,
                    first_line(&stderr)
                ),
            }
        }
        reviewer_git::Error::Fetch { remote, stderr } => CoreError::FetchFailed {
            message: format!(
                "Couldn't fetch PR #{number}'s new commits from `{remote}`: {}.",
                first_line(&stderr)
            ),
        },
        reviewer_git::Error::UnknownRemote(remote) => CoreError::FetchFailed {
            message: format!(
                "The clone of {} has no remote named `{remote}` any more, so PR #{number} can't be synced. Remove {} from Reviewer and add it again.",
                repository.full_name, repository.full_name
            ),
        },
        error => git_store_failure(repository, error),
    }
}
