//! Placing existing GitHub review threads on the pinned revision.

use std::collections::BTreeMap;

use reviewer_git::FileDiff;
use reviewer_github::{DiffSide, ReviewThread, ThreadSubject};
use serde::{Deserialize, Serialize};

use crate::model::{Anchor, CONTEXT_LINES, LineAnchor, RevisionRef, Selection, Subject};
use crate::reanchor::{Engine, OrphanReason, ProbableReason, Reanchored};
use crate::view::{RevisionView, TextRequest, texts_needed};

/// Where GitHub says a thread is (R7, or a pending review's thread for R10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadLocation {
    /// The file's path at the head GitHub positions the thread on.
    pub path: String,
    pub subject: ThreadSubject,
    pub side: DiffSide,
    pub start_side: Option<DiffSide>,
    /// Last line on `commit`; `None` when outdated or file-level.
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    /// Last line on `original_commit`.
    pub original_line: Option<u32>,
    pub original_start_line: Option<u32>,
    pub is_outdated: bool,
    /// The commit GitHub currently positions the thread on.
    pub commit: Option<String>,
    /// The commit the thread was written on.
    pub original_commit: Option<String>,
    /// The first comment's diff hunk: the hunk on `original_commit`, up to
    /// and including the commented line.
    pub diff_hunk: String,
}

impl From<&ReviewThread> for ThreadLocation {
    fn from(thread: &ReviewThread) -> Self {
        let first = thread.comments.first();
        ThreadLocation {
            path: thread.path.clone(),
            subject: thread.subject,
            side: thread.diff_side,
            start_side: thread.start_diff_side,
            line: thread.line,
            start_line: thread.start_line,
            original_line: thread.original_line,
            original_start_line: thread.original_start_line,
            is_outdated: thread.is_outdated,
            commit: first.and_then(|c| c.commit_oid.clone()),
            original_commit: thread.original_commit_oid().map(str::to_owned),
            diff_hunk: first.map(|c| c.diff_hunk.clone()).unwrap_or_default(),
        }
    }
}

/// How well a placed thread fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    Carried,
    Probable {
        confidence: u8,
        reason: ProbableReason,
    },
}

/// Where a thread shows on the pinned revision.
// Returned by value once per thread, like `Reanchored`; boxing the anchor
// would only make callers' matching clumsier.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThreadPlacement {
    /// Inline at `anchor` (line or file level).
    Placed { anchor: Anchor, fit: Fit },
    /// Listed in the Outdated section.
    Outdated(OrphanReason),
}

impl ThreadLocation {
    /// The anchor the thread was written at, in order of preference:
    ///
    /// 1. GitHub's current position (`line`, not outdated) on a view whose
    ///    head is `commit`;
    /// 2. its original position (`original_line`) on a view whose head is
    ///    `original_commit`;
    /// 3. its original position read from `diff_hunk` (commented lines and
    ///    the context above them; no block identity), on `original_commit`.
    ///
    /// Also used to import a pending review's comments as drafts.
    pub fn source_anchor(&self, views: &[RevisionView<'_>]) -> Option<Anchor> {
        self.source(&views.iter().collect::<Vec<_>>())
    }

    /// The texts placing this thread on the revision whose diff is `files`
    /// would read.
    pub fn texts_needed(&self, files: &[FileDiff]) -> Vec<TextRequest> {
        let subject = match self.subject {
            ThreadSubject::File => Subject::File,
            ThreadSubject::Line => Subject::Lines(LineAnchor {
                side: self.side,
                start: 1,
                end: 1,
                text: Vec::new(),
                before: Vec::new(),
                after: Vec::new(),
                block: None,
                in_diff: false,
            }),
        };
        let stub = Anchor {
            revision: RevisionRef::new("", ""),
            old_path: Some(self.path.clone()),
            new_path: Some(self.path.clone()),
            file_in_diff: true,
            subject,
        };
        texts_needed(files, [&stub])
    }

    fn source(&self, views: &[&RevisionView<'_>]) -> Option<Anchor> {
        let on = |commit: &Option<String>| -> Vec<&RevisionView<'_>> {
            let commit = commit.as_deref().unwrap_or_default();
            views
                .iter()
                .copied()
                .filter(|v| v.revision.has_head(commit))
                .collect()
        };
        if self.subject == ThreadSubject::File {
            return on(&self.original_commit)
                .into_iter()
                .chain(on(&self.commit))
                .find_map(|v| Anchor::capture(v, &self.path, Selection::File).ok())
                .or_else(|| {
                    Some(Anchor {
                        revision: self.original_revision(),
                        old_path: Some(self.path.clone()),
                        new_path: Some(self.path.clone()),
                        file_in_diff: true,
                        subject: Subject::File,
                    })
                });
        }
        if !self.is_outdated
            && let Some(line) = self.line
        {
            let selection = self.selection(self.start_line, line);
            if let Some(anchor) = on(&self.commit)
                .into_iter()
                .find_map(|v| Anchor::capture(v, &self.path, selection).ok())
            {
                return Some(anchor);
            }
        }
        let end = self.original_line?;
        let selection = self.selection(self.original_start_line, end);
        on(&self.original_commit)
            .into_iter()
            .find_map(|v| Anchor::capture(v, &self.path, selection).ok())
            .or_else(|| self.diff_hunk_anchor(selection))
    }

    /// One side only: a range whose start is on the other side is reduced to
    /// its last line.
    fn selection(&self, start: Option<u32>, end: u32) -> Selection {
        let same_side = self.start_side.is_none_or(|s| s == self.side);
        let start = start.filter(|s| same_side && *s <= end).unwrap_or(end);
        Selection::lines(self.side, start, end)
    }

    fn original_revision(&self) -> RevisionRef {
        let commit = self
            .original_commit
            .clone()
            .or_else(|| self.commit.clone())
            .unwrap_or_default();
        RevisionRef::new(format!("github:{commit}"), commit)
    }

    fn diff_hunk_anchor(&self, selection: Selection) -> Option<Anchor> {
        let Selection::Lines { side, start, end } = selection else {
            return None;
        };
        let lines = hunk_lines(&self.diff_hunk, side);
        lines.get(&end)?;
        let mut first = end;
        while first > start && lines.contains_key(&(first - 1)) {
            first -= 1;
        }
        let text = (first..=end)
            .filter_map(|n| lines.get(&n).cloned())
            .collect();
        let mut before: Vec<String> = (1..=CONTEXT_LINES as u32)
            .map_while(|k| first.checked_sub(k).and_then(|n| lines.get(&n)).cloned())
            .collect();
        before.reverse();
        Some(Anchor {
            revision: self.original_revision(),
            old_path: Some(self.path.clone()),
            new_path: Some(self.path.clone()),
            file_in_diff: true,
            subject: Subject::Lines(LineAnchor {
                side,
                start: first,
                end,
                text,
                before,
                after: Vec::new(),
                block: None,
                in_diff: true,
            }),
        })
    }
}

/// Place one thread on `pinned`. `others` are views of other revisions the
/// thread may have been written on (matched by head commit); they make
/// placement exact where the diff hunk alone would only be probable.
///
/// GitHub's `isOutdated` only decides whether its `line` can be trusted (it
/// is null then anyway). An outdated thread whose lines are still found is
/// placed inline (the caller shows its outdated flag); only threads the
/// engine orphans go to the Outdated section.
pub fn place_thread(
    thread: &ThreadLocation,
    pinned: &RevisionView<'_>,
    others: &[RevisionView<'_>],
) -> ThreadPlacement {
    place(&mut Engine::new(pinned), thread, others)
}

/// Place many threads on `pinned`, in input order.
pub fn place_threads<'t, K>(
    threads: impl IntoIterator<Item = (K, &'t ThreadLocation)>,
    pinned: &RevisionView<'_>,
    others: &[RevisionView<'_>],
) -> Vec<(K, ThreadPlacement)> {
    let mut engine = Engine::new(pinned);
    threads
        .into_iter()
        .map(|(key, thread)| (key, place(&mut engine, thread, others)))
        .collect()
}

fn place(
    engine: &mut Engine<'_, '_>,
    thread: &ThreadLocation,
    others: &[RevisionView<'_>],
) -> ThreadPlacement {
    let mut views: Vec<&RevisionView<'_>> = vec![engine.view()];
    views.extend(others);
    let Some(source) = thread.source(&views) else {
        return ThreadPlacement::Outdated(OrphanReason::PositionUnknown);
    };
    match engine.reanchor(&source) {
        Reanchored::Carried(anchor) => ThreadPlacement::Placed {
            anchor,
            fit: Fit::Carried,
        },
        Reanchored::Probable(s) => ThreadPlacement::Placed {
            anchor: s.anchor,
            fit: Fit::Probable {
                confidence: s.confidence,
                reason: s.reason,
            },
        },
        Reanchored::Orphaned(reason) => ThreadPlacement::Outdated(reason),
    }
}

/// The lines of `side` a GitHub diff hunk shows, by line number.
fn hunk_lines(diff_hunk: &str, side: DiffSide) -> BTreeMap<u32, String> {
    let mut out = BTreeMap::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    let raw: Vec<&str> = diff_hunk.split('\n').collect();
    let count = if raw.last() == Some(&"") {
        raw.len() - 1
    } else {
        raw.len()
    };
    for line in &raw[..count] {
        if line.starts_with("@@") {
            if let Some((o, n)) = parse_header(line) {
                (old, new) = (o, n);
                in_hunk = true;
            }
            continue;
        }
        if !in_hunk {
            continue;
        }
        let (marker, text) = match line.char_indices().nth(1) {
            Some((i, _)) => (&line[..i], &line[i..]),
            None => (*line, ""),
        };
        let (on_old, on_new) = match marker {
            "+" => (false, true),
            "-" => (true, false),
            " " | "" => (true, true),
            _ => continue,
        };
        let number = match side {
            DiffSide::Left if on_old => Some(old),
            DiffSide::Right if on_new => Some(new),
            _ => None,
        };
        if let Some(n) = number {
            out.insert(n, text.to_owned());
        }
        old += u32::from(on_old);
        new += u32::from(on_new);
    }
    out
}

/// The first old and new line numbers of a `@@ -a,b +c,d @@` header (a side
/// with no lines names the line before the change).
fn parse_header(header: &str) -> Option<(u32, u32)> {
    let rest = header.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let first = |range: &str| -> Option<u32> {
        let (start, count) = range.split_once(',').unwrap_or((range, "1"));
        let (start, count): (u32, u32) = (start.parse().ok()?, count.parse().ok()?);
        Some(if count == 0 { start + 1 } else { start })
    };
    Some((first(old)?, first(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_sides_of_a_diff_hunk() {
        let hunk = "@@ -10,4 +10,5 @@ def f():\n     a = 1\n-    b = 2\n+    b = 3\n+    c = 4\n     d = 5";
        let right = hunk_lines(hunk, DiffSide::Right);
        assert_eq!(
            right
                .iter()
                .map(|(n, t)| (*n, t.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (10, "    a = 1"),
                (11, "    b = 3"),
                (12, "    c = 4"),
                (13, "    d = 5")
            ]
        );
        let left = hunk_lines(hunk, DiffSide::Left);
        assert_eq!(
            left.iter()
                .map(|(n, t)| (*n, t.as_str()))
                .collect::<Vec<_>>(),
            vec![(10, "    a = 1"), (11, "    b = 2"), (12, "    d = 5")]
        );
    }

    #[test]
    fn handles_empty_sides_markers_and_blank_context() {
        let hunk = "@@ -3,0 +4,2 @@\n+x\n+y\n\\ No newline at end of file\n";
        let right = hunk_lines(hunk, DiffSide::Right);
        assert_eq!(right.keys().copied().collect::<Vec<_>>(), vec![4, 5]);
        let blank = hunk_lines("@@ -1,3 +1,3 @@\n a\n\n b\n", DiffSide::Right);
        assert_eq!(blank.get(&2).map(String::as_str), Some(""));
        assert_eq!(blank.get(&3).map(String::as_str), Some("b"));
        assert!(hunk_lines("not a hunk", DiffSide::Right).is_empty());
    }
}
