//! Listing a commit's files, for the structure engine (preset detection and import
//! resolution). Offline, no checkout.

use crate::error::Result;
use crate::oid::Oid;
use crate::repo::Repo;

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
}
