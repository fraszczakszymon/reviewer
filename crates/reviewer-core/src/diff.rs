//! Diff viewer (spec: Viewer behaviour; tickets 04 and 05): the view model the UI renders for a
//! three-dot diff, plus lazy context and full-file reads.
//!
//! - [`Core::diff_revision`] is the entry point: GitHub's three-dot diff of a revision
//!   (merge-base → head) with rename detection, produced by `reviewer-git` from local objects
//!   only. A followed PR calls it with its pinned revision.
//! - [`Core::diff_between`] is a thin wrapper that resolves two local refs to a revision.
//! - **Payloads stay small on large PRs.** A [`DiffView`] carries the file list and the display
//!   hunks only. Noise files leave their hunks out ([`Core::diff_file`] loads them on request),
//!   and context lines ([`Core::diff_context`]) and full files ([`Core::diff_full_file`]) are blob
//!   reads done per request, never up front.
//!
//! **Gaps.** An expandable file (modified, renamed or copied text with hunks) lists
//! `hunks.len() + 1` [`DiffGap`]s: gap `i` is the run of unchanged lines before hunk `i`, and the
//! last one follows the last hunk. Unchanged lines read the same on both sides, so gaps are read
//! from the new side (the head commit, at the new path) and their old line numbers follow from a
//! constant offset. Showing a full file is the same as expanding every gap.
//!
//! **Change blocks.** Every [`DiffFile`] lists its change blocks with their identity (path, hash,
//! occurrence), so the UI can address them when applying ([`crate::review_state`]); hunks and
//! lines point into that list by index.
//!
//! **Hide whitespace** ([`DiffOptions::ignore_whitespace`], GitHub's `?w=1`): the `*_with`
//! methods take [`DiffOptions`]. With whitespace hidden, display hunks come from `git diff -w`
//! while every file keeps the change blocks of the normal diff, because applied state is keyed on
//! those. Each shown removed or added line carries the index of the normal block that removes the
//! same old-side line or adds the same new-side line; a line the two diffs aligned differently
//! has no block (unmapped, so it can't be applied on its own). Blocks that only change whitespace
//! are shown in no hunk (the file's eye still applies them), files whose changes are all
//! whitespace stay listed without hunks, and additions and deletions count the shown lines. The
//! mapping itself lives in `reviewer-git` (its `whitespace` module). Gaps follow the shown hunks;
//! unchanged lines read the same on both sides once whitespace is ignored, and are read from the
//! new side as always. Review state always matches against the normal diff: its blocks are the
//! same in both modes.
//!
//! Noise rules are the repository's ([`Core::noise_settings`]); the cache is keyed on their fingerprint.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use reviewer_git as git;
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// Context lines git prints around each change in a display hunk (`reviewer-git` pins `-U3`).
const DISPLAY_CONTEXT: usize = 3;

/// The commits a diff compares: GitHub's three-dot diff runs from `merge_base` to `head`.
/// This is a revision (head, base, merge-base) as the UI sees it; a followed PR's pinned revision
/// converts to it directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffCommits {
    pub head: String,
    pub base: String,
    pub merge_base: String,
}

impl From<&git::Revision> for DiffCommits {
    fn from(revision: &git::Revision) -> Self {
        Self {
            head: revision.head.to_string(),
            base: revision.base.to_string(),
            merge_base: revision.merge_base.to_string(),
        }
    }
}

impl DiffCommits {
    /// The revision these commits name. Fails on anything that isn't a full object id.
    pub fn to_revision(&self) -> Result<git::Revision> {
        Ok(git::Revision {
            head: parse_oid(&self.head)?,
            base: parse_oid(&self.base)?,
            merge_base: parse_oid(&self.merge_base)?,
        })
    }
}

/// How a diff is computed: the viewer's choices (see the module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiffOptions {
    /// Hide whitespace-only changes, like `git diff -w`.
    pub ignore_whitespace: bool,
}

impl From<DiffOptions> for git::DiffOptions {
    fn from(options: DiffOptions) -> Self {
        Self {
            ignore_whitespace: options.ignore_whitespace,
        }
    }
}

/// Everything the viewer shows for one diff, file by file in git's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffView {
    pub commits: DiffCommits,
    /// The options this view was computed with; [`Core::diff_file_with`] takes the same.
    pub options: DiffOptions,
    pub files: Vec<DiffFile>,
    /// Added and removed lines over all files.
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffFileStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    /// File ↔ symlink ↔ submodule.
    TypeChanged,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    /// The path the file is keyed on: the new path, or the old one for a deletion.
    pub path: String,
    /// `None` for added files.
    pub old_path: Option<String>,
    /// `None` for deleted files.
    pub new_path: Option<String>,
    pub status: DiffFileStatus,
    /// Octal git modes such as `100644`; `None` on the side where the file doesn't exist.
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    /// Rename/copy similarity percentage.
    pub similarity: Option<u8>,
    /// Shown as a single item.
    pub binary: bool,
    /// Renamed without content changes; shown as a single item.
    pub pure_rename: bool,
    /// A generated or lock file: collapsed, with its hunks left out of the view (see
    /// [`Core::diff_file`]).
    pub noise: bool,
    pub additions: u32,
    pub deletions: u32,
    /// Display hunks (3 lines of context, as GitHub shows them). Empty for binary files, pure
    /// renames and other content-less changes, and when `hunks_omitted`.
    pub hunks: Vec<DiffHunk>,
    /// The file has hunks that were left out of this payload (noise files).
    pub hunks_omitted: bool,
    /// The unchanged runs around the hunks, `hunks.len() + 1` of them, for files whose context
    /// can be expanded; empty otherwise.
    pub gaps: Vec<DiffGap>,
    /// Lines in the new file, when the file is expandable.
    pub new_line_count: Option<u32>,
    /// The file's change blocks in diff order; [`DiffHunk::blocks`] and [`DiffLine::block`]
    /// index into it. A binary change, a pure rename, a noise file or another content-less
    /// change has exactly one. Listed even when the hunks are omitted.
    pub blocks: Vec<DiffBlock>,
}

/// One change block: the unit of applied state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffBlock {
    /// The identity applied state is keyed on: the file's path, the hash of the normalized block
    /// and its occurrence among identical blocks of the file.
    pub id: git::BlockId,
    pub kind: DiffBlockKind,
}

/// What a change block stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffBlockKind {
    /// A run of removed and added lines.
    Text,
    /// A whole binary file change.
    Binary,
    /// A rename without content changes.
    PureRename,
    /// Another content-less change: a mode change, an empty file added or deleted.
    Metadata,
    /// A whole noise file, collapsed.
    Noise,
}

impl From<git::BlockKind> for DiffBlockKind {
    fn from(kind: git::BlockKind) -> Self {
        match kind {
            git::BlockKind::Text => Self::Text,
            git::BlockKind::Binary => Self::Binary,
            git::BlockKind::PureRename => Self::PureRename,
            git::BlockKind::Metadata => Self::Metadata,
            git::BlockKind::Noise => Self::Noise,
        }
    }
}

/// A display hunk: a context-padded grouping of change blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// `@@ -a,b +c,d @@`.
    pub header: String,
    /// The function context git prints after the header (cosmetic).
    pub section: String,
    pub lines: Vec<DiffLine>,
    /// Indexes (per file, in diff order) of the change blocks shown in this hunk; applied state
    /// is keyed on those blocks.
    pub blocks: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffLineKind {
    Context,
    Removed,
    Added,
}

/// One rendered line, in a hunk or read from a gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// Line number on the old (merge-base) side; `None` for added lines.
    pub old_line: Option<u32>,
    /// Line number on the new (head) side; `None` for removed lines.
    pub new_line: Option<u32>,
    /// The line without its newline (a `\r` of CRLF files is kept).
    pub text: String,
    /// The file ends after this line without a newline.
    pub no_newline: bool,
    /// The change block (per file, in diff order) this removed or added line belongs to.
    pub block: Option<usize>,
}

/// A run of unchanged lines between hunks (or before the first, or after the last), collapsed by
/// default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffGap {
    /// Old-side number of the gap's first line.
    pub old_start: u32,
    /// New-side number of the gap's first line.
    pub new_start: u32,
    /// How many lines the gap hides (may be zero).
    pub lines: u32,
}

/// Unchanged lines to read: `count` lines from new-side line `new_start`, where `new_start` is
/// old-side line `old_start` (within one gap the offset is constant).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRequest {
    /// The diff's head commit ([`DiffCommits::head`]).
    pub commit: String,
    /// The file's new path.
    pub path: String,
    pub old_start: u32,
    pub new_start: u32,
    pub count: u32,
}

/// Every gap of one file, for the full-file view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullFileRequest {
    /// The diff's head commit ([`DiffCommits::head`]).
    pub commit: String,
    /// The file's new path.
    pub path: String,
    /// The file's gaps, as the view listed them.
    pub gaps: Vec<DiffGap>,
}

impl Core {
    /// The three-dot diff of `revision` (merge-base → head) in `repository`, from local objects
    /// only (no network). Followed PRs pass their pinned revision.
    pub fn diff_revision(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
    ) -> Result<DiffView> {
        self.diff_revision_with(repository, revision, DiffOptions::default())
    }

    /// [`Core::diff_revision`] with options, such as hiding whitespace (see the module docs).
    pub fn diff_revision_with(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
        options: DiffOptions,
    ) -> Result<DiffView> {
        let repo = self.open_git_repo(repository)?;
        let diff = self.revision_diff_in(&repo, repository, revision, options)?;
        let files = diff
            .files
            .iter()
            .map(|file| file_view(&repo, &revision.head, file, false))
            .collect::<Result<Vec<_>>>()?;
        Ok(DiffView {
            commits: revision.into(),
            options,
            additions: files.iter().map(|f| f.additions).sum(),
            deletions: files.iter().map(|f| f.deletions).sum(),
            files,
        })
    }

    /// GitHub's three-dot diff of `head_ref` against `base_ref` (what a PR from `head_ref` into
    /// `base_ref` shows), with both refs resolved locally like `git rev-parse` does: branch names,
    /// `origin/main`, full refs or commit ids.
    pub fn diff_between(
        &self,
        repository: RepositoryId,
        base_ref: &str,
        head_ref: &str,
    ) -> Result<DiffView> {
        self.diff_between_with(repository, base_ref, head_ref, DiffOptions::default())
    }

    /// [`Core::diff_between`] with options, such as hiding whitespace.
    pub fn diff_between_with(
        &self,
        repository: RepositoryId,
        base_ref: &str,
        head_ref: &str,
        options: DiffOptions,
    ) -> Result<DiffView> {
        let revision = {
            let repo = self.open_git_repo(repository)?;
            let base = resolve_ref(&repo, base_ref)?;
            let head = resolve_ref(&repo, head_ref)?;
            let merge_base = repo.merge_base(&base, &head).map_err(|error| match error {
                git::Error::NoMergeBase { .. } => CoreError::Git {
                    command: format!("git merge-base {base_ref} {head_ref}"),
                    stderr: format!("{base_ref} and {head_ref} share no history"),
                },
                other => git_error(other),
            })?;
            git::Revision {
                head,
                base,
                merge_base,
            }
        };
        self.diff_revision_with(repository, &revision, options)
    }

    /// One file of a revision's diff with all of its hunks, including a noise file's (which
    /// [`Core::diff_revision`] leaves out). `path` is the file's [`DiffFile::path`].
    pub fn diff_file(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
        path: &str,
    ) -> Result<DiffFile> {
        self.diff_file_with(repository, revision, path, DiffOptions::default())
    }

    /// [`Core::diff_file`] with the options of the view it belongs to ([`DiffView::options`]).
    pub fn diff_file_with(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
        path: &str,
        options: DiffOptions,
    ) -> Result<DiffFile> {
        let repo = self.open_git_repo(repository)?;
        let diff = self.revision_diff_in(&repo, repository, revision, options)?;
        let file = diff.file(path).ok_or_else(|| CoreError::Git {
            command: format!("git diff {}", path),
            stderr: format!("{path} isn't part of this diff"),
        })?;
        file_view(&repo, &revision.head, file, true)
    }

    /// The parsed three-dot diff of a revision, with its change blocks: what applied state is
    /// matched against. Always the normal diff: hiding whitespace changes the display hunks only,
    /// never the blocks. Recent diffs are cached.
    pub(crate) fn revision_diff(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
    ) -> Result<Arc<git::Diff>> {
        let options = DiffOptions::default();
        let rules = self.noise_rules(repository)?;
        if let Some(diff) = self.diffs.get(repository, revision, options, &rules) {
            return Ok(diff);
        }
        let repo = self.open_git_repo(repository)?;
        self.revision_diff_in(&repo, repository, revision, options)
    }

    /// The parsed diff a view is built from, cached per revision and options.
    fn revision_diff_in(
        &self,
        repo: &git::Repo,
        repository: RepositoryId,
        revision: &git::Revision,
        options: DiffOptions,
    ) -> Result<Arc<git::Diff>> {
        let rules = self.noise_rules(repository)?;
        if let Some(diff) = self.diffs.get(repository, revision, options, &rules) {
            return Ok(diff);
        }
        for commit in [&revision.head, &revision.merge_base] {
            if !repo.has_commit(commit).map_err(git_error)? {
                return Err(missing_commit(commit.as_str()));
            }
        }
        let diff = Arc::new(
            repo.diff_revision_with(revision, &rules, &options.into())
                .map_err(git_error)?,
        );
        self.diffs
            .insert(repository, revision, options, &rules, Arc::clone(&diff));
        Ok(diff)
    }

    /// Unchanged lines around hunks, read from the git object store (offline, no checkout).
    /// The range is clamped to the file.
    pub fn diff_context(
        &self,
        repository: RepositoryId,
        request: &ContextRequest,
    ) -> Result<Vec<DiffLine>> {
        let repo = self.open_git_repo(repository)?;
        let file = read_new_side(&repo, &request.commit, &request.path)?;
        context_lines(&file, request.old_start, request.new_start, request.count)
    }

    /// The lines of every gap of a file, for the full-file view: one blob read, offline. The
    /// result has one entry per requested gap, in order.
    pub fn diff_full_file(
        &self,
        repository: RepositoryId,
        request: &FullFileRequest,
    ) -> Result<Vec<Vec<DiffLine>>> {
        let repo = self.open_git_repo(repository)?;
        let file = read_new_side(&repo, &request.commit, &request.path)?;
        request
            .gaps
            .iter()
            .map(|gap| context_lines(&file, gap.old_start, gap.new_start, gap.lines))
            .collect()
    }
}

fn file_view(
    repo: &git::Repo,
    head: &git::Oid,
    file: &git::FileDiff,
    include_noise_hunks: bool,
) -> Result<DiffFile> {
    let show_hunks = !file.noise || include_noise_hunks;
    let hunks: Vec<DiffHunk> = if show_hunks {
        file.hunks.iter().map(hunk_view).collect()
    } else {
        Vec::new()
    };
    let expandable = !hunks.is_empty()
        && !file.binary
        && file.new_path.is_some()
        && matches!(
            file.status,
            git::FileStatus::Modified | git::FileStatus::Renamed | git::FileStatus::Copied
        );
    let (gaps, new_line_count) = if expandable {
        let count = new_line_count(repo, head, file)?;
        (gaps(&file.hunks, count), count)
    } else {
        (Vec::new(), None)
    };
    Ok(DiffFile {
        path: file.path().to_owned(),
        old_path: file.old_path.clone(),
        new_path: file.new_path.clone(),
        status: match file.status {
            git::FileStatus::Added => DiffFileStatus::Added,
            git::FileStatus::Deleted => DiffFileStatus::Deleted,
            git::FileStatus::Modified => DiffFileStatus::Modified,
            git::FileStatus::Renamed => DiffFileStatus::Renamed,
            git::FileStatus::Copied => DiffFileStatus::Copied,
            git::FileStatus::TypeChanged => DiffFileStatus::TypeChanged,
        },
        old_mode: file.old_mode.clone(),
        new_mode: file.new_mode.clone(),
        similarity: file.similarity,
        binary: file.binary,
        pure_rename: file.pure_rename,
        noise: file.noise,
        additions: file.additions,
        deletions: file.deletions,
        hunks_omitted: !show_hunks && !file.hunks.is_empty(),
        hunks,
        gaps,
        new_line_count,
        blocks: file
            .blocks
            .iter()
            .map(|block| DiffBlock {
                id: block.id.clone(),
                kind: block.kind.into(),
            })
            .collect(),
    })
}

/// How many revision diffs [`DiffCache`] keeps: the PRs open in tabs, give or take.
const CACHED_DIFFS: usize = 8;

/// Recently computed revision diffs, keyed on repository, revision and [`DiffOptions`] (hiding
/// whitespace gives other display hunks). A revision names fixed commits, so its diff never
/// changes. The repository's noise rules do, so their fingerprint is part of the key: editing
/// them makes the next load recompute the diff (and its block identities).
#[derive(Default)]
pub(crate) struct DiffCache {
    entries: Mutex<VecDeque<CachedDiff>>,
}

type CachedDiff = (DiffKey, Arc<git::Diff>);
type DiffKey = (RepositoryId, git::Revision, DiffOptions, String);

impl DiffCache {
    fn get(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
        options: DiffOptions,
        rules: &git::NoiseRules,
    ) -> Option<Arc<git::Diff>> {
        let fingerprint = rules.fingerprint();
        let mut entries = self.lock();
        let index = entries.iter().position(|((r, rev, o, f), _)| {
            *r == repository && rev == revision && *o == options && *f == fingerprint
        })?;
        // Most recently used last.
        let entry = entries.remove(index)?;
        let diff = Arc::clone(&entry.1);
        entries.push_back(entry);
        Some(diff)
    }

    fn insert(
        &self,
        repository: RepositoryId,
        revision: &git::Revision,
        options: DiffOptions,
        rules: &git::NoiseRules,
        diff: Arc<git::Diff>,
    ) {
        let fingerprint = rules.fingerprint();
        let mut entries = self.lock();
        entries.retain(|((r, rev, o, f), _)| {
            !(*r == repository && rev == revision && *o == options && *f == fingerprint)
        });
        entries.push_back(((repository, revision.clone(), options, fingerprint), diff));
        while entries.len() > CACHED_DIFFS {
            entries.pop_front();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<CachedDiff>> {
        // Entries are only ever whole, so a poisoned lock is safe to keep using.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn hunk_view(hunk: &git::DisplayHunk) -> DiffHunk {
    DiffHunk {
        old_start: hunk.old_start,
        old_lines: hunk.old_lines,
        new_start: hunk.new_start,
        new_lines: hunk.new_lines,
        header: hunk.header(),
        section: hunk.section.clone(),
        lines: hunk
            .lines
            .iter()
            .map(|line| DiffLine {
                kind: match line.kind {
                    git::LineKind::Context => DiffLineKind::Context,
                    git::LineKind::Removed => DiffLineKind::Removed,
                    git::LineKind::Added => DiffLineKind::Added,
                },
                old_line: line.old_line,
                new_line: line.new_line,
                text: line.text.clone(),
                no_newline: line.no_newline,
                block: line.block,
            })
            .collect(),
        blocks: hunk.blocks.clone(),
    }
}

/// First line number and exclusive end of one side of a hunk. A side without lines sits after
/// its `start` line.
fn hunk_side(start: u32, lines: u32) -> (u32, u32) {
    let first = if lines == 0 { start + 1 } else { start };
    (first, first + lines)
}

/// The gaps around `hunks`: one before each hunk and one after the last.
fn gaps(hunks: &[git::DisplayHunk], new_line_count: Option<u32>) -> Vec<DiffGap> {
    let mut gaps = Vec::with_capacity(hunks.len() + 1);
    let (mut old_next, mut new_next) = (1u32, 1u32);
    for hunk in hunks {
        let (old_first, old_end) = hunk_side(hunk.old_start, hunk.old_lines);
        let (new_first, new_end) = hunk_side(hunk.new_start, hunk.new_lines);
        // Both sides hide the same unchanged lines; `min` keeps a malformed hunk harmless.
        let lines = new_first
            .saturating_sub(new_next)
            .min(old_first.saturating_sub(old_next));
        gaps.push(DiffGap {
            old_start: old_next,
            new_start: new_next,
            lines,
        });
        old_next = old_end;
        new_next = new_end;
    }
    gaps.push(DiffGap {
        old_start: old_next,
        new_start: new_next,
        lines: new_line_count.map_or(0, |total| (total + 1).saturating_sub(new_next)),
    });
    gaps
}

/// How many lines the new file has. The last hunk often answers it: git prints up to three
/// context lines after the last change, so fewer means the file ends there. Otherwise the blob is
/// read and counted.
fn new_line_count(repo: &git::Repo, head: &git::Oid, file: &git::FileDiff) -> Result<Option<u32>> {
    let Some(last) = file.hunks.last() else {
        return Ok(None);
    };
    let trailing_context = last
        .lines
        .iter()
        .rev()
        .take_while(|line| line.kind == git::LineKind::Context)
        .count();
    let ends_file = trailing_context < DISPLAY_CONTEXT
        || last
            .lines
            .last()
            .is_some_and(|line| line.kind == git::LineKind::Context && line.no_newline);
    if ends_file {
        let (_, new_end) = hunk_side(last.new_start, last.new_lines);
        return Ok(Some(new_end - 1));
    }
    let Some(path) = file.new_path.as_deref() else {
        return Ok(None);
    };
    Ok(repo
        .read_file(head, path)
        .map_err(git_error)?
        .map(|bytes| count_lines(&bytes)))
}

/// Line count the way git numbers lines (no extra line after a trailing newline).
fn count_lines(bytes: &[u8]) -> u32 {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u32;
    newlines + u32::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))
}

/// A file's lines on the new side of a diff.
struct NewSide {
    lines: Vec<String>,
    ends_without_newline: bool,
}

fn read_new_side(repo: &git::Repo, commit: &str, path: &str) -> Result<NewSide> {
    let commit = parse_oid(commit)?;
    let bytes = repo
        .read_file(&commit, path)
        .map_err(git_error)?
        .ok_or_else(|| CoreError::Git {
            command: format!("git show {}:{path}", commit.short()),
            stderr: format!("{path} doesn't exist at {}", commit.short()),
        })?;
    Ok(NewSide {
        ends_without_newline: !bytes.is_empty() && !bytes.ends_with(b"\n"),
        lines: git::split_lines(&bytes),
    })
}

/// `count` unchanged lines from new-side line `new_start` (old-side `old_start`), clamped to the
/// file.
fn context_lines(
    file: &NewSide,
    old_start: u32,
    new_start: u32,
    count: u32,
) -> Result<Vec<DiffLine>> {
    if old_start == 0 || new_start == 0 {
        return Err(CoreError::Git {
            command: "reading context lines".into(),
            stderr: "line numbers start at 1".into(),
        });
    }
    let total = file.lines.len() as u32;
    let end = new_start.saturating_add(count).min(total + 1);
    Ok((new_start..end)
        .map(|new_line| DiffLine {
            kind: DiffLineKind::Context,
            old_line: Some(old_start + (new_line - new_start)),
            new_line: Some(new_line),
            text: file.lines[(new_line - 1) as usize].clone(),
            no_newline: new_line == total && file.ends_without_newline,
            block: None,
        })
        .collect())
}

fn resolve_ref(repo: &git::Repo, name: &str) -> Result<git::Oid> {
    let name = name.trim();
    let missing = || CoreError::Git {
        command: format!("git rev-parse {name}"),
        stderr: format!("there's no branch or commit named {name:?} in your local clone"),
    };
    if name.is_empty() {
        return Err(missing());
    }
    repo.resolve_commit(name)
        .map_err(git_error)?
        .ok_or_else(missing)
}

pub(crate) fn parse_oid(value: &str) -> Result<git::Oid> {
    git::Oid::new(value).map_err(|_| CoreError::Git {
        command: "reading the diff".into(),
        stderr: format!("{value:?} isn't a commit id"),
    })
}

pub(crate) fn missing_commit(commit: &str) -> CoreError {
    CoreError::Git {
        command: format!("git cat-file -e {commit}"),
        stderr: format!(
            "commit {commit} isn't in your local clone (it may have been garbage-collected)"
        ),
    }
}

/// `reviewer-git` errors as messages for the user.
pub(crate) fn git_error(error: git::Error) -> CoreError {
    match error {
        git::Error::Spawn(source) if source.kind() == std::io::ErrorKind::NotFound => {
            CoreError::GitNotFound
        }
        git::Error::Spawn(source) => CoreError::Spawn {
            program: "git".into(),
            source,
        },
        git::Error::NotARepository { path, .. } => CoreError::NotAGitRepository {
            path: path.display().to_string(),
        },
        git::Error::Command {
            command, stderr, ..
        } => CoreError::Git {
            command: format!("git {command}"),
            stderr,
        },
        other => CoreError::Git {
            command: "git".into(),
            stderr: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines_like_git_numbers_them() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"\n"), 1);
        assert_eq!(count_lines(b"a\nb\n"), 2);
        assert_eq!(count_lines(b"a\nb"), 2);
    }

    #[test]
    fn hunk_sides_without_lines_sit_after_their_start() {
        assert_eq!(hunk_side(10, 0), (11, 11));
        assert_eq!(hunk_side(10, 3), (10, 13));
        assert_eq!(hunk_side(0, 0), (1, 1));
    }
}
