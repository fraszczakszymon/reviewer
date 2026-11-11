//! Change block engine.
//!
//! A **change block** is one contiguous run of removed and added lines from a
//! zero-context (`-U0`) diff: the unit of applied state. Its identity is
//! `(path, hash, occurrence)`:
//!
//! - `path` is the new path (renames are keyed on the new path; a deleted file
//!   keeps its old path);
//! - `hash` is the hex SHA-256 of the **normalized** block: the ordered
//!   removed lines then added lines, each prefixed with `-`/`+`, whitespace
//!   preserved, newline-terminated, with git's `\ No newline at end of file`
//!   marker kept after the line it applies to. The `index` line, hunk line
//!   numbers and context lines are dropped, so a block keeps its identity
//!   across rebases, line shifts and changes in surrounding code;
//! - `occurrence` counts identical blocks (same path and hash) before it in
//!   the same file, so duplicates stay distinct.
//!
//! A binary change, a pure rename (or other content-less change such as a
//! mode change or an empty new file) and a noise file each count as a single
//! block. The normalized text is kept on every block so a diff of diffs can
//! be shown when a block reopens.
//!
//! Display hunks (3-line context, as GitHub shows them) are groupings of
//! blocks: every removed/added line points at its block, every hunk lists its
//! blocks, and hunk and file state derive from them ([`AppliedState`]).

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::diff::{DiffLine, FileDiff, LineKind, PatchHunk, Run, RunIndex, run_key, walk_hunk};

/// Marker git prints after a line that has no trailing newline.
const NO_NEWLINE: &str = "\\ No newline at end of file";
/// Separator between the blocks of a collapsed noise file.
const NOISE_SEPARATOR: &str = "@@\n";

/// The identity applied state is keyed on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BlockId {
    /// The file's new path (its old path if it was deleted).
    pub path: String,
    /// Hex SHA-256 of [`ChangeBlock::normalized`].
    pub hash: String,
    /// Index among blocks with the same path and hash, in diff order.
    pub occurrence: u32,
}

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}@{}#{}",
            self.path,
            &self.hash[..12.min(self.hash.len())],
            self.occurrence
        )
    }
}

/// What a block stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockKind {
    /// A run of removed/added text lines.
    Text,
    /// A whole binary file change.
    Binary,
    /// A rename without content changes.
    PureRename,
    /// Another content-less change: mode change, empty file added or deleted.
    Metadata,
    /// A whole noise file, collapsed.
    Noise,
}

/// One change block of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeBlock {
    pub id: BlockId,
    pub kind: BlockKind,
    /// The normalized text the hash is computed from.
    pub normalized: String,
    /// For text blocks: the 1-based number of the first old/new line at the
    /// change position and how many lines each side has (a side with no
    /// lines still has a position: the line that follows the change). Zero
    /// for whole-file blocks.
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// Index into [`FileDiff::hunks`] of the display hunk showing this block;
    /// `None` for whole-file blocks.
    pub hunk: Option<usize>,
}

/// State of a display hunk or file, derived from its blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppliedState {
    /// No block applied (also for an empty set of blocks).
    Unapplied,
    /// Some but not all blocks applied.
    PartiallyApplied,
    /// Every block applied.
    Applied,
}

impl AppliedState {
    /// Derive the state of a group of blocks.
    pub fn of<'a>(
        blocks: impl IntoIterator<Item = &'a ChangeBlock>,
        is_applied: impl Fn(&BlockId) -> bool,
    ) -> Self {
        let (mut total, mut applied) = (0usize, 0usize);
        for block in blocks {
            total += 1;
            applied += usize::from(is_applied(&block.id));
        }
        match applied {
            0 => AppliedState::Unapplied,
            n if n == total => AppliedState::Applied,
            _ => AppliedState::PartiallyApplied,
        }
    }
}

/// Hex SHA-256 of a normalized block.
pub fn block_hash(normalized: &str) -> String {
    hex::encode(Sha256::digest(normalized.as_bytes()))
}

/// How a line of the diff of diffs relates the previously applied version of
/// a block to its current version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffOfDiffsChange {
    /// In both versions.
    Unchanged,
    /// Only in the previous (applied) version.
    Removed,
    /// Only in the current version.
    Added,
}

/// One line of a diff of diffs: a normalized block line (with its own
/// `-`/`+` prefix) and how it changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffOfDiffsLine {
    pub change: DiffOfDiffsChange,
    pub text: String,
}

/// Diff two normalized block texts line by line, to show what changed in a
/// block since it was applied.
pub fn diff_of_diffs(previous: &str, current: &str) -> Vec<DiffOfDiffsLine> {
    let diff = similar::TextDiff::from_lines(previous, current);
    diff.iter_all_changes()
        .map(|change| {
            let change_kind = match change.tag() {
                similar::ChangeTag::Equal => DiffOfDiffsChange::Unchanged,
                similar::ChangeTag::Delete => DiffOfDiffsChange::Removed,
                similar::ChangeTag::Insert => DiffOfDiffsChange::Added,
            };
            let text = change.value();
            DiffOfDiffsLine {
                change: change_kind,
                text: text.strip_suffix('\n').unwrap_or(text).to_owned(),
            }
        })
        .collect()
}

/// Normalize the removed/added lines of one run.
fn normalize(lines: &[DiffLine]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push(match line.kind {
            LineKind::Removed => '-',
            LineKind::Added => '+',
            LineKind::Context => continue,
        });
        out.push_str(&line.text);
        out.push('\n');
        if line.no_newline {
            out.push_str(NO_NEWLINE);
            out.push('\n');
        }
    }
    out
}

fn binary_text(file: &FileDiff) -> String {
    let mut out = String::new();
    if let Some(oid) = &file.old_oid {
        out.push_str(&format!("-binary {oid}\n"));
    }
    if let Some(oid) = &file.new_oid {
        out.push_str(&format!("+binary {oid}\n"));
    }
    out
}

fn metadata_text(file: &FileDiff) -> String {
    use crate::diff::FileStatus;
    let mut out = String::new();
    let old_path = file.old_path.as_deref().unwrap_or_default();
    let new_path = file.new_path.as_deref().unwrap_or_default();
    match file.status {
        FileStatus::Added => out.push_str(&format!(
            "new file mode {}\n",
            file.new_mode.as_deref().unwrap_or_default()
        )),
        FileStatus::Deleted => out.push_str(&format!(
            "deleted file mode {}\n",
            file.old_mode.as_deref().unwrap_or_default()
        )),
        FileStatus::Renamed => {
            out.push_str(&format!("rename from {old_path}\nrename to {new_path}\n"))
        }
        FileStatus::Copied => out.push_str(&format!("copy from {old_path}\ncopy to {new_path}\n")),
        FileStatus::Modified | FileStatus::TypeChanged => {}
    }
    if let (Some(old), Some(new)) = (&file.old_mode, &file.new_mode)
        && old != new
    {
        out.push_str(&format!("old mode {old}\nnew mode {new}\n"));
    }
    if out.is_empty() {
        let oid =
            |o: &Option<crate::oid::Oid>| o.as_ref().map(ToString::to_string).unwrap_or_default();
        out.push_str(&format!(
            "-object {}\n+object {}\n",
            oid(&file.old_oid),
            oid(&file.new_oid)
        ));
    }
    out
}

struct Draft {
    kind: BlockKind,
    normalized: String,
    old_start: u32,
    old_lines: u32,
    new_start: u32,
    new_lines: u32,
}

impl Draft {
    fn whole_file(kind: BlockKind, normalized: String) -> Self {
        Draft {
            kind,
            normalized,
            old_start: 0,
            old_lines: 0,
            new_start: 0,
            new_lines: 0,
        }
    }

    fn from_run(run: &Run, lines: &[DiffLine]) -> Self {
        Draft {
            kind: BlockKind::Text,
            normalized: normalize(&lines[run.lines.clone()]),
            old_start: run.old_start,
            old_lines: run.old_lines,
            new_start: run.new_start,
            new_lines: run.new_lines,
        }
    }
}

/// Compute a file's change blocks from its `-U0` hunks and map them onto its
/// display hunks (`display_runs[h]` are the runs of display hunk `h`).
pub(crate) fn attach_blocks(
    file: &mut FileDiff,
    zero_hunks: &[&PatchHunk],
    display_runs: &[Vec<Run>],
) {
    let mut drafts = Vec::new();
    if file.binary {
        drafts.push(Draft::whole_file(BlockKind::Binary, binary_text(file)));
    } else {
        for hunk in zero_hunks {
            let (lines, runs) = walk_hunk(hunk);
            drafts.extend(runs.iter().map(|run| Draft::from_run(run, &lines)));
        }
        if drafts.is_empty() {
            let kind = if file.pure_rename {
                BlockKind::PureRename
            } else {
                BlockKind::Metadata
            };
            drafts.push(Draft::whole_file(kind, metadata_text(file)));
        }
    }
    if file.noise {
        let joined = drafts
            .iter()
            .map(|d| d.normalized.as_str())
            .collect::<Vec<_>>()
            .join(NOISE_SEPARATOR);
        drafts = vec![Draft::whole_file(BlockKind::Noise, joined)];
    }

    let path = file.path().to_owned();
    let mut seen: HashMap<String, u32> = HashMap::new();
    file.blocks = drafts
        .into_iter()
        .map(|draft| {
            let hash = block_hash(&draft.normalized);
            let counter = seen.entry(hash.clone()).or_insert(0);
            let occurrence = *counter;
            *counter += 1;
            ChangeBlock {
                id: BlockId {
                    path: path.clone(),
                    hash,
                    occurrence,
                },
                kind: draft.kind,
                normalized: draft.normalized,
                old_start: draft.old_start,
                old_lines: draft.old_lines,
                new_start: draft.new_start,
                new_lines: draft.new_lines,
                hunk: None,
            }
        })
        .collect();

    if file.noise {
        // The single noise block covers every changed line of every hunk.
        for hunk in &mut file.hunks {
            hunk.blocks = vec![0];
            for line in &mut hunk.lines {
                if line.kind != LineKind::Context {
                    line.block = Some(0);
                }
            }
        }
        return;
    }

    let index: RunIndex = file
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == BlockKind::Text)
        .map(|(i, b)| ((b.old_start, b.old_lines, b.new_start, b.new_lines), i))
        .collect();
    for (h, runs) in display_runs.iter().enumerate() {
        for run in runs {
            let Some(&b) = index.get(&run_key(run)) else {
                continue;
            };
            let hunk = &mut file.hunks[h];
            for line in &mut hunk.lines[run.lines.clone()] {
                line.block = Some(b);
            }
            hunk.blocks.push(b);
            file.blocks[b].hunk = Some(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_hex_sha256() {
        assert_eq!(
            block_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn diff_of_diffs_shows_what_changed_since_applying() {
        let previous = "-old\n+new\n+extra\n";
        let current = "-old\n+newer\n+extra\n";
        let lines = diff_of_diffs(previous, current);
        let rendered: Vec<(DiffOfDiffsChange, &str)> =
            lines.iter().map(|l| (l.change, l.text.as_str())).collect();
        assert_eq!(
            rendered,
            vec![
                (DiffOfDiffsChange::Unchanged, "-old"),
                (DiffOfDiffsChange::Removed, "+new"),
                (DiffOfDiffsChange::Added, "+newer"),
                (DiffOfDiffsChange::Unchanged, "+extra"),
            ]
        );
    }

    #[test]
    fn applied_state_derives_from_blocks() {
        let block = |hash: &str| ChangeBlock {
            id: BlockId {
                path: "f".into(),
                hash: hash.into(),
                occurrence: 0,
            },
            kind: BlockKind::Text,
            normalized: String::new(),
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            hunk: Some(0),
        };
        let blocks = [block("a"), block("b")];
        assert_eq!(
            AppliedState::of(&blocks, |_| false),
            AppliedState::Unapplied
        );
        assert_eq!(
            AppliedState::of(&blocks, |id| id.hash == "a"),
            AppliedState::PartiallyApplied
        );
        assert_eq!(AppliedState::of(&blocks, |_| true), AppliedState::Applied);
        assert_eq!(AppliedState::of(&[], |_| true), AppliedState::Unapplied);
    }
}
