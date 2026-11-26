//! The applied-state re-check when a review moves from one revision to another (ticket 11).
//!
//! Every block of the new revision ends up in one of four groups:
//!
//! - **carried**: applied, because a record with its identity counts for the PR (its identity
//!   still exists, or another PR of the repository applied it);
//! - **reopened**: not applied, its identity is new (the previous pinned revision doesn't have
//!   it), and it overlaps the region of a block that was applied in the previous pinned revision
//!   and whose identity is gone. A block that was reopened before and still hasn't been applied
//!   counts as applied here, with the text applied back then, so a block stays reopened until the
//!   reviewer applies it again. A reopened block that reads as what had been applied counts as
//!   carried: its text is exactly that (its file was renamed, or an identical block above it came
//!   or went: only its identity changed), or only blank lines changed (a deleted function's blank
//!   line that git put on its other side after a rebase; story 212). There is nothing to re-read
//!   (see `super::counted`);
//! - **new**: not applied, not reopened, and its identity is new;
//! - the rest: unapplied blocks that the previous revision had too.
//!
//! **Regions.** Both revisions' blocks are placed on their head's side (new-side line ranges). The
//! previous block's range is carried into the new head's lines through the diff between the two
//! heads (with rename detection): unchanged lines move with the lines inserted or removed above
//! them, and a changed line maps to the whole range that replaced it. A block that only removes
//! lines sits between two lines, and touching counts as overlapping (two blocks of one diff never
//! touch: an unchanged line always separates them). Whole-file blocks (binary changes, pure
//! renames, noise files) overlap any block of the same file.
//!
//! **Limits.** The match is positional, not semantic: an applied block that the author moved
//! elsewhere in the file (or to another file) shows as new, not reopened; and a new block written
//! right next to a reworked one reopens too. Only blocks applied in the previous *pinned*
//! revision count, not blocks applied in other PRs that the new revision happens to touch.

use std::collections::{HashMap, HashSet};

use reviewer_git as git;
use reviewer_git::BlockId;

use super::AppliedSource;
use super::store::Reopened;

/// What a move does to applied state, before it is stored.
#[derive(Debug, Default)]
pub(crate) struct Recheck {
    /// The reopened records to store: blocks of the new revision, in diff order, with what had
    /// been applied (those whose text is still that count as carried, not reopened).
    pub records: Vec<(BlockId, Reopened)>,
    pub carried: u32,
    pub reopened: u32,
    pub new: u32,
    pub total: u32,
}

impl Recheck {
    /// Records `block` as reopened against `read`: carried if it reads as what was applied (the
    /// same text, or only blank lines changed: `reviewer_git::nothing_to_reread`).
    fn reopen(&mut self, block: &git::ChangeBlock, read: Reopened) {
        if git::nothing_to_reread(&read.previous, &block.normalized) {
            self.carried += 1;
        } else {
            self.reopened += 1;
        }
        self.records.push((block.id.clone(), read));
    }
}

/// Re-checks applied state from `previous` (the pinned revision's diff) to `next`. `heads` is the
/// diff from the previous head to the next one (`None` when the heads are the same commit);
/// `applied` and `reopened` are the PR's records as they count now.
pub(crate) fn recheck(
    previous: &git::Diff,
    next: &git::Diff,
    heads: Option<&git::Diff>,
    applied: &HashMap<BlockId, AppliedSource>,
    reopened: &HashMap<BlockId, Reopened>,
) -> Recheck {
    let previous_ids: HashSet<&BlockId> = previous.blocks().map(|block| &block.id).collect();
    let next_ids: HashSet<&BlockId> = next.blocks().map(|block| &block.id).collect();
    let maps = HeadMaps::new(heads);

    // Blocks of the previous revision that had been read and are gone now, placed in the next
    // head's lines: what a new block can reopen.
    let mut gone: HashMap<String, Vec<(Span, Reopened)>> = HashMap::new();
    for file in &previous.files {
        for block in &file.blocks {
            if next_ids.contains(&block.id) {
                continue;
            }
            let read = match (applied.get(&block.id), reopened.get(&block.id)) {
                (Some(source), _) => Reopened {
                    previous: block.normalized.clone(),
                    source: source.clone(),
                },
                (None, Some(stored)) => stored.clone(),
                (None, None) => continue,
            };
            let path = maps.path(file.path());
            let span = maps.span(file.path(), block);
            gone.entry(path.to_owned()).or_default().push((span, read));
        }
    }

    let mut out = Recheck::default();
    for file in &next.files {
        for block in &file.blocks {
            out.total += 1;
            if applied.contains_key(&block.id) {
                out.carried += 1;
                continue;
            }
            if let Some(stored) = reopened.get(&block.id) {
                // Reopened before and still not applied.
                out.reopen(block, stored.clone());
                continue;
            }
            if previous_ids.contains(&block.id) {
                continue;
            }
            let span = Span::of(block);
            let overlapping: Vec<&Reopened> = gone
                .get(file.path())
                .into_iter()
                .flatten()
                .filter(|(gone, _)| gone.overlaps(span))
                .map(|(_, read)| read)
                .collect();
            match overlapping.first() {
                Some(first) => out.reopen(
                    block,
                    Reopened {
                        previous: merged(&overlapping),
                        source: first.source.clone(),
                    },
                ),
                None => out.new += 1,
            }
        }
    }
    out
}

/// The text a reopened block is compared with when several applied blocks overlap it: their
/// removed lines, then their added lines, as one block would read.
fn merged(blocks: &[&Reopened]) -> String {
    if let [only] = blocks {
        return only.previous.clone();
    }
    let (mut removed, mut added, mut whole) = (String::new(), String::new(), String::new());
    for block in blocks {
        let is_text = block
            .previous
            .lines()
            .all(|line| matches!(line.as_bytes().first(), Some(b'-' | b'+' | b'\\')));
        if !is_text {
            // Not a text block (a rename, a noise file…): kept whole, after the text.
            whole.push_str(&block.previous);
            continue;
        }
        let mut last_removed = true;
        for line in block.previous.split_inclusive('\n') {
            // `\ No newline at end of file` follows its line.
            let to_removed = match line.as_bytes().first() {
                Some(b'-') => true,
                Some(b'+') => false,
                _ => last_removed,
            };
            last_removed = to_removed;
            if to_removed {
                removed.push_str(line);
            } else {
                added.push_str(line);
            }
        }
    }
    removed + &added + &whole
}

/// Where a block sits in its head's lines: `len` lines from line `start`, or, with `len` 0, the
/// position before line `start`. `None` for a whole-file block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span(Option<(u32, u32)>);

impl Span {
    const WHOLE_FILE: Span = Span(None);

    fn of(block: &git::ChangeBlock) -> Self {
        if block.kind == git::BlockKind::Text {
            Span(Some((block.new_start, block.new_lines)))
        } else {
            Self::WHOLE_FILE
        }
    }

    fn overlaps(self, other: Span) -> bool {
        let (Some((a, a_len)), Some((b, b_len))) = (self.0, other.0) else {
            return true;
        };
        match (a_len, b_len) {
            (0, 0) => a == b,
            (0, _) => b <= a && a <= b + b_len,
            (_, 0) => a <= b && b <= a + a_len,
            _ => a < b + b_len && b < a + a_len,
        }
    }
}

/// One changed run between the two heads: `old_lines` lines from `old_start` in the previous
/// head replaced by `new_lines` lines from `new_start` in the next one (a side with no lines sits
/// before its start line).
#[derive(Debug, Clone, Copy)]
struct Run {
    old_start: u32,
    old_lines: u32,
    new_start: u32,
    new_lines: u32,
}

/// How a file's lines moved between the two heads.
enum LineMap {
    /// The same lines (unchanged, or a rename without content changes).
    Same,
    Runs(Vec<Run>),
    /// Changed as a whole (binary): every block of the file overlaps.
    Whole,
}

/// The diff between the two heads, per path of the previous head.
struct HeadMaps {
    renamed: HashMap<String, String>,
    lines: HashMap<String, LineMap>,
}

impl HeadMaps {
    fn new(heads: Option<&git::Diff>) -> Self {
        let mut maps = HeadMaps {
            renamed: HashMap::new(),
            lines: HashMap::new(),
        };
        for file in heads.into_iter().flat_map(|diff| &diff.files) {
            let (Some(old), Some(new)) = (&file.old_path, &file.new_path) else {
                continue;
            };
            if old != new {
                maps.renamed.insert(old.clone(), new.clone());
            }
            let map = if file.binary {
                LineMap::Whole
            } else {
                let mut runs: Vec<Run> = file
                    .blocks
                    .iter()
                    .filter(|block| block.kind == git::BlockKind::Text)
                    .map(|block| Run {
                        old_start: block.old_start,
                        old_lines: block.old_lines,
                        new_start: block.new_start,
                        new_lines: block.new_lines,
                    })
                    .collect();
                runs.sort_by_key(|run| run.old_start);
                if runs.is_empty() {
                    LineMap::Same
                } else {
                    LineMap::Runs(runs)
                }
            };
            maps.lines.insert(old.clone(), map);
        }
        maps
    }

    /// The path a file of the previous head has in the next one.
    fn path<'a>(&'a self, path: &'a str) -> &'a str {
        self.renamed.get(path).map_or(path, String::as_str)
    }

    /// Where a block of the previous revision's file `path` sits in the next head's lines.
    fn span(&self, path: &str, block: &git::ChangeBlock) -> Span {
        let Span(Some((start, len))) = Span::of(block) else {
            return Span::WHOLE_FILE;
        };
        match self.lines.get(path) {
            None | Some(LineMap::Same) => Span(Some((start, len))),
            Some(LineMap::Whole) => Span::WHOLE_FILE,
            Some(LineMap::Runs(runs)) if len == 0 => Span(Some(map_position(runs, start))),
            Some(LineMap::Runs(runs)) => {
                let (first, _) = map_line(runs, start);
                let (last, last_len) = map_line(runs, start + len - 1);
                let end = (last + last_len).max(first);
                Span(Some((first, end - first)))
            }
        }
    }
}

/// Where line `line` of the previous head is in the next one: itself, or the run that replaced
/// it.
fn map_line(runs: &[Run], line: u32) -> (u32, u32) {
    let mut shift: i64 = 0;
    for run in runs {
        if run.old_lines > 0 && run.old_start <= line && line < run.old_start + run.old_lines {
            return (run.new_start, run.new_lines);
        }
        if run.old_start + run.old_lines <= line {
            shift += i64::from(run.new_lines) - i64::from(run.old_lines);
        } else {
            break;
        }
    }
    (shifted(line, shift), 1)
}

/// Where the position before line `line` of the previous head is in the next one: the same
/// position, or the run that replaced line `line` (or was inserted right there).
fn map_position(runs: &[Run], line: u32) -> (u32, u32) {
    let mut shift: i64 = 0;
    for run in runs {
        let replaced =
            run.old_lines > 0 && run.old_start <= line && line < run.old_start + run.old_lines;
        let inserted_here = run.old_lines == 0 && run.old_start == line;
        if replaced || inserted_here {
            return (run.new_start, run.new_lines);
        }
        if run.old_start + run.old_lines <= line {
            shift += i64::from(run.new_lines) - i64::from(run.old_lines);
        } else {
            break;
        }
    }
    (shifted(line, shift), 0)
}

fn shifted(line: u32, shift: i64) -> u32 {
    u32::try_from((i64::from(line) + shift).max(0)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(old_start: u32, old_lines: u32, new_start: u32, new_lines: u32) -> Run {
        Run {
            old_start,
            old_lines,
            new_start,
            new_lines,
        }
    }

    #[test]
    fn lines_move_with_the_changes_above_them() {
        // Two lines inserted before line 3, line 10 replaced by three lines, line 20 deleted.
        let runs = [run(3, 0, 3, 2), run(10, 1, 12, 3), run(20, 1, 24, 0)];
        assert_eq!(map_line(&runs, 1), (1, 1));
        assert_eq!(map_line(&runs, 3), (5, 1));
        assert_eq!(map_line(&runs, 10), (12, 3));
        assert_eq!(map_line(&runs, 11), (15, 1));
        assert_eq!(map_line(&runs, 20), (24, 0));
        assert_eq!(map_line(&runs, 21), (24, 1));
        assert_eq!(
            map_position(&runs, 3),
            (3, 2),
            "lines were inserted right there"
        );
        assert_eq!(map_position(&runs, 4), (6, 0));
        assert_eq!(map_position(&runs, 21), (24, 0));
    }

    #[test]
    fn spans_overlap_when_they_share_lines_or_touch_a_position() {
        let span = |start, len| Span(Some((start, len)));
        assert!(span(10, 2).overlaps(span(11, 1)));
        assert!(!span(10, 1).overlaps(span(11, 1)), "neighbouring lines");
        assert!(span(10, 1).overlaps(span(11, 0)), "a deletion right below");
        assert!(span(10, 0).overlaps(span(10, 0)));
        assert!(!span(10, 0).overlaps(span(12, 0)));
        assert!(Span::WHOLE_FILE.overlaps(span(1, 1)));
    }

    #[test]
    fn several_applied_blocks_merge_into_one_previous_text() {
        let read = |previous: &str| Reopened {
            previous: previous.into(),
            source: AppliedSource {
                number: 1,
                revision: 1,
                head_oid: "0".repeat(40),
                applied_at: String::new(),
                title: None,
            },
        };
        let (a, b) = (
            read("-a\n+A\n"),
            read("-b\n\\ No newline at end of file\n+B\n"),
        );
        assert_eq!(
            merged(&[&a, &b]),
            "-a\n-b\n\\ No newline at end of file\n+A\n+B\n"
        );
    }
}
