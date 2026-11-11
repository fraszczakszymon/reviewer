//! Capturing an anchor from a revision's diff and file text.

use reviewer_git::{BlockKind, ChangeBlock, FileDiff};
use reviewer_github::DiffSide;

use crate::error::{Error, Result};
use crate::model::{Anchor, BlockRef, CONTEXT_LINES, LineAnchor, RevisionRef, Selection, Subject};
use crate::view::{Located, Lookup, RevisionView, SideText};

impl Anchor {
    /// Capture what `selection` points at in the file keyed on `path` (its
    /// new path, or old path if deleted, as in [`FileDiff::path`]).
    ///
    /// Lines inside display hunks can be captured from the diff alone; lines
    /// outside them (expanded context, full-file view) need the side's file
    /// text in `view.texts`. A file that is not in the diff at all must have
    /// its text there.
    pub fn capture(view: &RevisionView<'_>, path: &str, selection: Selection) -> Result<Anchor> {
        let located = match view.file(path) {
            Some(file) => Located {
                file: Some(file),
                side_path: String::new(),
                old_path: file.old_path.clone(),
                new_path: file.new_path.clone(),
            },
            None => {
                let side = match selection {
                    Selection::Lines { side, .. } => side,
                    Selection::File => DiffSide::Right,
                };
                match view.locate(side, Some(path), Some(path)) {
                    Lookup::Found(located) => located,
                    Lookup::Deleted | Lookup::Missing => {
                        return Err(Error::FileNotFound {
                            path: path.to_owned(),
                        });
                    }
                }
            }
        };
        match selection {
            Selection::File => Ok(file_anchor(&view.revision, &located)),
            Selection::Lines { side, start, end } => {
                if start == 0 || start > end {
                    return Err(Error::InvalidRange { start, end });
                }
                let side_path = match side {
                    DiffSide::Left => located.old_path.clone(),
                    DiffSide::Right => located.new_path.clone(),
                }
                .ok_or_else(|| Error::NoSuchSide {
                    path: path.to_owned(),
                    side,
                })?;
                let located = Located {
                    side_path,
                    ..located
                };
                let text = view.side_text(side, &located).unwrap_or(SideText {
                    segments: Vec::new(),
                    full: false,
                });
                capture_lines(&view.revision, &located, side, &text, start, end)
            }
        }
    }
}

pub(crate) fn file_anchor(revision: &RevisionRef, located: &Located<'_>) -> Anchor {
    Anchor {
        revision: revision.clone(),
        old_path: located.old_path.clone(),
        new_path: located.new_path.clone(),
        file_in_diff: located.file.is_some(),
        subject: Subject::File,
    }
}

/// Capture lines `start..=end` of `side`, reading them from `text`.
pub(crate) fn capture_lines(
    revision: &RevisionRef,
    located: &Located<'_>,
    side: DiffSide,
    text: &SideText<'_>,
    start: u32,
    end: u32,
) -> Result<Anchor> {
    let missing = |line: u32| {
        let path = located.side_path.clone();
        let past_end = text.full
            && text
                .segments
                .last()
                .is_none_or(|s| line >= s.first + s.lines.len() as u32);
        if past_end {
            Error::LineOutOfRange { path, side, line }
        } else {
            Error::TextUnavailable { path, side, line }
        }
    };
    let lines = (start..=end)
        .map(|n| text.get(n).map(str::to_owned).ok_or_else(|| missing(n)))
        .collect::<Result<Vec<_>>>()?;
    let mut before: Vec<String> = (1..=CONTEXT_LINES as u32)
        .map_while(|k| start.checked_sub(k).and_then(|n| text.get(n)))
        .map(str::to_owned)
        .collect();
    before.reverse();
    let after = (1..=CONTEXT_LINES as u32)
        .map_while(|k| end.checked_add(k).and_then(|n| text.get(n)))
        .map(str::to_owned)
        .collect();
    let file = located.file;
    Ok(Anchor {
        revision: revision.clone(),
        old_path: located.old_path.clone(),
        new_path: located.new_path.clone(),
        file_in_diff: file.is_some(),
        subject: Subject::Lines(LineAnchor {
            side,
            start,
            end,
            text: lines,
            before,
            after,
            block: file.and_then(|f| containing_block(f, side, start, end)),
            in_diff: file.is_some_and(|f| in_one_hunk(f, side, start, end)),
        }),
    })
}

/// First line and line count of a text block on `side`.
pub(crate) fn block_span(block: &ChangeBlock, side: DiffSide) -> (u32, u32) {
    match side {
        DiffSide::Left => (block.old_start, block.old_lines),
        DiffSide::Right => (block.new_start, block.new_lines),
    }
}

/// The text block holding the first line of `start..=end` that is inside a
/// block on `side`.
fn containing_block(file: &FileDiff, side: DiffSide, start: u32, end: u32) -> Option<BlockRef> {
    (start..=end).find_map(|n| {
        file.blocks
            .iter()
            .filter(|b| b.kind == BlockKind::Text)
            .find(|b| {
                let (first, count) = block_span(b, side);
                count > 0 && n >= first && n < first + count
            })
            .map(|b| BlockRef {
                id: b.id.clone(),
                start: block_span(b, side).0,
            })
    })
}

/// Every line of `start..=end` is shown on `side` of one display hunk.
fn in_one_hunk(file: &FileDiff, side: DiffSide, start: u32, end: u32) -> bool {
    file.hunks.iter().any(|h| {
        let (first, count) = match side {
            DiffSide::Left => (h.old_start, h.old_lines),
            DiffSide::Right => (h.new_start, h.new_lines),
        };
        count > 0 && start >= first && end < first + count
    })
}
