//! Offline blob reads with gix, for context expansion and full-file views.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::oid::Oid;
use crate::repo::Repo;

/// A slice of a file's lines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineSlice {
    /// 1-based number of the first line in `lines`.
    pub first_line: u32,
    /// The lines, without their newline (a `\r` of CRLF files is kept).
    pub lines: Vec<String>,
    /// Number of lines in the whole file.
    pub total_lines: u32,
}

impl Repo {
    /// The bytes of `path` at `commit` (a symlink yields its target), or
    /// `None` if the path does not exist there. Reads only the local object
    /// store.
    pub fn read_file(&self, commit: &Oid, path: &str) -> Result<Option<Vec<u8>>> {
        if path.is_empty() || path.starts_with('/') {
            return Err(Error::Invalid {
                what: "repository path",
                value: path.to_owned(),
            });
        }
        let repo = self.objects();
        let store = |err: gix::Error| Error::ObjectStore(err.to_string());
        let object = repo
            .try_find_object(commit.to_gix()?)
            .map_err(store)?
            .ok_or_else(|| Error::NotFound(commit.to_string()))?;
        let tree = object.peel_to_tree().map_err(store)?;
        let Some(entry) = tree.lookup_entry_by_path(path).map_err(store)? else {
            return Ok(None);
        };
        if !entry.mode().is_blob_or_symlink() {
            return Err(Error::NotAFile {
                commit: commit.to_string(),
                path: path.to_owned(),
            });
        }
        let mut blob = entry
            .object()
            .map_err(store)?
            .try_into_blob()
            .map_err(store)?;
        Ok(Some(std::mem::take(&mut blob.data)))
    }

    /// The bytes of blob `oid`. Reads only the local object store; safe to call from several
    /// threads at once.
    pub fn read_blob(&self, oid: &Oid) -> Result<Vec<u8>> {
        let repo = self.objects();
        let store = |err: gix::Error| Error::ObjectStore(err.to_string());
        let mut blob = repo
            .try_find_object(oid.to_gix()?)
            .map_err(store)?
            .ok_or_else(|| Error::NotFound(oid.to_string()))?
            .try_into_blob()
            .map_err(store)?;
        Ok(std::mem::take(&mut blob.data))
    }

    /// Lines `range` (1-based, inclusive) of `path` at `commit`, clamped to
    /// the file, or `None` if the path does not exist there. Use
    /// `1..=u32::MAX` for the whole file.
    pub fn read_lines(
        &self,
        commit: &Oid,
        path: &str,
        range: RangeInclusive<u32>,
    ) -> Result<Option<LineSlice>> {
        let Some(bytes) = self.read_file(commit, path)? else {
            return Ok(None);
        };
        let all = split_lines(&bytes);
        let total_lines = all.len() as u32;
        let first = (*range.start()).max(1);
        let last = (*range.end()).min(total_lines);
        let lines = if first > last {
            Vec::new()
        } else {
            all[(first - 1) as usize..last as usize].to_vec()
        };
        Ok(Some(LineSlice {
            first_line: first,
            lines,
            total_lines,
        }))
    }
}

/// Split file content into lines the way git numbers them: on `\n`, with no
/// extra empty line after a trailing newline. Invalid UTF-8 is replaced.
pub fn split_lines(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    body.split(|b| *b == b'\n')
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect()
}

/// git's binary heuristic: a NUL byte in the first 8000 bytes.
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_git_numbers_lines() {
        assert!(split_lines(b"").is_empty());
        assert_eq!(split_lines(b"a\nb\n"), vec!["a", "b"]);
        assert_eq!(split_lines(b"a\nb"), vec!["a", "b"]);
        assert_eq!(split_lines(b"\n"), vec![""]);
        assert_eq!(split_lines(b"a\r\nb\r\n"), vec!["a\r", "b\r"]);
    }

    #[test]
    fn detects_binary() {
        assert!(looks_binary(b"a\0b"));
        assert!(!looks_binary(b"plain text"));
    }
}
