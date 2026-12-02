//! The commits of a revision, for a followed PR's Commits tab: `git log merge-base..head`, read
//! from the local clone only (offline), oldest first like GitHub lists them. Under them the tab
//! lists the commits on your own copy of the PR's head branch that aren't pushed yet
//! ([`Core::local_commits`]).

use reviewer_git as git;
use serde::Serialize;

use crate::Core;
use crate::diff::{git_error, missing_commit};
use crate::error::Result;
use crate::registry::RepositoryId;

/// One commit of a revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionCommit {
    /// The full commit id; the UI shows its first seven characters.
    pub oid: String,
    /// More than one for a merge commit.
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    /// ISO 8601.
    pub authored_at: String,
    /// ISO 8601.
    pub committed_at: String,
    /// The message's first line (paragraph).
    pub subject: String,
    /// The rest of the message; empty when there is none.
    pub body: String,
}

impl From<git::CommitInfo> for RevisionCommit {
    fn from(commit: git::CommitInfo) -> Self {
        Self {
            oid: commit.oid.to_string(),
            parents: commit.parents.iter().map(ToString::to_string).collect(),
            author_name: commit.author_name,
            author_email: commit.author_email,
            authored_at: commit.authored_at,
            committed_at: commit.committed_at,
            subject: commit.subject,
            body: commit.body,
        }
    }
}

/// What your clone's copy of a followed PR's head branch has beyond the pinned revision: commits
/// made locally and not pushed yet, and commits pushed but not in your review yet (until you move
/// it to the revision that has them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCommits {
    /// The local branch read: the PR's head branch, by name.
    pub branch: String,
    /// Its commits the pinned revision doesn't have (see [`Core::local_commits`]), oldest first.
    pub commits: Vec<LocalCommit>,
    /// The branch holds the pinned revision's head. When it doesn't (rebased, amended or reset
    /// locally), pushing it replaces some of the revision's commits instead of adding to them.
    pub contains_pinned_head: bool,
}

/// A commit on your local copy of a followed PR's head branch that its pinned revision doesn't
/// have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCommit {
    #[serde(flatten)]
    pub commit: RevisionCommit,
    /// GitHub has it as far as the clone knows (on a remote-tracking branch, or in a PR head
    /// Reviewer fetched): it's pushed, in a newer revision of the PR than the one you review.
    /// False: made locally and not pushed yet.
    pub pushed: bool,
}

impl Core {
    /// The commits of `revision` (reachable from its head but not from its merge base), oldest
    /// first. Followed PRs pass their pinned revision.
    pub fn revision_commits(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
    ) -> Result<Vec<RevisionCommit>> {
        let repo = self.open_git_repo(repository)?;
        for commit in [&revision.head, &revision.merge_base] {
            if !repo.has_commit(commit).map_err(git_error)? {
                return Err(missing_commit(commit.as_str()));
            }
        }
        Ok(repo
            .commits_between(&revision.merge_base, &revision.head)
            .map_err(git_error)?
            .into_iter()
            .map(RevisionCommit::from)
            .collect())
    }

    /// The commits on your local copy of a followed PR's head branch (`refs/heads/<head
    /// branch>`, shared by every worktree of the clone) that its pinned revision doesn't have and
    /// that aren't on the base branch (yours, a remote's, or the one Reviewer fetched), each
    /// marked pushed or not (see [`LocalCommit`]). `None` when the clone has no branch of that
    /// name, or the head branch lives in a fork (a branch of the same name here would be another
    /// one). Reads the clone only; never fetches.
    pub fn local_commits(
        &self,
        repository: RepositoryId,
        number: u64,
    ) -> Result<Option<LocalCommits>> {
        let pr = self.followed_pull_request(repository, number)?;
        if pr.is_cross_repository {
            return Ok(None);
        }
        let repo = self.open_git_repo(repository)?;
        let local_branch = |name: &str| match repo.local_branch(name) {
            Ok(tip) => Ok(tip),
            // A name git wouldn't take for a branch isn't one of the clone's branches.
            Err(git::Error::Invalid { .. }) => Ok(None),
            Err(error) => Err(git_error(error)),
        };
        let Some(tip) = local_branch(&pr.head_ref_name)? else {
            return Ok(None);
        };
        let pinned = self.pinned_revision(repository, number)?;
        // What's in the review already, and the base branch wherever the clone has it: a base
        // merged into the branch locally isn't the PR's work.
        let mut candidates = vec![
            Some(pinned.head.clone()),
            Some(pinned.base),
            Some(pinned.merge_base),
            local_branch(&pr.base_ref_name)?,
            repo.resolve_commit(&git::refs::base(number))
                .map_err(git_error)?,
        ];
        match repo.remote_branches(&pr.base_ref_name) {
            Ok(tips) => candidates.extend(tips.into_iter().map(Some)),
            Err(git::Error::Invalid { .. }) => {}
            Err(error) => return Err(git_error(error)),
        }
        let mut hidden = Vec::new();
        for commit in candidates.into_iter().flatten() {
            // Gone after the PR's refs were deleted: `git log` would fail on it.
            if !hidden.contains(&commit) && repo.has_commit(&commit).map_err(git_error)? {
                hidden.push(commit);
            }
        }
        let commits = repo
            .branch_commits(&tip, &hidden)
            .map_err(git_error)?
            .into_iter()
            .map(|branch| LocalCommit {
                commit: RevisionCommit::from(branch.commit),
                pushed: branch.pushed,
            })
            .collect();
        let contains_pinned_head = repo.has_commit(&pinned.head).map_err(git_error)?
            && repo.is_ancestor(&pinned.head, &tip).map_err(git_error)?;
        Ok(Some(LocalCommits {
            branch: pr.head_ref_name,
            commits,
            contains_pinned_head,
        }))
    }
}
