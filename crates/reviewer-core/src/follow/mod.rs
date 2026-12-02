//! Followed PRs (spec: user stories 8, 10, 14, 18–20; Implementation Decisions › Git store and
//! Revision tracker; catalog operation R6).
//!
//! Following a PR fetches its head and base into `refs/reviewer/pr/<N>/…` inside the clone,
//! with the clone's own remote configuration, records **revision 1** as (head, base,
//! merge-base), pins the review to it and caches the PR details, so the PR can be reviewed
//! offline. Nothing is ever checked out. Unfollowing deletes the PR's refs and local data.
//!
//! `pull_request_revisions` holds every observed revision, numbered per PR, and
//! `followed_pull_requests.pinned_revision` names the pinned one. Sync ([`crate::sync`]) records
//! revision 2+ with [`store::insert_revision`] and refreshes details with
//! [`store::save_details`]; the pinned revision only changes when the reviewer moves it
//! ([`Core::move_to_revision`], in `moving`).

mod moving;
mod store;

pub use moving::MoveReport;

pub(crate) use store::{followed_numbers, insert_revision, save_details};

use std::sync::MutexGuard;

use reviewer_git::{Oid, Repo, Revision};
use reviewer_github::{PullRequestDetails, RepoRef, ReviewStatus};
use serde::Serialize;

use crate::Core;
use crate::error::{CoreError, Result};
use crate::github::github_failure;
use crate::pull_requests::PrAuthor;
use crate::registry::{Repository, RepositoryId};

/// A PR kept on this machine, as the sidebar and the PR header show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowedPr {
    pub repository_id: RepositoryId,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    /// `None` for a deleted account.
    pub author: Option<PrAuthor>,
    pub state: PrState,
    pub is_draft: bool,
    pub base_ref_name: String,
    pub head_ref_name: String,
    /// The head branch lives in a fork.
    pub is_cross_repository: bool,
    /// `owner/name` of the head repository (the fork, for cross-repository PRs). `None` when
    /// the fork was deleted.
    pub head_repository: Option<String>,
    pub head_repository_url: Option<String>,
    pub labels: Vec<PrLabel>,
    pub created_at: String,
    pub updated_at: String,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub followed_at: String,
    /// Last time the PR was fetched from GitHub and the clone's remote.
    pub last_synced_at: String,
    /// The revision the review is pinned to.
    pub pinned_revision: RevisionInfo,
    /// The newest recorded revision number (equal to the pinned one until a newer revision is
    /// fetched).
    pub latest_revision: u32,
    /// The newest recorded revision (the pinned one until a newer revision is fetched). The UI
    /// names revisions by their head commit, never by number.
    pub latest: RevisionInfo,
    /// A newer revision than the pinned one was fetched: the "new revision" badge. The pinned
    /// revision never changes on its own.
    pub has_new_revision: bool,
    /// When Reviewer deleted the PR's refs from the clone, 14 days after it was merged or closed
    /// (a merged or closed PR stays followed past a day only for its drafts or outbox; see
    /// [`crate::sync`]). Everything stored about it stays, but its commits may be gone from the
    /// clone.
    pub refs_deleted_at: Option<String>,
    /// Review thread comments that arrived since the PR was last opened, not counting your own:
    /// the "new replies" badge (see [`crate::threads`]).
    pub new_replies: u32,
    /// Unpublished drafts on the PR (see [`crate::drafts`]).
    pub drafts: u32,
    /// Drafts waiting for triage after the review moved to another revision: the "Resume triage
    /// (N)" entry (see [`Core::draft_triage`]).
    pub drafts_needing_triage: u32,
    /// Merged or closed with unpublished drafts: the warning in the list and the PR header, so
    /// the work isn't lost unnoticed.
    pub unpublished_drafts_warning: bool,
    /// Where it stands with its reviewers (the sidebar's mark); `None` until a sync reads it.
    pub review_status: Option<ReviewStatus>,
}

/// One observed state of a followed PR. Its diff is GitHub's three-dot diff:
/// `merge_base_oid` → `head_oid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionInfo {
    /// 1, 2, … per PR.
    pub number: u32,
    pub head_oid: String,
    pub base_oid: String,
    pub merge_base_oid: String,
    /// The PR's base branch when this revision was fetched.
    pub base_ref_name: String,
    pub fetched_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrLabel {
    pub name: String,
    /// Hex colour without `#`, as GitHub sends it.
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

impl Core {
    /// Follows PR `number` of a repository: fetches it into `refs/reviewer/pr/<N>/`, records
    /// and pins revision 1, and caches its details (R6). Following a followed PR returns it
    /// unchanged.
    ///
    /// Needs GitHub and the clone's remote. Offline, or when the fetch fails, it returns an
    /// error saying so and leaves nothing behind: no refs, no local data.
    pub fn follow_pull_request(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<FollowedPr> {
        let _guard = self.follow_guard();
        if let Some(followed) = self
            .store
            .with(|conn| store::load(conn, Some((repository_id, number))))?
            .pop()
        {
            return Ok(followed);
        }

        let repository = self.repository(repository_id)?;
        let pr = RepoRef::new(&repository.owner, &repository.name).pr(number);
        let details = self
            .github
            .pull_request_details(&pr)
            .map_err(|error| github_failure(&format!("follow PR #{number}"), &error))?;

        // The conversation (R8, R9) and the review threads (R7) are cached with the PR, so they
        // read offline.
        let conversation = self.fetch_conversation(&pr)?;
        let threads = self.fetch_threads(&pr)?;

        let repo = self.open_git_repo_of(&repository)?;
        // Refs of a PR that isn't followed belong to nothing (an interrupted follow, or a
        // database that was reset); start from a clean slate.
        repo.delete_pr_refs(number)
            .map_err(|error| git_store_failure(&repository, error))?;

        let followed = repo
            .fetch_pr(
                &repository.remote_name,
                number,
                &details.summary.base_ref_name,
            )
            .map_err(|error| fetch_failure(&repository, number, error))
            .and_then(|revision| {
                repo.record_revision(number, 1, &revision)
                    .map_err(|error| git_store_failure(&repository, error))?;
                self.store.with(|conn| {
                    store::insert_followed(conn, repository_id, &details, &revision)
                })?;
                let now = crate::sync::rfc3339(std::time::SystemTime::now());
                let saved = self
                    .save_conversation(repository_id, number, &conversation, &now)
                    .and_then(|()| self.save_threads(repository_id, number, &threads, &now));
                if saved.is_err() {
                    let _ = self
                        .store
                        .with(|conn| store::delete_followed(conn, repository_id, number));
                }
                saved
            });
        if let Err(error) = followed {
            // The fetch is atomic, but revision 1 or the database write may have failed after
            // it: never leave refs without a followed PR.
            let _ = repo.delete_pr_refs(number);
            return Err(error);
        }
        // The images and videos its comments link come with following it (R13, then each file;
        // see `crate::attachments`). Best effort: a failure is recorded per attachment and tried
        // again when the PR is refreshed; it never fails the follow.
        if let Ok(Some(id)) = self
            .store
            .with(|conn| crate::sync::followed_pr_id(conn, repository_id, number))
        {
            let _ = self.cache_attachments(&[id], std::time::SystemTime::now());
        }
        self.followed_pull_request(repository_id, number)
    }

    /// Stops following a PR: removes its managed worktree (see [`crate::editor`]), deletes its
    /// refs under `refs/reviewer/pr/<N>/` and everything stored about it. Unfollowing a PR that
    /// isn't followed only cleans up leftovers.
    pub fn unfollow_pull_request(&self, repository_id: RepositoryId, number: u64) -> Result<()> {
        let _guard = self.follow_guard();
        let repository = self.repository(repository_id)?;
        self.remove_managed_worktree(&repository, number);
        self.delete_pr_refs(&repository, number)?;
        self.store
            .with(|conn| store::delete_followed(conn, repository_id, number))?;
        // The attachments only this PR linked.
        self.sweep_attachments_quietly();
        Ok(())
    }

    /// Every followed PR, grouped by repository (`owner/repo` order), then by number.
    pub fn list_followed_pull_requests(&self) -> Result<Vec<FollowedPr>> {
        self.store.with(|conn| store::load(conn, None))
    }

    /// One followed PR, from this machine only (works offline).
    pub fn followed_pull_request(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<FollowedPr> {
        self.store
            .with(|conn| store::load(conn, Some((repository_id, number))))?
            .pop()
            .ok_or(CoreError::NotFollowed {
                repository_id,
                number,
            })
    }

    /// The revision a followed PR's review is pinned to, for git work on it (diffs, blob reads).
    /// Its commits are in the clone that [`Core::open_git_repo`] opens.
    pub fn pinned_revision(&self, repository_id: RepositoryId, number: u64) -> Result<Revision> {
        let pinned = self
            .followed_pull_request(repository_id, number)?
            .pinned_revision;
        git_revision(number, &pinned)
    }

    /// Every recorded revision of a followed PR, oldest first (from this machine; works offline).
    /// Revision `n`'s head is kept by `refs/reviewer/pr/<N>/rev/<n>`, so earlier revisions stay
    /// readable after a force-push.
    pub fn pull_request_revisions(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Vec<RevisionInfo>> {
        let revisions = self
            .store
            .with(|conn| store::revisions(conn, repository_id, number))?;
        if revisions.is_empty() {
            return Err(CoreError::NotFollowed {
                repository_id,
                number,
            });
        }
        Ok(revisions)
    }

    /// Revision `revision` of a followed PR, for git work on it (like [`Core::pinned_revision`]).
    pub fn revision(
        &self,
        repository_id: RepositoryId,
        number: u64,
        revision: u32,
    ) -> Result<Revision> {
        let info = self
            .pull_request_revisions(repository_id, number)?
            .into_iter()
            .find(|info| info.number == revision)
            .ok_or(CoreError::RevisionNotFound { number, revision })?;
        git_revision(number, &info)
    }

    /// Opens a repository's clone for git work, spawning `git` on the core's PATH.
    pub fn open_git_repo(&self, repository_id: RepositoryId) -> Result<Repo> {
        let repository = self.repository(repository_id)?;
        self.open_git_repo_of(&repository)
    }

    pub(crate) fn open_git_repo_of(&self, repository: &Repository) -> Result<Repo> {
        Repo::open(self.tools.git(), &repository.common_git_dir)
            .map_err(|error| git_store_failure(repository, error))
    }

    /// Deletes the refs of every PR followed in a repository (best effort), before the
    /// repository is removed. Its rows go with the repository.
    pub(crate) fn forget_followed_pull_requests(&self, repository: &Repository) {
        let _guard = self.follow_guard();
        let numbers = self
            .store
            .with(|conn| followed_numbers(conn, repository.id))
            .unwrap_or_default();
        for number in numbers {
            let _ = self.delete_pr_refs(repository, number);
        }
    }

    /// Deletes a PR's refs. A clone that is gone (moved or deleted) took its refs with it.
    pub(crate) fn delete_pr_refs(&self, repository: &Repository, number: u64) -> Result<()> {
        let repo = match Repo::open(self.tools.git(), &repository.common_git_dir) {
            Ok(repo) => repo,
            Err(reviewer_git::Error::NotARepository { .. } | reviewer_git::Error::Io { .. }) => {
                return Ok(());
            }
            Err(error) => return Err(git_store_failure(repository, error)),
        };
        repo.delete_pr_refs(number)
            .map(drop)
            .map_err(|error| git_store_failure(repository, error))
    }

    /// Serialises git and database writes for followed PRs (following, unfollowing, and sync
    /// recording a revision), so no refs are left without a followed PR.
    pub(crate) fn follow_guard(&self) -> MutexGuard<'_, ()> {
        // Nothing is left half-done while the lock is held (refs are cleaned up on failure), so
        // a poisoned lock is safe to keep using.
        self.follow_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Phrases that mean the remote couldn't be reached at all, as git, ssh and curl print them.
const OFFLINE_HINTS: &[&str] = &[
    "could not resolve host",
    "temporary failure in name resolution",
    "nodename nor servname",
    "network is unreachable",
    "no route to host",
    "connection timed out",
    "operation timed out",
    "connection refused",
    "failed to connect to",
    "couldn't connect to server",
    "connection reset",
    "network is down",
];

pub(crate) fn looks_offline(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    OFFLINE_HINTS.iter().any(|hint| stderr.contains(hint))
}

/// The first line git printed, without its `fatal:`/`error:` prefix.
pub(crate) fn first_line(stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.trim_start_matches("fatal: ")
                .trim_start_matches("error: ")
                .to_string()
        })
        .unwrap_or_else(|| "git gave no reason".to_string())
}

fn fetch_failure(repository: &Repository, number: u64, error: reviewer_git::Error) -> CoreError {
    match error {
        reviewer_git::Error::Fetch { remote, stderr } if looks_offline(&stderr) => {
            CoreError::Offline {
                message: format!(
                    "Couldn't reach `{remote}` ({}), so PR #{number} wasn't followed. Try again once you're back online. ({})",
                    repository.remote_url,
                    first_line(&stderr)
                ),
            }
        }
        reviewer_git::Error::Fetch { remote, stderr } => CoreError::FetchFailed {
            message: format!(
                "Couldn't fetch PR #{number} from `{remote}`, so it wasn't followed: {}.",
                first_line(&stderr)
            ),
        },
        reviewer_git::Error::UnknownRemote(remote) => CoreError::FetchFailed {
            message: format!(
                "The clone of {} has no remote named `{remote}` any more, so PR #{number} wasn't followed. Remove {} from Reviewer and add it again.",
                repository.full_name, repository.full_name
            ),
        },
        error => git_store_failure(repository, error),
    }
}

pub(crate) fn git_store_failure(repository: &Repository, error: reviewer_git::Error) -> CoreError {
    match error {
        reviewer_git::Error::Spawn(source) if source.kind() == std::io::ErrorKind::NotFound => {
            CoreError::GitNotFound
        }
        reviewer_git::Error::Spawn(source) => CoreError::Spawn {
            program: "git".into(),
            source,
        },
        reviewer_git::Error::NotARepository { path, reason } => CoreError::GitStore {
            message: format!(
                "Reviewer can't open the clone of {} at {} any more ({reason}). If it moved, remove {} from Reviewer and add it again.",
                repository.full_name,
                path.display(),
                repository.full_name
            ),
        },
        error => CoreError::GitStore {
            message: format!(
                "Git failed in the clone of {}: {error}.",
                repository.full_name
            ),
        },
    }
}

/// A stored revision as `reviewer_git` takes it.
pub(crate) fn git_revision(number: u64, info: &RevisionInfo) -> Result<Revision> {
    let oid = |hex: &str| {
        Oid::new(hex).map_err(|error| CoreError::GitStore {
            message: format!(
                "The stored revision {} of PR #{number} is damaged: {error}.",
                info.number
            ),
        })
    };
    Ok(Revision {
        head: oid(&info.head_oid)?,
        base: oid(&info.base_oid)?,
        merge_base: oid(&info.merge_base_oid)?,
    })
}

impl From<&PullRequestDetails> for PrState {
    fn from(details: &PullRequestDetails) -> Self {
        match details.summary.state {
            reviewer_github::PrState::Open => PrState::Open,
            reviewer_github::PrState::Closed => PrState::Closed,
            reviewer_github::PrState::Merged => PrState::Merged,
        }
    }
}
