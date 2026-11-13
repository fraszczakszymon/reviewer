//! ⌘F across a PR (spec: Viewer behaviour, "Find"): which unchanged lines of the changed files
//! hold a phrase, at the diff's head commit.
//!
//! The viewer already has every line inside the display hunks (added, removed and their context),
//! so it searches those itself. What it can't see without reading every file in full are the
//! unchanged lines between hunks; [`Core::find_in_revision`] answers that with `git grep` on the
//! head commit's tree (`reviewer-git`, offline, nothing checked out), for the paths the viewer
//! asks about (the new paths of files with hidden context), in the viewer's order.
//!
//! Matching is a plain substring; ignoring case folds ASCII letters only, the same way the viewer
//! folds them, so the lines found here and the matches it highlights agree.

use reviewer_git as git;
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::diff::{git_error, missing_commit};
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// Files with a match reported at most, unless the request asks for fewer.
pub const FIND_MAX_FILES: u32 = 100;
/// Matching lines reported per file at most.
pub const FIND_MAX_LINES_PER_FILE: u32 = 1000;

/// A phrase to look for in some files of a diff's head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindRequest {
    /// The diff's head commit ([`crate::DiffCommits::head`]).
    pub commit: String,
    /// New paths at `commit`, in the order the viewer shows them.
    pub paths: Vec<String>,
    pub phrase: String,
    #[serde(default)]
    pub case_sensitive: bool,
    /// Stop once this many files have a match (at most [`FIND_MAX_FILES`]).
    #[serde(default)]
    pub max_files: Option<u32>,
}

/// What [`Core::find_in_revision`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindResult {
    /// Files with at least one matching line, in the request's order.
    pub files: Vec<FoundFile>,
    /// A bound cut the search short: more files, or more lines of a file, may match.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    /// As requested.
    pub path: String,
    /// Ascending.
    pub lines: Vec<FoundLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundLine {
    /// New-side line number.
    pub line: u32,
    /// Occurrences of the phrase in the line (non-overlapping); at least 1.
    pub count: u32,
}

impl Core {
    /// The lines of `request.paths` at `request.commit` that contain the phrase, from the local
    /// object store only (no network, no checkout). An empty phrase finds nothing.
    pub fn find_in_revision(
        &self,
        repository: RepositoryId,
        request: &FindRequest,
    ) -> Result<FindResult> {
        let commit = git::Oid::new(&request.commit).map_err(|_| CoreError::Git {
            command: "finding in the diff".into(),
            stderr: format!("{:?} isn't a commit id", request.commit),
        })?;
        if request.phrase.is_empty() || request.paths.is_empty() {
            return Ok(FindResult::default());
        }
        let repo = self.open_git_repo(repository)?;
        if !repo.has_commit(&commit).map_err(git_error)? {
            return Err(missing_commit(commit.as_str()));
        }
        let max_files = request
            .max_files
            .unwrap_or(FIND_MAX_FILES)
            .clamp(1, FIND_MAX_FILES);
        let found = repo
            .grep(
                &commit,
                &request.paths,
                &request.phrase,
                &git::GrepOptions {
                    ignore_case: !request.case_sensitive,
                    max_files: max_files as usize,
                    max_lines_per_file: FIND_MAX_LINES_PER_FILE as usize,
                },
            )
            .map_err(git_error)?;
        Ok(FindResult {
            truncated: found.truncated,
            files: found
                .files
                .into_iter()
                .map(|file| FoundFile {
                    path: file.path,
                    lines: file
                        .lines
                        .into_iter()
                        .map(|line| FoundLine {
                            line: line.number,
                            count: line.occurrences,
                        })
                        .collect(),
                })
                .collect(),
        })
    }
}
