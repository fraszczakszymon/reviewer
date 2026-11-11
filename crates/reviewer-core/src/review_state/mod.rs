//! Review state (spec: user stories 36–43, 50; Implementation Decisions › Review state and
//! Change block engine; ticket 07): which change blocks of a followed PR the reviewer has
//! **applied**, and the progress that follows from it.
//!
//! - **Stored per block identity.** Applying records each block's identity (path, hash of the
//!   normalized block, occurrence) in the repository, with where it was applied (PR and pinned
//!   revision) and the normalized text. Nothing here ever reaches GitHub.
//! - **Matched by identity.** A revision's blocks are applied when a record with the same
//!   identity matches, whatever the line numbers, context or blob hashes, so applied state
//!   survives rebases that leave a block's removed and added lines alone. Which records match is
//!   a [`MatchScope`]: the same PR for now; ticket 09 widens the default to the whole repository
//!   with a per-repository setting (and adds local overrides for un-applying inherited blocks).
//! - **Derived upwards.** Display hunks and files are applied when all their blocks are, and
//!   partially applied when some are. A file shown as a single item (binary change, pure rename,
//!   noise file, other content-less change) has exactly one block and counts as one hunk.
//!
//! For ticket 11 (moving to a newer revision): [`Core::review_state_at`] matches any revision of
//! the PR, and the stored normalized text is what a reopened block diffs against.

mod store;

use std::collections::HashMap;

use reviewer_git as git;
use serde::{Deserialize, Serialize};

pub use reviewer_git::BlockId;

use crate::Core;
use crate::diff::DiffCommits;
use crate::error::Result;
use crate::registry::RepositoryId;

/// The state of a display hunk or a file, derived from its change blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppliedState {
    Unapplied,
    PartiallyApplied,
    Applied,
}

impl From<git::AppliedState> for AppliedState {
    fn from(state: git::AppliedState) -> Self {
        match state {
            git::AppliedState::Unapplied => Self::Unapplied,
            git::AppliedState::PartiallyApplied => Self::PartiallyApplied,
            git::AppliedState::Applied => Self::Applied,
        }
    }
}

/// Which applied records count for a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchScope {
    /// Blocks applied in the same PR, in any of its revisions.
    SamePr,
    /// Blocks applied in any PR of the repository: the spec's default, from ticket 09.
    Repository,
}

/// Where a block's applied state came from, for the badge "applied in #4 · a1b2c3d" (the UI
/// names revisions by their short head commit, never by number).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedSource {
    /// The PR it was applied in.
    pub number: u64,
    /// That PR's pinned revision at the time: its number (internal) and head commit.
    pub revision: u32,
    pub head_oid: String,
    pub applied_at: String,
}

/// An applied block of the revision being reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedBlock {
    pub id: BlockId,
    pub source: AppliedSource,
}

/// How far the review of one file is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProgress {
    /// The file's path, as [`crate::DiffFile::path`].
    pub path: String,
    pub state: AppliedState,
    /// Per display hunk, in order. Empty for a file shown as a single item.
    pub hunks: Vec<AppliedState>,
    /// Hunks fully applied, of `total_hunks` (a file shown as a single item counts as one).
    pub applied_hunks: u32,
    pub total_hunks: u32,
    pub applied_blocks: u32,
    pub total_blocks: u32,
}

/// How far the review of a PR's revision is: per file, and in total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewProgress {
    /// In diff order, like [`crate::DiffView::files`].
    pub files: Vec<FileProgress>,
    /// Files fully applied, of `total_files`.
    pub applied_files: u32,
    pub total_files: u32,
    pub applied_hunks: u32,
    pub total_hunks: u32,
    pub applied_blocks: u32,
    pub total_blocks: u32,
}

/// The applied state of one revision of a followed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewState {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// The revision this state is for.
    pub commits: DiffCommits,
    /// The revision's applied blocks, in diff order.
    pub applied: Vec<AppliedBlock>,
    pub progress: ReviewProgress,
}

impl Core {
    /// The applied state of a followed PR's pinned revision: which blocks are applied, where
    /// that came from, and the progress per file and in total. Works offline.
    pub fn review_state(&self, repository_id: RepositoryId, number: u64) -> Result<ReviewState> {
        let revision = self.pinned_revision(repository_id, number)?;
        self.review_state_at(repository_id, number, &revision)
    }

    /// The applied state a followed PR would have at `revision` (any revision whose commits are
    /// in the clone): its blocks matched against what was applied, by identity.
    pub fn review_state_at(
        &self,
        repository_id: RepositoryId,
        number: u64,
        revision: &git::Revision,
    ) -> Result<ReviewState> {
        // Only followed PRs have a review.
        self.followed_pull_request(repository_id, number)?;
        let diff = self.revision_diff(repository_id, revision)?;
        let scope = self.match_scope(repository_id);
        let applied = self
            .store
            .with(|conn| store::applied(conn, repository_id, number, scope))?;
        Ok(review_state(
            repository_id,
            number,
            revision,
            &diff,
            &applied,
        ))
    }

    /// The progress of a followed PR's pinned revision, per file and in total.
    pub fn review_progress(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<ReviewProgress> {
        Ok(self.review_state(repository_id, number)?.progress)
    }

    /// Applies change blocks of a followed PR's pinned revision (a hunk's blocks, or a file's),
    /// recording each one's identity, normalized text and where it was applied. Blocks already
    /// applied keep their original record. Identities that aren't part of the pinned revision
    /// are ignored (the caller's view was out of date); the returned state shows what is applied.
    pub fn apply_blocks(
        &self,
        repository_id: RepositoryId,
        number: u64,
        blocks: &[BlockId],
    ) -> Result<ReviewState> {
        let pinned = self
            .followed_pull_request(repository_id, number)?
            .pinned_revision;
        let revision = self.pinned_revision(repository_id, number)?;
        let diff = self.revision_diff(repository_id, &revision)?;
        let by_id: HashMap<&BlockId, &git::ChangeBlock> =
            diff.blocks().map(|block| (&block.id, block)).collect();
        let records: Vec<&git::ChangeBlock> = blocks
            .iter()
            .filter_map(|id| by_id.get(id).copied())
            .collect();
        let source = store::Source {
            number,
            revision: pinned.number,
            head_oid: &pinned.head_oid,
        };
        self.store
            .with(|conn| store::insert(conn, repository_id, &source, &records))?;
        self.review_state_at(repository_id, number, &revision)
    }

    /// Un-applies change blocks of a followed PR, in this PR only.
    pub fn unapply_blocks(
        &self,
        repository_id: RepositoryId,
        number: u64,
        blocks: &[BlockId],
    ) -> Result<ReviewState> {
        let revision = self.pinned_revision(repository_id, number)?;
        // Ticket 09: with repository-wide matching, a block also applied in another PR stays
        // applied here unless this PR records a local override.
        self.store
            .with(|conn| store::delete(conn, repository_id, number, blocks))?;
        self.review_state_at(repository_id, number, &revision)
    }

    /// Which applied records count in a repository. Ticket 09 reads this from the repository's
    /// settings, defaulting to [`MatchScope::Repository`].
    fn match_scope(&self, _repository_id: RepositoryId) -> MatchScope {
        MatchScope::SamePr
    }
}

fn review_state(
    repository_id: RepositoryId,
    number: u64,
    revision: &git::Revision,
    diff: &git::Diff,
    applied: &HashMap<BlockId, AppliedSource>,
) -> ReviewState {
    let is_applied = |id: &BlockId| applied.contains_key(id);
    let files: Vec<FileProgress> = diff
        .files
        .iter()
        .map(|file| file_progress(file, is_applied))
        .collect();
    let sum = |field: fn(&FileProgress) -> u32| files.iter().map(field).sum();
    let progress = ReviewProgress {
        applied_files: files
            .iter()
            .filter(|file| file.state == AppliedState::Applied)
            .count() as u32,
        total_files: files.len() as u32,
        applied_hunks: sum(|file| file.applied_hunks),
        total_hunks: sum(|file| file.total_hunks),
        applied_blocks: sum(|file| file.applied_blocks),
        total_blocks: sum(|file| file.total_blocks),
        files,
    };
    ReviewState {
        repository_id,
        number,
        commits: revision.into(),
        applied: diff
            .blocks()
            .filter_map(|block| {
                applied.get(&block.id).map(|source| AppliedBlock {
                    id: block.id.clone(),
                    source: source.clone(),
                })
            })
            .collect(),
        progress,
    }
}

fn file_progress(file: &git::FileDiff, is_applied: impl Fn(&BlockId) -> bool) -> FileProgress {
    let state: AppliedState = file.state(&is_applied).into();
    // Noise files keep their display hunks in the git diff, but the viewer shows them collapsed
    // into their single block, like binary changes and pure renames.
    let single_item = file.noise || file.hunks.is_empty();
    let hunks: Vec<AppliedState> = if single_item {
        Vec::new()
    } else {
        (0..file.hunks.len())
            .map(|hunk| file.hunk_state(hunk, &is_applied).into())
            .collect()
    };
    let (applied_hunks, total_hunks) = if single_item {
        (u32::from(state == AppliedState::Applied), 1)
    } else {
        (
            hunks
                .iter()
                .filter(|hunk| **hunk == AppliedState::Applied)
                .count() as u32,
            hunks.len() as u32,
        )
    };
    FileProgress {
        path: file.path().to_owned(),
        state,
        hunks,
        applied_hunks,
        total_hunks,
        applied_blocks: file
            .blocks
            .iter()
            .filter(|block| is_applied(&block.id))
            .count() as u32,
        total_blocks: file.blocks.len() as u32,
    }
}
