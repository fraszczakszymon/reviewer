//! The "new revision" banner: how a followed PR's newest revision differs from the pinned one
//! (spec: user story 22).

use std::collections::BTreeSet;

use reviewer_git::{DiffDelta, NoiseRules, Repo, Revision};
use serde::Serialize;

use crate::Core;
use crate::error::Result;
use crate::follow::git_store_failure;
use crate::registry::RepositoryId;

/// What the banner says when a followed PR has a revision newer than the pinned one: "Revision
/// `latest` is available: `changed_files` files, `changed_blocks` change blocks differ".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewerRevision {
    /// The revision the review is pinned to.
    pub pinned: u32,
    /// The newest revision.
    pub latest: u32,
    /// Files whose change blocks differ between the two.
    pub changed_files: usize,
    /// Change blocks of the newest revision that the pinned one doesn't have: new, or changed.
    pub changed_blocks: usize,
    /// Change blocks of the pinned revision that the newest one no longer has.
    pub removed_blocks: usize,
}

impl Core {
    /// The banner data for a followed PR whose newest revision is newer than the pinned one, or
    /// `None` when the review is on the newest revision (or the PR's refs were deleted after it
    /// was merged or closed). Works offline: both revisions' commits are in the clone.
    ///
    /// Both diffs are compared by change block identity ([`reviewer_git::Diff::delta`]) with the
    /// same noise classification on both sides, so only changed content counts.
    pub fn newer_revision(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Option<NewerRevision>> {
        let followed = self.followed_pull_request(repository_id, number)?;
        if !followed.has_new_revision || followed.refs_deleted_at.is_some() {
            return Ok(None);
        }
        let pinned = self.pinned_revision(repository_id, number)?;
        let latest = self.revision(repository_id, number, followed.latest_revision)?;
        let repository = self.repository(repository_id)?;
        let repo = self.open_git_repo_of(&repository)?;
        // Per-repository noise patterns aren't stored yet; once they are, pass them here.
        let delta = revision_delta(&repo, &pinned, &latest, &NoiseRules::default())
            .map_err(|error| git_store_failure(&repository, error))?;
        Ok(Some(NewerRevision {
            pinned: followed.pinned_revision.number,
            latest: followed.latest_revision,
            changed_files: delta.changed_files.len(),
            changed_blocks: delta.added.len(),
            removed_blocks: delta.removed.len(),
        }))
    }
}

/// How `newer` differs from `older`, block by block. A path is noise on both sides if it is noise
/// on either (`.gitattributes` may differ between the two heads), so a file's noise status never
/// shows up as a difference of its own.
fn revision_delta(
    repo: &Repo,
    older: &Revision,
    newer: &Revision,
    rules: &NoiseRules,
) -> reviewer_git::Result<DiffDelta> {
    let older_paths = repo.changed_paths(&older.merge_base, &older.head)?;
    let newer_paths = repo.changed_paths(&newer.merge_base, &newer.head)?;
    let mut noise: BTreeSet<String> = repo
        .classify_noise(&older.head, &older_paths, rules)?
        .into_keys()
        .collect();
    noise.extend(
        repo.classify_noise(&newer.head, &newer_paths, rules)?
            .into_keys(),
    );
    let is_noise = |path: &str| noise.contains(path);
    let older = repo.diff(&older.merge_base, &older.head, is_noise)?;
    let newer = repo.diff(&newer.merge_base, &newer.head, is_noise)?;
    Ok(older.delta(&newer))
}
