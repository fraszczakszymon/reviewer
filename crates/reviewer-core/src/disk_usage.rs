//! How much Reviewer keeps on this Mac (Settings → System): its data directory (the database and
//! the downloaded images) and, per registered repository, its private refs and the objects only
//! they reach in the clone.
//!
//! Unfollowing a PR deletes its refs, its managed worktree and its rows. Two things don't shrink
//! at once: the clone's objects wait for git's own cleanup (`git gc` prunes unreachable objects
//! after a grace period; Reviewer never runs it in your clone), and SQLite keeps freed pages in
//! the file until [`Core::compact_database`] rewrites it.

use std::path::Path;

use serde::Serialize;

use crate::Core;
use crate::diff::git_error;
use crate::error::Result;
use crate::registry::RepositoryId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    /// The data directory.
    pub data_dir: String,
    /// The database file with its write-ahead log.
    pub database_bytes: u64,
    /// Space freed inside the database (unfollowed PRs, old caches) that compacting gives back.
    pub database_reclaimable_bytes: u64,
    /// Everything else in the data directory (downloaded avatars and attachments).
    pub cache_bytes: u64,
    pub repositories: Vec<RepositoryDiskUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryDiskUsage {
    pub repository_id: RepositoryId,
    pub full_name: String,
    pub followed: usize,
    /// Refs under `refs/reviewer/` in the clone.
    pub refs: usize,
    /// Disk size of the objects only those refs reach: what following adds to the clone.
    pub bytes: u64,
    /// The clone couldn't be read (moved, deleted): the numbers above are 0.
    pub error: Option<String>,
}

impl Core {
    /// What Reviewer keeps on this Mac. Reads the clones (git), so call it off the UI thread.
    pub fn disk_usage(&self) -> Result<DiskUsage> {
        let database = self.store.path().to_path_buf();
        let data_dir = database.parent().map(Path::to_path_buf).unwrap_or_default();
        let database_files = [
            database.clone(),
            database.with_extension("sqlite3-wal"),
            database.with_extension("sqlite3-shm"),
        ];
        let database_bytes = database_files
            .iter()
            .map(|file| file_size(file))
            .sum::<u64>();
        let database_reclaimable_bytes = self.store.with(|conn| {
            let free: i64 = conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
            let page: i64 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
            Ok(u64::try_from(free.saturating_mul(page)).unwrap_or(0))
        })?;
        let cache_bytes = dir_size(&data_dir).saturating_sub(database_bytes);

        let followed = self.list_followed_pull_requests()?;
        let repositories = self
            .list_repositories()?
            .into_iter()
            .map(|repository| {
                let followed = followed
                    .iter()
                    .filter(|pr| pr.repository_id == repository.id)
                    .count();
                let storage = self
                    .open_git_repo_of(&repository)
                    .and_then(|repo| repo.reviewer_storage().map_err(git_error));
                let (refs, bytes, error) = match storage {
                    Ok(storage) => (storage.refs, storage.bytes, None),
                    Err(error) => (0, 0, Some(error.to_string())),
                };
                RepositoryDiskUsage {
                    repository_id: repository.id,
                    full_name: repository.full_name.clone(),
                    followed,
                    refs,
                    bytes,
                    error,
                }
            })
            .collect();

        Ok(DiskUsage {
            data_dir: data_dir.display().to_string(),
            database_bytes,
            database_reclaimable_bytes,
            cache_bytes,
            repositories,
        })
    }

    /// Rewrites the database without its free pages (SQLite's `VACUUM`) and empties the
    /// write-ahead log, so the file shrinks to what it holds. Then reports the usage again.
    pub fn compact_database(&self) -> Result<DiskUsage> {
        self.store.with(|conn| {
            conn.execute_batch("VACUUM;")?;
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            Ok(())
        })?;
        self.disk_usage()
    }
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Total size of the files under `dir` (not following symlinks); 0 when it can't be read.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
            _ => 0,
        })
        .sum()
}
