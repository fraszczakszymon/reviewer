//! The `applied_blocks` table: one row per change block applied in a PR, keyed on the block
//! identity within the repository.

use std::collections::HashMap;

use reviewer_git::{BlockId, BlockKind, ChangeBlock};
use rusqlite::{Connection, params};

use super::{AppliedSource, MatchScope};
use crate::error::Result;
use crate::registry::RepositoryId;

/// Where blocks are being applied: a PR and its pinned revision.
pub(super) struct Source<'a> {
    pub number: u64,
    pub revision: u32,
    pub head_oid: &'a str,
}

/// Records `blocks` as applied in `source`'s PR, all or nothing. A block already applied in
/// that PR keeps its original record (where and when it was first applied).
pub(super) fn insert(
    conn: &mut Connection,
    repository_id: RepositoryId,
    source: &Source<'_>,
    blocks: &[&ChangeBlock],
) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO applied_blocks
                 (repository_id, pr_number, revision, head_oid, path, hash, occurrence, kind,
                  normalized)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (repository_id, pr_number, path, hash, occurrence) DO NOTHING",
        )?;
        for block in blocks {
            stmt.execute(params![
                repository_id.0,
                source.number as i64,
                source.revision,
                source.head_oid,
                block.id.path,
                block.id.hash,
                block.id.occurrence,
                kind_name(block.kind),
                block.normalized,
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Forgets that `blocks` were applied in PR `number`.
pub(super) fn delete(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    blocks: &[BlockId],
) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "DELETE FROM applied_blocks
              WHERE repository_id = ?1 AND pr_number = ?2
                AND path = ?3 AND hash = ?4 AND occurrence = ?5",
        )?;
        for id in blocks {
            stmt.execute(params![
                repository_id.0,
                number as i64,
                id.path,
                id.hash,
                id.occurrence
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Every applied block identity that counts for PR `number` under `scope`, with where it was
/// applied. When several PRs applied the same block, the PR itself wins, then the most recent.
pub(super) fn applied(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    scope: MatchScope,
) -> Result<HashMap<BlockId, AppliedSource>> {
    let only_pr = match scope {
        MatchScope::SamePr => Some(number as i64),
        MatchScope::Repository => None,
    };
    // Ordered from least to most preferred: later rows replace earlier ones below.
    let mut stmt = conn.prepare(
        "SELECT path, hash, occurrence, pr_number, revision, head_oid, applied_at
           FROM applied_blocks
          WHERE repository_id = ?1 AND (?2 IS NULL OR pr_number = ?2)
          ORDER BY pr_number = ?3, applied_at, id",
    )?;
    let rows = stmt.query_map(params![repository_id.0, only_pr, number as i64], |row| {
        Ok((
            BlockId {
                path: row.get(0)?,
                hash: row.get(1)?,
                occurrence: row.get(2)?,
            },
            AppliedSource {
                number: row.get::<_, i64>(3)? as u64,
                revision: row.get(4)?,
                head_oid: row.get(5)?,
                applied_at: row.get(6)?,
            },
        ))
    })?;
    let mut applied = HashMap::new();
    for row in rows {
        let (id, source) = row?;
        applied.insert(id, source);
    }
    Ok(applied)
}

fn kind_name(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Text => "text",
        BlockKind::Binary => "binary",
        BlockKind::PureRename => "pureRename",
        BlockKind::Metadata => "metadata",
        BlockKind::Noise => "noise",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    fn block(path: &str, hash: &str, occurrence: u32) -> ChangeBlock {
        ChangeBlock {
            id: BlockId {
                path: path.into(),
                hash: hash.into(),
                occurrence,
            },
            kind: BlockKind::Text,
            normalized: format!("-{hash}\n+{hash}!\n"),
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            hunk: Some(0),
        }
    }

    fn source(number: u64, revision: u32) -> Source<'static> {
        Source {
            number,
            revision,
            head_oid: "0123456789abcdef0123456789abcdef01234567",
        }
    }

    fn sources(
        map: &HashMap<BlockId, AppliedSource>,
    ) -> std::collections::BTreeMap<String, (u64, u32)> {
        map.iter()
            .map(|(id, source)| (id.to_string(), (source.number, source.revision)))
            .collect()
    }

    /// Widening the match from the PR to the repository is only a parameter: the same rows,
    /// a different scope.
    #[test]
    fn matching_scope_is_a_parameter() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let repository = store
            .with(|conn| {
                conn.execute(
                    "INSERT INTO repositories
                         (owner, name, common_git_dir, remote_name, remote_url, default_branch)
                     VALUES ('acme', 'widgets', '/tmp/widgets/.git', 'origin',
                             'git@github.com:acme/widgets.git', 'main')",
                    [],
                )?;
                Ok(RepositoryId(conn.last_insert_rowid()))
            })
            .unwrap();
        let (a, b, c) = (
            block("a.py", "aaaa", 0),
            block("b.py", "bbbb", 0),
            block("c.py", "cccc", 0),
        );
        store
            .with(|conn| {
                insert(conn, repository, &source(1, 1), &[&a, &b])?;
                insert(conn, repository, &source(4, 2), &[&b, &c])?;
                // Applying again keeps the first record.
                insert(conn, repository, &source(4, 3), &[&c])
            })
            .unwrap();

        let same_pr = store
            .with(|conn| applied(conn, repository, 1, MatchScope::SamePr))
            .unwrap();
        assert_eq!(
            sources(&same_pr),
            [
                ("a.py@aaaa#0".to_string(), (1, 1)),
                ("b.py@bbbb#0".to_string(), (1, 1)),
            ]
            .into()
        );

        let repository_wide = store
            .with(|conn| applied(conn, repository, 1, MatchScope::Repository))
            .unwrap();
        assert_eq!(
            sources(&repository_wide),
            [
                ("a.py@aaaa#0".to_string(), (1, 1)),
                // Applied in both: the PR's own record wins.
                ("b.py@bbbb#0".to_string(), (1, 1)),
                ("c.py@cccc#0".to_string(), (4, 2)),
            ]
            .into()
        );

        store
            .with(|conn| delete(conn, repository, 1, std::slice::from_ref(&b.id)))
            .unwrap();
        let after = store
            .with(|conn| applied(conn, repository, 1, MatchScope::Repository))
            .unwrap();
        // Un-applying in #1 leaves #4's record alone.
        assert_eq!(after.get(&b.id).map(|s| s.number), Some(4));
    }
}
