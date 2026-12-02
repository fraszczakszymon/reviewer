//! The commits of a revision, for a followed PR's Commits tab: `git log merge-base..head`, read
//! from the local clone only (offline), oldest first like GitHub lists them. Under them the tab
//! lists the newer commits the pinned revision doesn't have: the newest revision's, and those on
//! your own copy of the PR's head branch, pushed or not yet ([`Core::newer_commits`]).

use reviewer_git as git;
use serde::Serialize;

use crate::Core;
use crate::diff::{git_error, missing_commit};
use crate::error::Result;
use crate::follow::git_revision;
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

/// What the Commits tab lists after the pinned revision's commits: the commits that revision
/// doesn't have, from the newest revision Reviewer fetched (the one "Move" takes the review to)
/// and from your local copy of the PR's head branch, pushed or not yet. See
/// [`Core::newer_commits`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewerCommits {
    /// Your local copy of the PR's head branch, by name; `None` when the clone has none, or for a
    /// fork's PR (a branch of that name here would be another one).
    pub local_branch: Option<String>,
    /// Oldest first, each once.
    pub commits: Vec<NewerCommit>,
    /// Your local branch was rewritten since the pinned revision (rebased, amended or reset): it
    /// neither holds the pinned head nor is behind it, so pushing it replaces some of the
    /// revision's commits instead of adding to them.
    pub local_rewritten: bool,
    /// The newest revision doesn't hold the pinned head (a rebase or amend, force-pushed): its
    /// commits replace some of the pinned revision's instead of adding to them.
    pub newest_rewritten: bool,
}

/// A commit the pinned revision doesn't have (see [`NewerCommits`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewerCommit {
    #[serde(flatten)]
    pub commit: RevisionCommit,
    /// GitHub has it as far as the clone knows (in a PR head or revision Reviewer fetched, or on
    /// a remote-tracking branch): pushed, not in your review yet. False: only on your local
    /// branch, not pushed yet.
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

    /// The commits a followed PR's pinned revision doesn't have, from the newest revision
    /// Reviewer fetched (when it's newer than the pinned one) and from your local copy of the
    /// PR's head branch (`refs/heads/<head branch>`, shared by every worktree of the clone; none
    /// for a fork's PR), each marked pushed or not (see [`NewerCommit`]). Commits on the base
    /// branch (the revisions' bases, yours, a remote's or the one fetched) are left out, so a base
    /// merged into the branch isn't the PR's work. Once the review moves to the revision that has
    /// them, they're the pinned revision's own. Reads the clone only; never fetches.
    pub fn newer_commits(&self, repository: RepositoryId, number: u64) -> Result<NewerCommits> {
        let pr = self.followed_pull_request(repository, number)?;
        let pinned = git_revision(number, &pr.pinned_revision)?;
        let newest = if pr.has_new_revision {
            Some(git_revision(number, &pr.latest)?)
        } else {
            None
        };
        let repo = self.open_git_repo(repository)?;
        let has = |commit: &git::Oid| repo.has_commit(commit).map_err(git_error);
        let local_branch = |name: &str| match repo.local_branch(name) {
            Ok(tip) => Ok(tip),
            // A name git wouldn't take for a branch isn't one of the clone's branches.
            Err(git::Error::Invalid { .. }) => Ok(None),
            Err(error) => Err(git_error(error)),
        };
        let local_tip = if pr.is_cross_repository {
            None
        } else {
            local_branch(&pr.head_ref_name)?
        };

        // What's in the review already, and the base branch wherever the clone has it.
        let mut candidates = vec![
            Some(pinned.head.clone()),
            Some(pinned.base.clone()),
            Some(pinned.merge_base.clone()),
            newest.as_ref().map(|newest| newest.base.clone()),
            newest.as_ref().map(|newest| newest.merge_base.clone()),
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
            if !hidden.contains(&commit) && has(&commit)? {
                hidden.push(commit);
            }
        }
        let mut tips = Vec::new();
        for tip in [
            newest.as_ref().map(|newest| &newest.head),
            local_tip.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if !tips.contains(tip) && has(tip)? {
                tips.push(tip.clone());
            }
        }
        let commits = repo
            .branch_commits(&tips, &hidden)
            .map_err(git_error)?
            .into_iter()
            .map(|branch| NewerCommit {
                commit: RevisionCommit::from(branch.commit),
                pushed: branch.pushed,
            })
            .collect();

        let pinned_head = has(&pinned.head)?;
        let holds_pinned = |tip: &git::Oid| -> Result<bool> {
            repo.is_ancestor(&pinned.head, tip).map_err(git_error)
        };
        let local_rewritten = match &local_tip {
            Some(tip) if pinned_head => {
                // Behind the pinned head isn't rewritten: just not pulled.
                !holds_pinned(tip)? && !repo.is_ancestor(tip, &pinned.head).map_err(git_error)?
            }
            _ => false,
        };
        let newest_rewritten = match &newest {
            Some(newest) if pinned_head && has(&newest.head)? => !holds_pinned(&newest.head)?,
            _ => false,
        };
        Ok(NewerCommits {
            local_branch: local_tip.map(|_| pr.head_ref_name),
            commits,
            local_rewritten,
            newest_rewritten,
        })
    }
}
