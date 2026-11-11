use reviewer_github::DiffSide;

use crate::model::side_name;

/// What can go wrong when capturing an anchor. Re-anchoring never fails: a
/// comment that cannot be placed is [`crate::Reanchored::Orphaned`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Lines are 1-based and a range must not end before it starts.
    #[error("invalid line range {start}-{end}")]
    InvalidRange { start: u32, end: u32 },

    /// LEFT of an added file, or RIGHT of a deleted one.
    #[error("{path} has no {} side in this revision", side_name(*side))]
    NoSuchSide { path: String, side: DiffSide },

    /// The file is neither in the revision's diff nor among the texts given.
    #[error("{path} is not part of this revision")]
    FileNotFound { path: String },

    /// The line is past the end of the file.
    #[error("line {line} is past the end of {path} ({})", side_name(*side))]
    LineOutOfRange {
        path: String,
        side: DiffSide,
        line: u32,
    },

    /// The line is outside every display hunk and the file's text was not
    /// passed in [`crate::FileTexts`].
    #[error("the text of line {line} of {path} ({}) was not provided", side_name(*side))]
    TextUnavailable {
        path: String,
        side: DiffSide,
        line: u32,
    },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
