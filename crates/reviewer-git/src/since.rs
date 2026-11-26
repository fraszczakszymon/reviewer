//! What changed in a reopened block since it was viewed (spec: user story 210), as a plain diff of
//! code: the block's region as the reviewer saw it, then as it is now.
//!
//! A block reopens when the author reworked a change the reviewer had viewed. Both versions are
//! kept as normalized texts (removed lines `-…`, then added lines `+…`). The region **as seen** is
//! the block's removed lines now (what it replaces in the current base) with the viewed change
//! applied: the block's removed lines that the viewed change removed too (matched line by line)
//! give way to the previously added lines, and the others stay. When none match (the base around
//! the change moved too), the region as seen is the previously added lines alone. The region
//! **now** is the block's added lines. The diff from one to the other is what changed since: lines
//! only in the version seen are removed, lines only in the current one added, the rest unchanged.
//! The base itself never shows: it is what ⌥ shows, the PR's own diff.
//!
//! **Nothing to re-read** ([`nothing_to_reread`], story 212): when the only lines that changed are
//! blank, the block reads as it did. That's typically a deletion between blank lines whose blank
//! line git attributes to the other side after a rebase: another text, the same code.

use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffTag, capture_diff_slices};

/// How a line of a reopened block relates the version seen to the version now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SinceChange {
    /// In both: unchanged since it was viewed.
    Unchanged,
    /// Only in the version seen.
    Removed,
    /// Only in the version now.
    Added,
}

/// One line of what changed in a block since it was viewed: code, without a `-`/`+` prefix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinceLine {
    pub change: SinceChange,
    pub text: String,
    /// For a line of the version now (unchanged or added): its index among the block's added
    /// lines, so the caller can number it.
    pub index: Option<u32>,
}

/// The removed and added lines of a normalized block (git's `\ No newline` markers left out).
fn sides(normalized: &str) -> (Vec<&str>, Vec<&str>) {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    // Not `lines()`: a CRLF file's `\r` stays part of the line, as in the diff.
    for line in normalized.split_terminator('\n') {
        if let Some(text) = line.strip_prefix('-') {
            removed.push(text);
        } else if let Some(text) = line.strip_prefix('+') {
            added.push(text);
        }
    }
    (removed, added)
}

/// The block's region as seen: `now_removed` with the `before_removed` → `before_added` change
/// applied: the lines of `now_removed` matching `before_removed` (line by line, in order) give way
/// to `before_added`, placed where the first of them was; with no line matching, `before_added`
/// alone.
fn as_seen<'a>(
    now_removed: &[&'a str],
    before_removed: &[&'a str],
    before_added: &[&'a str],
) -> Vec<&'a str> {
    if before_removed.is_empty() {
        // An insertion: where it went among the lines the block removes now isn't known; before
        // them reads naturally.
        let mut seen = before_added.to_vec();
        seen.extend_from_slice(now_removed);
        return seen;
    }
    let mut matched = vec![false; now_removed.len()];
    for op in capture_diff_slices(Algorithm::Myers, before_removed, now_removed) {
        let (tag, _, news) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            for index in news {
                matched[index] = true;
            }
        }
    }
    let Some(first) = matched.iter().position(|&m| m) else {
        return before_added.to_vec();
    };
    let mut seen = Vec::with_capacity(now_removed.len() + before_added.len());
    for (index, line) in now_removed.iter().enumerate() {
        if index == first {
            seen.extend_from_slice(before_added);
        }
        if !matched[index] {
            seen.push(*line);
        }
    }
    seen
}

/// What changed in a block since it was viewed: `previous` is the normalized text viewed,
/// `current` the block's normalized text now. See the module docs.
pub fn since_viewed(previous: &str, current: &str) -> Vec<SinceLine> {
    let (before_removed, before_added) = sides(previous);
    let (now_removed, now_added) = sides(current);
    let seen = as_seen(&now_removed, &before_removed, &before_added);
    let mut out = Vec::with_capacity(seen.len() + now_added.len());
    for op in capture_diff_slices(Algorithm::Myers, &seen, &now_added) {
        let (tag, olds, news) = op.as_tag_tuple();
        match tag {
            DiffTag::Equal => out.extend(news.map(|index| SinceLine {
                change: SinceChange::Unchanged,
                text: now_added[index].to_owned(),
                index: Some(index as u32),
            })),
            DiffTag::Delete => out.extend(olds.map(|index| SinceLine {
                change: SinceChange::Removed,
                text: seen[index].to_owned(),
                index: None,
            })),
            DiffTag::Insert => out.extend(news.map(|index| SinceLine {
                change: SinceChange::Added,
                text: now_added[index].to_owned(),
                index: Some(index as u32),
            })),
            DiffTag::Replace => {
                out.extend(olds.map(|index| SinceLine {
                    change: SinceChange::Removed,
                    text: seen[index].to_owned(),
                    index: None,
                }));
                out.extend(news.map(|index| SinceLine {
                    change: SinceChange::Added,
                    text: now_added[index].to_owned(),
                    index: Some(index as u32),
                }));
            }
        }
    }
    out
}

/// Whether a reopened block reads as it did when it was viewed: the same text, or only blank lines
/// changed (see the module docs). Such a block counts as viewed.
pub fn nothing_to_reread(previous: &str, current: &str) -> bool {
    previous == current
        || since_viewed(previous, current)
            .iter()
            .all(|line| line.change == SinceChange::Unchanged || line.text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(lines: &[SinceLine]) -> Vec<(SinceChange, &str, Option<u32>)> {
        lines
            .iter()
            .map(|line| (line.change, line.text.as_str(), line.index))
            .collect()
    }

    use SinceChange::{Added, Removed, Unchanged};

    #[test]
    fn a_reworked_line_reads_as_what_was_seen_then_what_is_there_now() {
        let since = since_viewed("-line 40\n+line forty\n", "-line 40\n+line FORTY\n");
        assert_eq!(
            shown(&since),
            [
                (Removed, "line forty", None),
                (Added, "line FORTY", Some(0))
            ],
            "the base's `line 40` doesn't show: it's in neither version"
        );
    }

    #[test]
    fn a_change_that_grew_over_a_base_line_shows_that_line_changing() {
        // The viewed change replaced line 11; the block now replaces lines 10 and 11.
        let since = since_viewed(
            "-line 11\n+line eleven\n",
            "-line 10\n-line 11\n+line ten\n+line eleven\n",
        );
        assert_eq!(
            shown(&since),
            [
                (Removed, "line 10", None),
                (Added, "line ten", Some(0)),
                (Unchanged, "line eleven", Some(1)),
            ]
        );
    }

    #[test]
    fn a_deletion_whose_blank_line_slid_to_the_other_side_has_nothing_to_reread() {
        // The same function deleted, with git putting the blank line between it and its
        // neighbour above it, then (after a rebase) below it.
        let before = "-\n-def due():\n-    return None\n-\n";
        let after = "-def due():\n-    return None\n-\n-\n";
        assert!(nothing_to_reread(before, after));
        assert!(nothing_to_reread(after, after));
        // A line the base changed inside the deleted code is new to the reviewer: it shows.
        let changed = "-def due():\n-    return 0\n-\n";
        assert!(!nothing_to_reread(
            "-def due():\n-    return None\n-\n",
            changed
        ));
        assert_eq!(
            shown(&since_viewed("-def due():\n-    return None\n-\n", changed)),
            [(Removed, "    return 0", None)]
        );
        // Re-indenting a line is a change, a blank line isn't.
        assert!(!nothing_to_reread(
            "+    if ready:\n+        go()\n",
            "+    if ready:\n+      go()\n"
        ));
        assert!(nothing_to_reread(
            "+def f():\n+    pass\n",
            "+def f():\n+    pass\n+\n"
        ));
    }

    #[test]
    fn insertions_and_unfound_bases_fall_back_to_what_was_added() {
        let since = since_viewed("+one\n+two\n", "+one\n+2\n+three\n");
        assert_eq!(
            shown(&since),
            [
                (Unchanged, "one", Some(0)),
                (Removed, "two", None),
                (Added, "2", Some(1)),
                (Added, "three", Some(2)),
            ]
        );
        // The base lines the viewed change replaced are gone from the block now.
        let since = since_viewed("-old\n+new\n", "-other\n+newer\n");
        assert_eq!(
            shown(&since),
            [(Removed, "new", None), (Added, "newer", Some(0))]
        );
        // A block that now only removes: everything seen goes.
        let since = since_viewed("-a\n+A\n", "-a\n\\ No newline at end of file\n");
        assert_eq!(shown(&since), [(Removed, "A", None)]);
    }
}
