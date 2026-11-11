//! What the engine reads: the PR's changed files with their change blocks, and a
//! [`SourceProvider`] for everything else at the revision.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Opaque change block id, chosen by the caller (the change block engine's identity).
/// Must be unique across the whole input.
pub type BlockId = String;

/// One side of a change block, as in a zero-context unified-diff hunk header
/// (`@@ -start,count +start,count @@`).
///
/// `start` is 1-based. When `count` is 0 that side is empty and, following git, `start` is
/// the line right before the change (0 at the top of the file).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineRange {
    pub start: u32,
    pub count: u32,
}

impl LineRange {
    pub const EMPTY: LineRange = LineRange { start: 0, count: 0 };

    pub fn new(start: u32, count: u32) -> Self {
        Self { start, count }
    }

    pub fn is_empty(self) -> bool {
        self.count == 0
    }

    /// Line numbers covered by this side (empty when `count` is 0).
    pub(crate) fn lines(self) -> std::ops::Range<u32> {
        if self.count == 0 {
            self.start..self.start
        } else {
            self.start..self.start.saturating_add(self.count)
        }
    }
}

/// A change block of one file: its id plus its old-side and new-side line ranges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeBlock {
    pub id: BlockId,
    pub old: LineRange,
    pub new: LineRange,
}

/// One changed file of the PR.
///
/// `path` is the new path (renames are keyed on it). `old_source` is absent for an added
/// file and `new_source` for a deleted one; both may be absent for binary files. A file with
/// no line-carrying blocks (a pure rename or a binary change) becomes one whole-file node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub old_source: Option<String>,
    pub new_source: Option<String>,
    pub noise: bool,
    pub blocks: Vec<ChangeBlock>,
}

/// Error type returned by a [`SourceProvider`]; wrapped into
/// [`StructureError`](crate::StructureError) by the engine.
pub type SourceError = Box<dyn std::error::Error + Send + Sync>;

/// Read access to the repository at the revision under review (the new side).
///
/// The engine uses it to detect layer presets from the repository's paths, to resolve imports
/// to files, and to parse unchanged files when following dependencies through unchanged code.
pub trait SourceProvider {
    /// Every file path in the repository at the revision, repository-relative with `/`
    /// separators.
    fn list_paths(&self) -> Result<Vec<String>, SourceError>;

    /// The text of `path` at the revision, or `Ok(None)` when it doesn't exist or isn't text.
    fn read_file(&self, path: &str) -> Result<Option<String>, SourceError>;
}

/// A [`SourceProvider`] over files held in memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySource {
    files: BTreeMap<String, String>,
}

impl MemorySource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds (or replaces) a file.
    pub fn insert(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.files.insert(path.into(), text.into());
    }

    /// Builder form of [`MemorySource::insert`].
    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.insert(path, text);
        self
    }
}

impl<P: Into<String>, T: Into<String>> FromIterator<(P, T)> for MemorySource {
    fn from_iter<I: IntoIterator<Item = (P, T)>>(iter: I) -> Self {
        Self {
            files: iter
                .into_iter()
                .map(|(p, t)| (p.into(), t.into()))
                .collect(),
        }
    }
}

impl SourceProvider for MemorySource {
    fn list_paths(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.files.keys().cloned().collect())
    }

    fn read_file(&self, path: &str) -> Result<Option<String>, SourceError> {
        Ok(self.files.get(path).cloned())
    }
}
