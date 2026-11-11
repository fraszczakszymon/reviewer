//! Registry tables (`repositories`, `repository_folders`).

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use super::local::LocalRepository;
use super::{RegistrationOutcome, Repository, RepositoryFolder, RepositoryId};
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
        Some(id) => {
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM repository_folders WHERE repository_id = ?1 AND path = ?2)",
                params![id, local.folder],
                |row| row.get(0),
            )?;
            if known {
                (id, RegistrationOutcome::AlreadyRegistered)
            } else {
                add_folder(&tx, id, &local.folder)?;
                (id, RegistrationOutcome::FolderAdded)
            }
        }
        None => {
            // Same owner/repo from a different clone. The spec has one repository per
            // owner/repo, and PR refs are fetched into a single clone, so refuse rather than
            // silently picking one of the two clones.
            let other_clone: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT r.owner || '/' || r.name,
                            r.common_git_dir,
                            (SELECT f.path FROM repository_folders f
                              WHERE f.repository_id = r.id ORDER BY f.id LIMIT 1)
                       FROM repositories r WHERE r.owner = ?1 AND r.name = ?2",
                    params![local.github.owner, local.github.name],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        ))
                    },
                )
                .optional()?;
            if let Some((full_name, git_dir, folder)) = other_clone {
                return Err(CoreError::RegisteredFromAnotherClone {
                    full_name,
                    existing_folder: if folder.is_empty() { git_dir } else { folder },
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
            let id = tx.last_insert_rowid();
            add_folder(&tx, id, &local.folder)?;
            (id, RegistrationOutcome::Added)
        }
    };

    tx.commit()?;
    Ok((RepositoryId(id), outcome))
}

fn add_folder(conn: &Connection, repository_id: i64, path: &str) -> Result<()> {
    // A path recorded for another clone (deleted and re-created since) moves to this one.
    conn.execute("DELETE FROM repository_folders WHERE path = ?1", [path])?;
    conn.execute(
        "INSERT INTO repository_folders (repository_id, path) VALUES (?1, ?2)",
        params![repository_id, path],
    )?;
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

    let mut folders: HashMap<i64, Vec<RepositoryFolder>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT repository_id, path FROM repository_folders
          WHERE ?1 IS NULL OR repository_id = ?1
          ORDER BY id",
    )?;
    let rows = stmt.query_map([only], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (repository_id, path) = row?;
        folders
            .entry(repository_id)
            .or_default()
            .push(RepositoryFolder { path });
    }

    let mut stmt = conn.prepare(
        "SELECT id, owner, name, default_branch, remote_name, remote_url, common_git_dir,
                github_node_id, viewer_permission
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
        })
    })?;
    rows.map(|row| {
        let mut repository = row?;
        repository.folders = folders.remove(&repository.id.0).unwrap_or_default();
        Ok(repository)
    })
    .collect()
}
