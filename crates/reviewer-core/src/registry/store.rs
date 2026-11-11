//! Registry table (`repositories`). Worktrees aren't stored; they're read live from git.

use rusqlite::{Connection, OptionalExtension, params};

use super::local::LocalRepository;
use super::{RegistrationOutcome, Repository, RepositoryId};
use crate::error::{CoreError, Result};

pub(super) fn save(
    conn: &mut Connection,
    local: &LocalRepository,
) -> Result<(RepositoryId, RegistrationOutcome)> {
    let tx = conn.transaction()?;

    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM repositories WHERE common_git_dir = ?1",
            [&local.common_git_dir],
            |row| row.get(0),
        )
        .optional()?;

    let (id, outcome) = match existing {
        Some(id) => (id, RegistrationOutcome::AlreadyRegistered),
        None => {
            // Same owner/repo from a different clone. The spec has one repository per
            // owner/repo, and PR refs are fetched into a single clone, so refuse rather than
            // silently picking one of the two clones.
            let other_clone: Option<(String, String)> = tx
                .query_row(
                    "SELECT owner || '/' || name, common_git_dir
                       FROM repositories WHERE owner = ?1 AND name = ?2",
                    params![local.github.owner, local.github.name],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((full_name, git_dir)) = other_clone {
                let existing_folder = git_dir
                    .strip_suffix("/.git")
                    .map_or_else(|| git_dir.clone(), str::to_string);
                return Err(CoreError::RegisteredFromAnotherClone {
                    full_name,
                    existing_folder,
                });
            }

            tx.execute(
                "INSERT INTO repositories
                     (owner, name, common_git_dir, remote_name, remote_url, default_branch)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    local.github.owner,
                    local.github.name,
                    local.common_git_dir,
                    local.remote_name,
                    local.remote_url,
                    local.default_branch,
                ],
            )?;
            (tx.last_insert_rowid(), RegistrationOutcome::Added)
        }
    };

    tx.commit()?;
    Ok((RepositoryId(id), outcome))
}

/// Stores what GitHub (R2) says about a repository. GitHub's default branch replaces the local
/// guess; an empty repository (no default branch on GitHub) keeps the local one.
pub(crate) fn store_github_details(
    conn: &mut Connection,
    id: RepositoryId,
    details: &crate::github::GitHubDetails,
) -> Result<()> {
    let updated = conn.execute(
        "UPDATE repositories
            SET github_node_id = ?2,
                viewer_permission = ?3,
                default_branch = COALESCE(?4, default_branch)
          WHERE id = ?1",
        params![
            id.0,
            details.node_id,
            details.viewer_permission,
            details.default_branch
        ],
    )?;
    if updated == 0 {
        return Err(CoreError::RepositoryNotFound { id });
    }
    Ok(())
}

pub(super) fn remove(conn: &mut Connection, id: RepositoryId) -> Result<()> {
    let deleted = conn.execute("DELETE FROM repositories WHERE id = ?1", [id.0])?;
    if deleted == 0 {
        return Err(CoreError::RepositoryNotFound { id });
    }
    Ok(())
}

pub(super) fn load_all(conn: &Connection) -> Result<Vec<Repository>> {
    query(conn, None)
}

pub(super) fn load(conn: &Connection, id: RepositoryId) -> Result<Repository> {
    query(conn, Some(id))?
        .pop()
        .ok_or(CoreError::RepositoryNotFound { id })
}

fn query(conn: &Connection, only: Option<RepositoryId>) -> Result<Vec<Repository>> {
    let only = only.map(|id| id.0);

    let mut stmt = conn.prepare(
        "SELECT id, owner, name, default_branch, remote_name, remote_url, common_git_dir,
                github_node_id, viewer_permission,
                (SELECT open_count FROM pull_request_lists
                  WHERE repository_id = repositories.id
                  ORDER BY loaded_at DESC LIMIT 1)
           FROM repositories
          WHERE ?1 IS NULL OR id = ?1
          ORDER BY owner, name",
    )?;
    let rows = stmt.query_map([only], |row| {
        let id: i64 = row.get(0)?;
        let owner: String = row.get(1)?;
        let name: String = row.get(2)?;
        Ok(Repository {
            id: RepositoryId(id),
            full_name: format!("{owner}/{name}"),
            owner,
            name,
            default_branch: row.get(3)?,
            remote_name: row.get(4)?,
            remote_url: row.get(5)?,
            common_git_dir: row.get(6)?,
            folders: Vec::new(),
            github_node_id: row.get(7)?,
            viewer_permission: row.get(8)?,
            open_pull_request_count: row.get(9)?,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}
