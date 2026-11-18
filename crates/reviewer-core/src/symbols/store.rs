//! The symbol index's tables: `symbol_blobs` (each blob read, with the parser version and when an
//! index last used it) and `symbol_definitions` (what was found in it).

use std::collections::{HashMap, HashSet};

use reviewer_structure::{Definition, DefinitionKind};
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::registry::RepositoryId;

/// Blobs no index used for this long go.
const UNUSED_FOR: &str = "-30 days";

/// The repository's blobs already read by parser `version`.
pub(super) fn known(
    conn: &Connection,
    repository_id: RepositoryId,
    version: u32,
) -> Result<HashSet<String>> {
    let mut stmt = conn
        .prepare("SELECT blob_oid FROM symbol_blobs WHERE repository_id = ?1 AND version = ?2")?;
    let rows = stmt.query_map(params![repository_id.0, version], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Stores what was read in `parsed` (by parser `version`), marks every blob of `used` as used
/// now, and drops the blobs no index used for a while, all or nothing.
pub(super) fn save(
    conn: &mut Connection,
    repository_id: RepositoryId,
    version: u32,
    parsed: &[(String, Vec<Definition>)],
    used: &HashSet<&str>,
) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut blob = tx.prepare(
            "INSERT INTO symbol_blobs (repository_id, blob_oid, version) VALUES (?1, ?2, ?3)
             ON CONFLICT (repository_id, blob_oid) DO UPDATE SET
                 version = excluded.version,
                 used_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
        )?;
        let mut forget = tx
            .prepare("DELETE FROM symbol_definitions WHERE repository_id = ?1 AND blob_oid = ?2")?;
        let mut definition = tx.prepare(
            "INSERT INTO symbol_definitions
                 (repository_id, blob_oid, name, qualified, kind, start_line, end_line)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (oid, definitions) in parsed {
            blob.execute(params![repository_id.0, oid, version])?;
            forget.execute(params![repository_id.0, oid])?;
            for found in definitions {
                definition.execute(params![
                    repository_id.0,
                    oid,
                    found.name,
                    found.qualified,
                    found.kind.as_str(),
                    found.start_line,
                    found.end_line,
                ])?;
            }
        }
        let mut touch = tx.prepare(
            "UPDATE symbol_blobs SET used_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
              WHERE repository_id = ?1 AND blob_oid = ?2",
        )?;
        for oid in used {
            touch.execute(params![repository_id.0, oid])?;
        }
        tx.execute(
            "DELETE FROM symbol_blobs
              WHERE repository_id = ?1
                AND used_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?2)",
            params![repository_id.0, UNUSED_FOR],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The definitions of the repository's blobs in `oids`, by blob.
pub(super) fn definitions(
    conn: &Connection,
    repository_id: RepositoryId,
    oids: &HashSet<&str>,
) -> Result<HashMap<String, Vec<Definition>>> {
    let mut stmt = conn.prepare(
        "SELECT blob_oid, name, qualified, kind, start_line, end_line
           FROM symbol_definitions WHERE repository_id = ?1",
    )?;
    let mut rows = stmt.query(params![repository_id.0])?;
    let mut out: HashMap<String, Vec<Definition>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let oid: String = row.get(0)?;
        if !oids.contains(oid.as_str()) {
            continue;
        }
        let kind: String = row.get(3)?;
        let Some(kind) = DefinitionKind::from_name(&kind) else {
            continue;
        };
        out.entry(oid).or_default().push(Definition {
            name: row.get(1)?,
            qualified: row.get(2)?,
            kind,
            start_line: row.get(4)?,
            end_line: row.get(5)?,
        });
    }
    Ok(out)
}
