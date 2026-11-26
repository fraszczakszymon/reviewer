//! Review state (spec: user stories 25, 36–48, 50; Implementation Decisions › Review state and
//! Change block engine; tickets 07, 09 and 11): which change blocks of a followed PR the reviewer
//! has **applied**, and the progress that follows from it.
//!
//! - **Stored per block identity.** Applying records each block's identity (path, hash of the
//!   normalized block, occurrence) in the repository, with where it was applied (PR and pinned
//!   revision), the PR's title and the normalized text. Nothing here ever reaches GitHub.
//! - **Matched by identity.** A revision's blocks are applied when a record with the same
//!   identity matches, whatever the line numbers, context or blob hashes, so applied state
//!   survives rebases that leave a block's removed and added lines alone. Which records match is
//!   the repository's [`MatchScope`]: by default **any PR of the repository** (when lower stack
//!   PRs are merged into their parent, the bottom PR collects the whole stack, and everything
//!   read in the upper PRs stays applied), or the same PR only.
//! - **Inherited blocks.** A block applied through another PR or revision carries its source
//!   ([`AppliedSource`]: "applied in #4 · a1b2c3d"). Un-applying an inherited block records a
//!   **local override** for the current PR only; the other PR keeps its state. Applying it again
//!   in this PR lifts the override.
//! - **Reopened blocks** (ticket 11): moving the review to another revision
//!   ([`Core::move_to_revision`]) re-checks applied state (see `recheck`). A block whose identity
//!   is new but which reworks a block applied in the previous pinned revision **reopens**: it is
//!   listed in [`ReviewState::reopened`] with the text applied back then and what changed since
//!   (as code: the region as viewed against the region now), until it is applied again.
//! - **Derived upwards.** Display hunks and files are applied when all their blocks are, and
//!   partially applied when some are. A file shown as a single item (binary change, pure rename,
//!   noise file, other content-less change) has exactly one block and counts as one hunk.

mod recheck;
mod store;

pub(crate) use recheck::recheck;
pub(crate) use store::{add_overrides, replace_reopened};

/// The blocks of `diff` that count as viewed in PR `number` only through another PR's record
/// (under the repository's scope, minus this PR's overrides): "viewed in #4" in the PR.
pub(crate) fn viewed_through_other_prs(
    conn: &rusqlite::Connection,
    repository_id: RepositoryId,
    number: u64,
    diff: &git::Diff,
) -> Result<Vec<BlockId>> {
    let paths: BTreeSet<&str> = diff.blocks().map(|block| block.id.path.as_str()).collect();
    let scope = store::scope(conn, repository_id)?;
    let applied = store::applied(conn, repository_id, number, scope, &paths)?;
    Ok(diff
        .blocks()
        .filter(|block| {
            applied
                .get(&block.id)
                .is_some_and(|source| source.number != number)
        })
        .map(|block| block.id.clone())
        .collect())
}

use std::collections::{BTreeSet, HashMap};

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

/// Which applied records count for a PR: a per-repository setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchScope {
    /// Blocks applied in the same PR, in any of its revisions.
    SamePr,
    /// Blocks applied in any PR of the repository (the default).
    #[default]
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
    /// The PR's title: its current one while it is followed, else the one it had when the block
    /// was applied. `None` if unknown.
    pub title: Option<String>,
}

/// An applied block of the revision being reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedBlock {
    pub id: BlockId,
    pub source: AppliedSource,
}

/// How a line of a reopened block relates the version you viewed to the version now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SinceChange {
    /// In both: unchanged since you viewed it.
    Unchanged,
    /// Only in the version you viewed.
    Removed,
    /// Only in the version now.
    Added,
}

/// One line of what changed in a reopened block since you viewed it (story 210): code as a
/// plain diff, the block's region as you viewed it against the region now (see
/// `reviewer_git::since_viewed`). The base never shows here: that's the PR's own diff (⌥).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SinceLine {
    pub change: SinceChange,
    pub text: String,
    /// The line's number in the file now (head side); `None` for a line only in the version you
    /// viewed.
    pub new_line: Option<u32>,
}

/// A block of the revision being reviewed that **reopened**: applied before the review moved to
/// this revision, it changed since (see [`Core::move_to_revision`]). It is unapplied until the
/// reviewer applies it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReopenedBlock {
    pub id: BlockId,
    /// The normalized text that was applied: the block's removed then added lines.
    pub previous: String,
    /// The block's normalized text now.
    pub current: String,
    /// What changed since it was applied, as code: the region as viewed, then as it is now.
    pub since: Vec<SinceLine>,
    /// Where `previous` had been applied.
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
    /// The revision's reopened blocks, in diff order (never applied ones).
    pub reopened: Vec<ReopenedBlock>,
    pub progress: ReviewProgress,
}

impl Core {
    /// The applied state of a followed PR's pinned revision: which blocks are applied, where
    /// that came from, which reopened, and the progress per file and in total. Works offline.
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
        let (applied, reopened) = self.review_records(repository_id, number, &[&diff])?;
        Ok(review_state(
            repository_id,
            number,
            revision,
            &diff,
            &applied,
            &reopened,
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
    /// applied (in this PR, or inherited from another one) keep their record and its source.
    /// Applying clears a block's reopened state and this PR's override. Identities that aren't
    /// part of the pinned revision are ignored (the caller's view was out of date); the returned
    /// state shows what is applied.
    pub fn apply_blocks(
        &self,
        repository_id: RepositoryId,
        number: u64,
        blocks: &[BlockId],
    ) -> Result<ReviewState> {
        let followed = self.followed_pull_request(repository_id, number)?;
        let pinned = &followed.pinned_revision;
        let revision = self.pinned_revision(repository_id, number)?;
        let diff = self.revision_diff(repository_id, &revision)?;
        let (applied, _) = self.review_records(repository_id, number, &[&diff])?;
        let by_id: HashMap<&BlockId, &git::ChangeBlock> =
            diff.blocks().map(|block| (&block.id, block)).collect();
        let records: Vec<&git::ChangeBlock> = blocks
            .iter()
            .filter(|id| !applied.contains_key(*id))
            .filter_map(|id| by_id.get(id).copied())
            .collect();
        let source = store::Source {
            number,
            revision: pinned.number,
            head_oid: &pinned.head_oid,
            title: &followed.title,
        };
        self.store
            .with(|conn| store::insert(conn, repository_id, &source, &records))?;
        self.review_state_at(repository_id, number, &revision)
    }

    /// Un-applies change blocks of a followed PR, in this PR only: its own records (and reopened
    /// state) go, and blocks applied through another PR of the repository get a local override
    /// here, so that PR keeps its state.
    pub fn unapply_blocks(
        &self,
        repository_id: RepositoryId,
        number: u64,
        blocks: &[BlockId],
    ) -> Result<ReviewState> {
        let revision = self.pinned_revision(repository_id, number)?;
        self.store
            .with(|conn| store::delete(conn, repository_id, number, blocks))?;
        self.review_state_at(repository_id, number, &revision)
    }

    /// Which applied records count in a repository's PRs: any PR of the repository (the default)
    /// or the same PR only. Works offline.
    pub fn applied_match_scope(&self, repository_id: RepositoryId) -> Result<MatchScope> {
        self.store.with(|conn| store::scope(conn, repository_id))
    }

    /// Changes which applied records count in a repository's PRs. Nothing stored is lost:
    /// switching back restores what matched before.
    pub fn set_applied_match_scope(
        &self,
        repository_id: RepositoryId,
        scope: MatchScope,
    ) -> Result<MatchScope> {
        self.store
            .with(|conn| store::set_scope(conn, repository_id, scope))?;
        Ok(scope)
    }

    /// What counts for PR `number` now, for the blocks of `diffs`: its applied records under the
    /// repository's scope (minus its overrides) in their files, and its reopened blocks.
    pub(crate) fn review_records(
        &self,
        repository_id: RepositoryId,
        number: u64,
        diffs: &[&git::Diff],
    ) -> Result<(
        HashMap<BlockId, AppliedSource>,
        HashMap<BlockId, store::Reopened>,
    )> {
        let paths: BTreeSet<&str> = diffs
            .iter()
            .flat_map(|diff| diff.blocks())
            .map(|block| block.id.path.as_str())
            .collect();
        self.store.with(|conn| {
            let scope = store::scope(conn, repository_id)?;
            Ok((
                store::applied(conn, repository_id, number, scope, &paths)?,
                store::reopened(conn, repository_id, number)?,
            ))
        })
    }
}

fn review_state(
    repository_id: RepositoryId,
    number: u64,
    revision: &git::Revision,
    diff: &git::Diff,
    applied: &HashMap<BlockId, AppliedSource>,
    reopened: &HashMap<BlockId, store::Reopened>,
) -> ReviewState {
    let applied = counted(diff, applied, reopened);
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
        reopened: diff
            .blocks()
            .filter(|block| !is_applied(&block.id))
            .filter_map(|block| {
                reopened
                    .get(&block.id)
                    .map(|stored| reopened_block(block, stored))
            })
            .collect(),
        progress,
    }
}

/// What counts as applied in `diff`: the applied records, plus the reopened blocks that read as
/// what was applied, with where that was: their text is exactly that (their file was renamed, or
/// an identical block above them came or went: only their identity changed), or only blank lines
/// changed (story 212). There is nothing to re-read.
fn counted(
    diff: &git::Diff,
    applied: &HashMap<BlockId, AppliedSource>,
    reopened: &HashMap<BlockId, store::Reopened>,
) -> HashMap<BlockId, AppliedSource> {
    let mut counted = applied.clone();
    for block in diff.blocks() {
        if let Some(stored) = reopened.get(&block.id)
            && git::nothing_to_reread(&stored.previous, &block.normalized)
        {
            counted
                .entry(block.id.clone())
                .or_insert_with(|| stored.source.clone());
        }
    }
    counted
}

fn reopened_block(block: &git::ChangeBlock, stored: &store::Reopened) -> ReopenedBlock {
    ReopenedBlock {
        id: block.id.clone(),
        previous: stored.previous.clone(),
        current: block.normalized.clone(),
        since: git::since_viewed(&stored.previous, &block.normalized)
            .into_iter()
            .map(|line| SinceLine {
                change: match line.change {
                    git::SinceChange::Unchanged => SinceChange::Unchanged,
                    git::SinceChange::Removed => SinceChange::Removed,
                    git::SinceChange::Added => SinceChange::Added,
                },
                text: line.text,
                new_line: line.index.map(|index| block.new_start + index),
            })
            .collect(),
        source: stored.source.clone(),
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
