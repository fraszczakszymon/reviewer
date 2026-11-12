//! The `test_globs` column of `repository_settings` (a JSON array; `[]` by default).

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::registry::RepositoryId;

pub(super) fn load(conn: &Connection, id: RepositoryId) -> Result<Vec<String>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT test_globs FROM repository_settings WHERE repository_id = ?1",
            [id.0],
            |row| row.get(0),
        )
        .optional()?;
    // Damaged JSON reads as "no extra globs" rather than breaking every structure.
    Ok(json
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

pub(super) fn save(conn: &Connection, id: RepositoryId, globs: &[String]) -> Result<()> {
    let json = serde_json::to_string(globs).unwrap_or_else(|_| "[]".into());
    conn.execute(
        "INSERT INTO repository_settings (repository_id, test_globs) VALUES (?1, ?2)
         ON CONFLICT (repository_id) DO UPDATE SET test_globs = excluded.test_globs",
        params![id.0, json],
    )?;
    Ok(())
}
