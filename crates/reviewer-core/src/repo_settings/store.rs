//! The `repository_settings` table.

use rusqlite::{Connection, OptionalExtension, params};

use super::NoiseSettings;
use crate::error::Result;
use crate::registry::RepositoryId;

pub(super) fn load(conn: &Connection, id: RepositoryId) -> Result<Option<NoiseSettings>> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT noise_patterns, noise_opt_outs FROM repository_settings
              WHERE repository_id = ?1",
            [id.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    // A damaged list reads as empty rather than breaking every diff.
    Ok(row.map(|(patterns, opt_outs)| NoiseSettings {
        patterns: serde_json::from_str(&patterns).unwrap_or_default(),
        opt_outs: serde_json::from_str(&opt_outs).unwrap_or_default(),
        default_patterns: Vec::new(),
    }))
}

pub(super) fn save(conn: &Connection, id: RepositoryId, settings: &NoiseSettings) -> Result<()> {
    conn.execute(
        "INSERT INTO repository_settings (repository_id, noise_patterns, noise_opt_outs)
         VALUES (?1, ?2, ?3)
         ON CONFLICT (repository_id) DO UPDATE
            SET noise_patterns = excluded.noise_patterns,
                noise_opt_outs = excluded.noise_opt_outs",
        params![
            id.0,
            serde_json::to_string(&settings.patterns).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&settings.opt_outs).unwrap_or_else(|_| "[]".into()),
        ],
    )?;
    Ok(())
}
