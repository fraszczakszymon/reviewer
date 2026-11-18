//! Listing a commit's files, for the structure engine (preset detection and import
//! resolution) and the symbol index (with their blobs). Offline, no checkout.

use crate::error::Result;
use crate::oid::Oid;
use crate::repo::Repo;

/// A regular file of a commit's tree and its blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeBlob {
    /// Repository-relative, with `/` separators.
    pub path: String,
    pub oid: Oid,
    /// In bytes.
    pub size: u64,
}

impl Repo {
    /// Every file path in `commit`'s tree (blobs and symlinks; submodules and directories are
    /// left out), repository-relative with `/` separators, in git's order. Reads only the local
    /// object store.
    pub fn list_files(&self, commit: &Oid) -> Result<Vec<String>> {
        // `<mode> SP <type> SP <object> TAB <path>`, NUL-terminated (paths are not quoted).
        let out = self.git_bytes(&["ls-tree", "-r", "-z", "--full-tree", commit.as_str()])?;
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|entry| {
                let tab = entry.iter().position(|b| *b == b'\t')?;
                let (header, path) = (&entry[..tab], &entry[tab + 1..]);
                let kind = header.split(|b| *b == b' ').nth(1)?;
                (kind == b"blob").then(|| String::from_utf8_lossy(path).into_owned())
            })
            .collect())
    }

    /// Every regular file in `commit`'s tree with its blob (symlinks, submodules and
    /// directories are left out), in git's order. Reads only the local object store.
    pub fn list_blobs(&self, commit: &Oid) -> Result<Vec<TreeBlob>> {
        // `<mode> SP <type> SP <object> SP+ <size> TAB <path>`, NUL-terminated.
        let out = self.git_bytes(&["ls-tree", "-r", "-z", "-l", "--full-tree", commit.as_str()])?;
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|entry| {
                let tab = entry.iter().position(|b| *b == b'\t')?;
                let (header, path) = (&entry[..tab], &entry[tab + 1..]);
                let header = std::str::from_utf8(header).ok()?;
                let mut fields = header.split_ascii_whitespace();
                let (mode, kind, oid, size) = (
                    fields.next()?,
                    fields.next()?,
                    fields.next()?,
                    fields.next()?,
                );
                if kind != "blob" || mode == "120000" {
                    return None;
                }
                Some(TreeBlob {
                    path: String::from_utf8_lossy(path).into_owned(),
                    oid: Oid::new(oid).ok()?,
                    size: size.parse().ok()?,
                })
            })
            .collect())
    }
}
