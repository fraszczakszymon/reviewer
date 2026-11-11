//! The `layer_rules` column of `repository_settings` (NULL = the detected preset).

use rusqlite::{Connection, OptionalExtension, params};

use super::LayerEntry;
use crate::error::Result;
use crate::registry::RepositoryId;

pub(super) fn load(conn: &Connection, id: RepositoryId) -> Result<Option<Vec<LayerEntry>>> {
    let json: Option<Option<String>> = conn
        .query_row(
            "SELECT layer_rules FROM repository_settings WHERE repository_id = ?1",
            [id.0],
            |row| row.get(0),
        )
        .optional()?;
    // Damaged JSON reads as "not customised" rather than breaking every structure.
    Ok(json
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok()))
}

pub(super) fn save(
    conn: &Connection,
    id: RepositoryId,
    layers: Option<&[LayerEntry]>,
) -> Result<()> {
    let json = layers.map(|l| serde_json::to_string(l).unwrap_or_else(|_| "[]".into()));
    conn.execute(
        "INSERT INTO repository_settings (repository_id, layer_rules) VALUES (?1, ?2)
         ON CONFLICT (repository_id) DO UPDATE SET layer_rules = excluded.layer_rules",
        params![id.0, json],
    )?;
    Ok(())
}
