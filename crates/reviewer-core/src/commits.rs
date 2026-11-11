//! The commits of a revision, for a followed PR's Commits tab: `git log merge-base..head`, read
//! from the local clone only (offline), oldest first like GitHub lists them.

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
}
