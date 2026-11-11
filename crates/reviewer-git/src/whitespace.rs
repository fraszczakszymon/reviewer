//! Hiding whitespace-only changes ([`DiffOptions::ignore_whitespace`], `git
//! diff -w`, GitHub's `?w=1`).
//!
//! Applied state is keyed on the change blocks of the **normal** diff, so
//! hiding whitespace never changes a file's blocks or their identities: only
//! the display hunks are swapped for the `-w` ones, and their lines are mapped
//! back onto the normal blocks.
//!
//! - **Mapping.** Both diffs number the same two blobs, so a line number names
//!   the same line in both. A removed `-w` line belongs to the normal block
//!   that removes the same old-side line; an added one to the normal block
//!   that adds the same new-side line.
//! - **Unmapped lines.** When a file has several lines that are equal once
//!   whitespace is ignored, the two diffs can align them differently, and a
//!   line `-w` shows as changed may be context in the normal diff. Such a line
//!   has no block (`block: None`): it's shown as a change, but no applied
//!   state addresses it.
//! - **Blocks.** A block that only changes whitespace is shown in no hunk (its
//!   `hunk` is `None`) and keeps its applied state. A block that mixes
//!   whitespace and real edits shows through its real lines only; applying it
//!   applies the whole block. Each hunk lists the blocks its lines map to.
//! - **Files.** A file whose changes are all whitespace stays listed, without
//!   hunks, so the file list and every block are the same in both modes.
//!   Additions and deletions count the shown lines. A noise file keeps its
//!   single block and every changed line maps to it; binary files are
//!   unaffected.
//!
//! The `-w` patch prints a subsequence of the normal patch's sections (it
//! drops files with nothing but whitespace changes and no rename, mode or
//! creation header) with identical `diff --git` lines, so sections are matched
//! to files by that line, in order.
//!
//! [`DiffOptions::ignore_whitespace`]: crate::DiffOptions::ignore_whitespace

use std::collections::HashMap;

use crate::blocks::BlockKind;
use crate::diff::{Diff, DisplayHunk, FileDiff, LineKind, PatchSection, walk_hunk};
use crate::error::{Error, Result};

/// Replace the display hunks of `diff` (a normal diff) with the `-w` patch's
/// `sections`. `owners` lists, for every section of the normal `-U3` patch, the
/// index of its file and its header line.
pub(crate) fn hide_whitespace(
    diff: &mut Diff,
    owners: &[(usize, Vec<u8>)],
    sections: Vec<PatchSection>,
) -> Result<()> {
    let mut per_file: Vec<Vec<PatchSection>> = diff.files.iter().map(|_| Vec::new()).collect();
    let mut next = 0;
    for section in sections {
        let offset = owners[next..]
            .iter()
            .position(|(_, header)| *header == section.header)
            .ok_or_else(|| {
                Error::Parse(format!(
                    "the whitespace-insensitive diff has a section the diff doesn't: {}",
                    String::from_utf8_lossy(&section.header)
                ))
            })?;
        let (file, _) = owners[next + offset];
        next += offset + 1;
        if let Some(slot) = per_file.get_mut(file) {
            slot.push(section);
        }
    }
    for (file, sections) in diff.files.iter_mut().zip(per_file) {
        show_without_whitespace(file, &sections);
    }
    Ok(())
}

fn show_without_whitespace(file: &mut FileDiff, sections: &[PatchSection]) {
    if file.binary {
        return;
    }
    // Normal blocks by the old-side lines they remove and the new-side lines
    // they add.
    let mut removed: HashMap<u32, usize> = HashMap::new();
    let mut added: HashMap<u32, usize> = HashMap::new();
    for (index, block) in file.blocks.iter().enumerate() {
        if block.kind != BlockKind::Text {
            continue;
        }
        for line in block.old_start..block.old_start + block.old_lines {
            removed.insert(line, index);
        }
        for line in block.new_start..block.new_start + block.new_lines {
            added.insert(line, index);
        }
    }

    let mut hunks = Vec::new();
    for hunk in sections.iter().flat_map(|s| &s.hunks) {
        let (mut lines, _) = walk_hunk(hunk);
        let mut blocks = Vec::new();
        for line in &mut lines {
            line.block = match line.kind {
                LineKind::Context => None,
                _ if file.noise => Some(0),
                LineKind::Removed => line.old_line.and_then(|n| removed.get(&n).copied()),
                LineKind::Added => line.new_line.and_then(|n| added.get(&n).copied()),
            };
            if let Some(block) = line.block
                && !blocks.contains(&block)
            {
                blocks.push(block);
            }
        }
        blocks.sort_unstable();
        hunks.push(DisplayHunk {
            old_start: hunk.old_start,
            old_lines: hunk.old_lines,
            new_start: hunk.new_start,
            new_lines: hunk.new_lines,
            section: hunk.section.clone(),
            lines,
            blocks,
        });
    }

    // Each text block points at the first hunk showing it, or none.
    for block in &mut file.blocks {
        if block.kind == BlockKind::Text {
            block.hunk = None;
        }
    }
    for (index, hunk) in hunks.iter().enumerate() {
        for &b in &hunk.blocks {
            if let Some(block) = file.blocks.get_mut(b)
                && block.kind == BlockKind::Text
                && block.hunk.is_none()
            {
                block.hunk = Some(index);
            }
        }
    }

    let count = |kind: LineKind| {
        hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind == kind)
            .count() as u32
    };
    file.additions = count(LineKind::Added);
    file.deletions = count(LineKind::Removed);
    file.hunks = hunks;
}
