//! The PR list cache (`pull_request_lists`, `pull_request_list_entries`).

use rusqlite::{Connection, OptionalExtension, params};

use super::{PrFilter, PullRequestRow};
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// Replaces the stored list of `(repository, filter)` with `rows`, loaded now, when the
/// repository had `open_count` open PRs.
pub(super) fn save(
    conn: &mut Connection,
    repository_id: RepositoryId,
    filter: PrFilter,
    rows: &[PullRequestRow],
    open_count: usize,
) -> Result<()> {
    let tx = conn.transaction()?;
    ensure_repository(&tx, repository_id)?;
    tx.execute(
        "DELETE FROM pull_request_list_entries WHERE repository_id = ?1 AND filter = ?2",
        params![repository_id.0, filter.key()],
    )?;
    tx.execute(
        "INSERT INTO pull_request_lists (repository_id, filter, loaded_at, open_count)
         VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), ?3)
         ON CONFLICT (repository_id, filter)
         DO UPDATE SET loaded_at = excluded.loaded_at, open_count = excluded.open_count",
        params![repository_id.0, filter.key(), open_count as i64],
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO pull_request_list_entries
                 (repository_id, filter, position, number, matches_filter, entry)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (position, row) in rows.iter().enumerate() {
            let entry = serde_json::to_string(row)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
            insert.execute(params![
                repository_id.0,
                filter.key(),
                position as i64,
                row.number as i64,
                row.matches_filter,
                entry,
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// The stored list: when it was loaded and its rows, in list order. Rows that no longer decode
/// (written by an older version) are skipped: this is a cache, and the next refresh replaces it.
pub(super) fn load(
    conn: &Connection,
    repository_id: RepositoryId,
    filter: PrFilter,
) -> Result<(Option<String>, Vec<PullRequestRow>)> {
    ensure_repository(conn, repository_id)?;
    let loaded_at: Option<String> = conn
        .query_row(
            "SELECT loaded_at FROM pull_request_lists WHERE repository_id = ?1 AND filter = ?2",
            params![repository_id.0, filter.key()],
            |row| row.get(0),
        )
        .optional()?;
    let mut stmt = conn.prepare(
        "SELECT entry, matches_filter FROM pull_request_list_entries
          WHERE repository_id = ?1 AND filter = ?2
          ORDER BY position",
    )?;
    let rows = stmt.query_map(params![repository_id.0, filter.key()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (entry, matches_filter) = row?;
        if let Ok(mut entry) = serde_json::from_str::<PullRequestRow>(&entry) {
            entry.matches_filter = matches_filter;
            entries.push(entry);
        }
    }
    Ok((loaded_at, entries))
}

/// Your GitHub login as R1 last reported it (`github_viewer`).
pub(super) fn viewer_login(conn: &Connection) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT login FROM github_viewer WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?)
}

pub(super) fn save_viewer_login(conn: &Connection, login: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO github_viewer (id, login, seen_at)
         VALUES (1, ?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         ON CONFLICT (id) DO UPDATE SET login = excluded.login, seen_at = excluded.seen_at",
        [login],
    )?;
    Ok(())
}

fn ensure_repository(conn: &Connection, id: RepositoryId) -> Result<()> {
    let exists = conn
        .query_row("SELECT 1 FROM repositories WHERE id = ?1", [id.0], |_| {
            Ok(())
        })
        .optional()?
        .is_some();
    if exists {
        Ok(())
    } else {
        Err(CoreError::RepositoryNotFound { id })
    }
}
