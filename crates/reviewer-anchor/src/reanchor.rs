//! Re-anchoring: carried, probable or orphaned.

use std::collections::HashMap;

use reviewer_git::{BlockKind, FileDiff, FileStatus};
use reviewer_github::DiffSide;
use serde::{Deserialize, Serialize};

use crate::capture::{block_span, capture_lines, file_anchor};
use crate::matching::{Needle, Target, find};
use crate::model::{Anchor, LineAnchor, Subject};
use crate::view::{Located, Lookup, RevisionView};

/// Where an anchor lands on another revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reanchored {
    /// Moved without asking: its change block still exists (lines remapped
    /// exactly), or, outside any block, its text and surroundings were found
    /// unchanged in exactly one place. File-level: the file still exists.
    Carried(Anchor),
    /// Found nearby but not certain; confirm, move or dismiss.
    Probable(Suggestion),
    /// Cannot be placed; move, dismiss or convert to a PR comment.
    Orphaned(OrphanReason),
}

impl Reanchored {
    /// The anchor on the new revision, when there is one.
    pub fn anchor(&self) -> Option<&Anchor> {
        match self {
            Reanchored::Carried(anchor) => Some(anchor),
            Reanchored::Probable(s) => Some(&s.anchor),
            Reanchored::Orphaned(_) => None,
        }
    }
}

/// A suggested position for a probable anchor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    /// Captured afresh at the suggested lines of the new revision.
    pub anchor: Anchor,
    /// Percent, below 100.
    pub confidence: u8,
    pub reason: ProbableReason,
}

/// Why an anchor is only probable. When several apply, the first in this
/// order is reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProbableReason {
    /// Only some of the commented lines were found; the suggestion spans the
    /// ones that were.
    PartiallyFound { found: u32, total: u32 },
    /// The commented lines were edited (found by similarity).
    LinesEdited,
    /// Only whitespace changed in the commented lines.
    WhitespaceChanged,
    /// The same text and surroundings appear in several places; the one
    /// nearest the old position was chosen.
    Ambiguous { candidates: u32 },
    /// The containing change block changed (or left the diff), but the lines
    /// are intact.
    BlockChanged,
    /// The lines are intact but what surrounds them changed.
    ContextChanged,
}

/// Why an anchor cannot be placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrphanReason {
    /// The new revision deletes the file.
    FileDeleted,
    /// The file is not in the new revision (not in its diff, and no text was
    /// given for it), or has no such side there.
    FileNotFound,
    /// The commented lines are gone.
    LinesNotFound,
    /// The file has no text to search (binary, or no text was given and no
    /// hunk shows that side).
    TextUnavailable,
    /// A thread's position could not be worked out from what GitHub reports.
    PositionUnknown,
}

/// Counts of a batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub carried: usize,
    pub probable: usize,
    pub orphaned: usize,
}

impl Summary {
    pub fn total(&self) -> usize {
        self.carried + self.probable + self.orphaned
    }

    /// Anchors the reviewer has to look at (probable and orphaned).
    pub fn needs_triage(&self) -> usize {
        self.probable + self.orphaned
    }

    fn count(&mut self, outcome: &Reanchored) {
        match outcome {
            Reanchored::Carried(_) => self.carried += 1,
            Reanchored::Probable(_) => self.probable += 1,
            Reanchored::Orphaned(_) => self.orphaned += 1,
        }
    }
}

/// The result of re-anchoring a batch: a summary, then each anchor's outcome
/// in input order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Triage<K> {
    pub summary: Summary,
    pub results: Vec<(K, Reanchored)>,
}

impl<K> Triage<K> {
    /// The results that were not carried, in input order.
    pub fn to_triage(&self) -> impl Iterator<Item = &(K, Reanchored)> {
        self.results
            .iter()
            .filter(|(_, r)| !matches!(r, Reanchored::Carried(_)))
    }
}

/// Re-anchor `anchor` onto the revision in `target`.
///
/// - **Same revision:** carried unchanged.
/// - **File:** found by its RIGHT path, its LEFT path, then any extra renames
///   ([`RevisionView::with_rename`]); a rename in the new diff is followed.
///   Not in the diff, the file exists only if its text was given.
/// - **Carried by block:** the containing block's identity (hash and
///   occurrence) exists in the new file. The range shifts by the block's
///   move, and every commented line must read the same there.
/// - **Carried by text:** outside any block, the commented lines and their
///   captured surroundings appear unchanged, contiguously, in exactly one
///   place.
/// - **Probable:** otherwise, the content match described in the
///   `matching` module (the nearest of equally good places wins, then the
///   lower line).
/// - **Orphaned:** no acceptable match, or the file is gone.
pub fn reanchor(anchor: &Anchor, target: &RevisionView<'_>) -> Reanchored {
    Engine::new(target).reanchor(anchor)
}

/// Re-anchor many anchors onto one revision (texts are indexed once per
/// file) and count the outcomes.
pub fn reanchor_all<'x, K>(
    anchors: impl IntoIterator<Item = (K, &'x Anchor)>,
    target: &RevisionView<'_>,
) -> Triage<K> {
    let mut engine = Engine::new(target);
    let mut summary = Summary::default();
    let results = anchors
        .into_iter()
        .map(|(key, anchor)| {
            let outcome = engine.reanchor(anchor);
            summary.count(&outcome);
            (key, outcome)
        })
        .collect();
    Triage { summary, results }
}

/// Re-anchoring onto one revision, with per-file search indexes cached.
pub(crate) struct Engine<'v, 'a> {
    view: &'v RevisionView<'a>,
    targets: HashMap<(DiffSide, String), Option<Target<'a>>>,
}

impl<'v, 'a> Engine<'v, 'a> {
    pub fn new(view: &'v RevisionView<'a>) -> Self {
        Engine {
            view,
            targets: HashMap::new(),
        }
    }

    pub fn view(&self) -> &'v RevisionView<'a> {
        self.view
    }

    pub fn reanchor(&mut self, anchor: &Anchor) -> Reanchored {
        if anchor.revision == self.view.revision {
            return Reanchored::Carried(anchor.clone());
        }
        match &anchor.subject {
            Subject::File => self.reanchor_file(anchor),
            Subject::Lines(lines) => self.reanchor_lines(anchor, lines),
        }
    }

    fn reanchor_file(&self, anchor: &Anchor) -> Reanchored {
        let view = self.view;
        // An anchor on a deletion stays on it while the file is still deleted.
        if anchor.new_path.is_none()
            && let Some(file) = view
                .files
                .iter()
                .find(|f| f.status == FileStatus::Deleted && f.old_path == anchor.old_path)
        {
            return Reanchored::Carried(file_anchor(&view.revision, &in_diff(file)));
        }
        match view.locate(
            DiffSide::Right,
            anchor.old_path.as_deref(),
            anchor.new_path.as_deref(),
        ) {
            Lookup::Found(located) => Reanchored::Carried(file_anchor(&view.revision, &located)),
            Lookup::Deleted => Reanchored::Orphaned(OrphanReason::FileDeleted),
            Lookup::Missing => Reanchored::Orphaned(OrphanReason::FileNotFound),
        }
    }

    fn reanchor_lines(&mut self, anchor: &Anchor, la: &LineAnchor) -> Reanchored {
        let view = self.view;
        let side = la.side;
        let located =
            match view.locate(side, anchor.old_path.as_deref(), anchor.new_path.as_deref()) {
                Lookup::Found(located) => located,
                Lookup::Deleted => return Reanchored::Orphaned(OrphanReason::FileDeleted),
                Lookup::Missing => return Reanchored::Orphaned(OrphanReason::FileNotFound),
            };
        let key = (side, located.side_path.clone());
        if !self.targets.contains_key(&key) {
            let target = view.side_text(side, &located).map(Target::new);
            self.targets.insert(key.clone(), target);
        }
        let Some(Some(target)) = self.targets.get(&key) else {
            return Reanchored::Orphaned(OrphanReason::TextUnavailable);
        };
        let capture = |start: u32, end: u32| {
            capture_lines(&view.revision, &located, side, &target.text, start, end).ok()
        };

        let mut expected = i64::from(la.start);
        if let Some((start, end)) = block_move(la, located.file) {
            expected = start;
            let unchanged = start >= 1
                && (start..=end)
                    .zip(&la.text)
                    .all(|(n, text)| target.text.get(n as u32) == Some(text.as_str()));
            if unchanged && let Some(anchor) = capture(start as u32, end as u32) {
                return Reanchored::Carried(anchor);
            }
        }

        let needle = Needle::new(&la.before, &la.text, &la.after);
        let Some(found) = find(&needle, target, expected) else {
            return Reanchored::Orphaned(OrphanReason::LinesNotFound);
        };
        let Some(new_anchor) = capture(found.start, found.end) else {
            return Reanchored::Orphaned(OrphanReason::LinesNotFound);
        };
        if la.block.is_none() && found.exact_window && found.ties == 1 {
            return Reanchored::Carried(new_anchor);
        }
        let reason = if found.found < found.total {
            ProbableReason::PartiallyFound {
                found: found.found as u32,
                total: found.total as u32,
            }
        } else if found.edited {
            ProbableReason::LinesEdited
        } else if found.whitespace {
            ProbableReason::WhitespaceChanged
        } else if found.ties > 1 {
            ProbableReason::Ambiguous {
                candidates: found.ties as u32,
            }
        } else if la.block.is_some() {
            ProbableReason::BlockChanged
        } else {
            ProbableReason::ContextChanged
        };
        Reanchored::Probable(Suggestion {
            anchor: new_anchor,
            confidence: found.confidence,
            reason,
        })
    }
}

/// The anchor's range shifted by its block's move, when the block's identity
/// is in the new file.
fn block_move(la: &LineAnchor, file: Option<&FileDiff>) -> Option<(i64, i64)> {
    let block = la.block.as_ref()?;
    let moved = file?.blocks.iter().find(|b| {
        b.kind == BlockKind::Text
            && b.id.hash == block.id.hash
            && b.id.occurrence == block.id.occurrence
    })?;
    let delta = i64::from(block_span(moved, la.side).0) - i64::from(block.start);
    Some((i64::from(la.start) + delta, i64::from(la.end) + delta))
}

fn in_diff(file: &FileDiff) -> Located<'_> {
    Located {
        file: Some(file),
        side_path: file.path().to_owned(),
        old_path: file.old_path.clone(),
        new_path: file.new_path.clone(),
    }
}
