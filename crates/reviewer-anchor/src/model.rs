//! What an anchor holds.

use reviewer_git::BlockId;
use reviewer_github::{DiffSide, LineStart, ThreadAnchor};
use serde::{Deserialize, Serialize};

/// Lines of surrounding text captured on each side of the commented lines.
pub const CONTEXT_LINES: usize = 3;

/// The revision an anchor was captured on: an opaque id chosen by the caller
/// (e.g. the stored revision's key) plus the head commit.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RevisionRef {
    pub id: String,
    /// Head commit OID (hex).
    pub head: String,
}

impl RevisionRef {
    pub fn new(id: impl Into<String>, head: impl Into<String>) -> Self {
        RevisionRef {
            id: id.into(),
            head: head.into(),
        }
    }

    /// Whether `commit` is this revision's head (OIDs compare case-insensitively).
    pub fn has_head(&self, commit: &str) -> bool {
        !commit.is_empty() && self.head.eq_ignore_ascii_case(commit)
    }
}

/// What the reviewer selected: a whole file or a line range on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selection {
    File,
    /// `start..=end`, 1-based, on the side's version of the file.
    Lines {
        side: DiffSide,
        start: u32,
        end: u32,
    },
}

impl Selection {
    pub fn line(side: DiffSide, line: u32) -> Self {
        Selection::Lines {
            side,
            start: line,
            end: line,
        }
    }

    pub fn lines(side: DiffSide, start: u32, end: u32) -> Self {
        Selection::Lines { side, start, end }
    }
}

/// Where a draft or thread lives on one revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub revision: RevisionRef,
    /// The file's path on the LEFT side (merge-base); `None` if the file was
    /// added in this revision.
    pub old_path: Option<String>,
    /// The file's path on the RIGHT side (head); `None` if the file was
    /// deleted in this revision.
    pub new_path: Option<String>,
    /// The file is part of the revision's diff. A file outside the diff
    /// cannot carry a review thread at all (see [`Anchor::thread_anchor`]).
    pub file_in_diff: bool,
    pub subject: Subject,
}

/// A whole file, or lines of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
    File,
    Lines(LineAnchor),
}

/// A commented line range and what surrounds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineAnchor {
    pub side: DiffSide,
    /// First and last commented line (1-based, inclusive) on `side`.
    pub start: u32,
    pub end: u32,
    /// The commented lines, without newlines.
    pub text: Vec<String>,
    /// Up to [`CONTEXT_LINES`] lines right above `start` (fewer at the top of
    /// the file, or at a display hunk's edge when the file text was not
    /// given).
    pub before: Vec<String>,
    /// Up to [`CONTEXT_LINES`] lines right below `end`.
    pub after: Vec<String>,
    /// The change block containing the first commented line that is inside a
    /// block (on `side`), if any.
    pub block: Option<BlockRef>,
    /// Every commented line is inside one display hunk, so the comment can be
    /// posted as a line thread. Otherwise it publishes as a file-level thread
    /// with a quote.
    pub in_diff: bool,
}

/// The containing change block and where it sat, so a carried anchor can be
/// shifted exactly by the block's move.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRef {
    pub id: BlockId,
    /// First line of the block on the anchor's side, in the anchor's revision.
    pub start: u32,
}

impl Anchor {
    /// The path GitHub keys the file on: its new path, or its old path for a
    /// deleted file.
    pub fn path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or_default()
    }

    pub fn lines(&self) -> Option<&LineAnchor> {
        match &self.subject {
            Subject::Lines(lines) => Some(lines),
            Subject::File => None,
        }
    }

    pub fn is_file_level(&self) -> bool {
        matches!(self.subject, Subject::File)
    }

    /// The comment will be posted as a file-level thread: it is file-level,
    /// or its lines are outside the diff ("will post as file comment").
    pub fn publishes_as_file(&self) -> bool {
        self.lines().is_none_or(|l| !l.in_diff)
    }

    /// Where a review thread for this anchor goes (W2), or `None` when the
    /// file is not part of the diff and the comment can only become a general
    /// PR comment.
    pub fn thread_anchor(&self) -> Option<ThreadAnchor> {
        if !self.file_in_diff {
            return None;
        }
        Some(match self.lines() {
            Some(l) if l.in_diff => ThreadAnchor::Line {
                line: l.end,
                side: l.side,
                start: (l.start < l.end).then_some(LineStart {
                    line: l.start,
                    side: l.side,
                }),
            },
            _ => ThreadAnchor::File,
        })
    }
}

pub(crate) fn side_name(side: DiffSide) -> &'static str {
    match side {
        DiffSide::Left => "LEFT",
        DiffSide::Right => "RIGHT",
    }
}
