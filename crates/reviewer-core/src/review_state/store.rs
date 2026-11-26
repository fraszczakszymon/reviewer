//! Review state tables: `applied_blocks` (one row per change block applied in a PR, keyed on the
//! block identity within the repository), `applied_overrides` (un-applied here although applied
//! through another PR), `reopened_blocks` (changed since applied, after a revision move) and the
//! repository's matching scope (`repositories.applied_scope`).

use std::collections::{BTreeSet, HashMap};

use reviewer_git::{BlockId, BlockKind, ChangeBlock};
use rusqlite::{Connection, OptionalExtension, params};

use super::{AppliedSource, MatchScope};
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// Where blocks are being applied: a PR and its pinned revision.
pub(super) struct Source<'a> {
    pub number: u64,
    pub revision: u32,
    pub head_oid: &'a str,
    /// The PR's title, kept for the badge once the PR is no longer followed.
    pub title: &'a str,
}

/// A reopened block as stored: what had been applied before, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reopened {
    pub previous: String,
    pub source: AppliedSource,
}

/// The current title of PR `number` if it is followed, else the title stored with the record.
const TITLE: &str = "COALESCE(
    (SELECT d.title FROM followed_pull_requests f
       JOIN pull_request_details d ON d.followed_pr_id = f.id
      WHERE f.repository_id = ?1 AND f.number = {pr}),
    {stored})";

fn title_of(pr: &str, stored: &str) -> String {
    TITLE.replace("{pr}", pr).replace("{stored}", stored)
}

/// Records `blocks` as applied in `source`'s PR, all or nothing. A block already applied in that
/// PR keeps its original record (where and when it was first applied). Applying a block clears
/// this PR's override and reopened state for it.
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
                  normalized, pr_title)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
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
                source.title,
            ])?;
        }
    }
    let ids: Vec<&BlockId> = blocks.iter().map(|block| &block.id).collect();
    forget(&tx, "applied_overrides", repository_id, source.number, &ids)?;
    forget(&tx, "reopened_blocks", repository_id, source.number, &ids)?;
    tx.commit()?;
    Ok(())
}

/// Un-applies `blocks` in PR `number`: forgets this PR's own records and reopened state (a
/// reopened block whose text is what was applied counts as applied) and, for blocks that another
/// PR of the repository applied, records a local override so they stop matching here (that PR
/// keeps its state).
pub(super) fn delete(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    blocks: &[BlockId],
) -> Result<()> {
    let tx = conn.transaction()?;
    let ids: Vec<&BlockId> = blocks.iter().collect();
    forget(&tx, "applied_blocks", repository_id, number, &ids)?;
    forget(&tx, "reopened_blocks", repository_id, number, &ids)?;
    add_overrides(&tx, repository_id, number, &ids)?;
    tx.commit()?;
    Ok(())
}

/// Records a local override in PR `number` for each of `ids` that another PR of the repository
/// applied, so it stops matching here (that PR keeps its state).
pub(crate) fn add_overrides(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    ids: &[&BlockId],
) -> Result<()> {
    let mut stmt = conn.prepare(
        "INSERT INTO applied_overrides (repository_id, pr_number, path, hash, occurrence)
         SELECT ?1, ?2, ?3, ?4, ?5
          WHERE EXISTS (SELECT 1 FROM applied_blocks
                         WHERE repository_id = ?1 AND pr_number <> ?2
                           AND path = ?3 AND hash = ?4 AND occurrence = ?5)
         ON CONFLICT (repository_id, pr_number, path, hash, occurrence) DO NOTHING",
    )?;
    for id in ids {
        stmt.execute(params![
            repository_id.0,
            number as i64,
            id.path,
            id.hash,
            id.occurrence
        ])?;
    }
    Ok(())
}

/// Deletes PR `number`'s rows of `table` for `ids`.
fn forget(
    conn: &Connection,
    table: &str,
    repository_id: RepositoryId,
    number: u64,
    ids: &[&BlockId],
) -> Result<()> {
    let mut stmt = conn.prepare(&format!(
        "DELETE FROM {table}
          WHERE repository_id = ?1 AND pr_number = ?2
            AND path = ?3 AND hash = ?4 AND occurrence = ?5"
    ))?;
    for id in ids {
        stmt.execute(params![
            repository_id.0,
            number as i64,
            id.path,
            id.hash,
            id.occurrence
        ])?;
    }
    Ok(())
}

/// The applied block identities in the files `paths` that count for PR `number` under `scope`,
/// with where they were applied. Records of other PRs that this PR overrode don't count. When
/// several PRs applied the same block, the PR itself wins, then the most recent.
///
/// Only the files asked for are read (through `applied_blocks_by_identity`): the records of a
/// repository grow with every review, and a PR only ever looks up blocks of its own diffs.
pub(super) fn applied(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    scope: MatchScope,
    paths: &BTreeSet<&str>,
) -> Result<HashMap<BlockId, AppliedSource>> {
    let only_pr = match scope {
        MatchScope::SamePr => Some(number as i64),
        MatchScope::Repository => None,
    };
    // Ordered from least to most preferred: later rows replace earlier ones below.
    let mut stmt = conn.prepare(&format!(
        "SELECT a.path, a.hash, a.occurrence, a.pr_number, a.revision, a.head_oid, a.applied_at,
                {title}
           FROM applied_blocks a
          WHERE a.repository_id = ?1 AND a.path = ?4 AND (?2 IS NULL OR a.pr_number = ?2)
            AND (a.pr_number = ?3 OR NOT EXISTS (
                    SELECT 1 FROM applied_overrides o
                     WHERE o.repository_id = a.repository_id AND o.pr_number = ?3
                       AND o.path = a.path AND o.hash = a.hash AND o.occurrence = a.occurrence))
          ORDER BY a.pr_number = ?3, a.applied_at, a.id",
        title = title_of("a.pr_number", "a.pr_title"),
    ))?;
    let mut applied = HashMap::new();
    for path in paths {
        let rows = stmt.query_map(
            params![repository_id.0, only_pr, number as i64, path],
            |row| {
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
                        title: row.get(7)?,
                    },
                ))
            },
        )?;
        for row in rows {
            let (id, source) = row?;
            applied.insert(id, source);
        }
    }
    Ok(applied)
}

/// PR `number`'s reopened blocks, by identity.
pub(crate) fn reopened(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<HashMap<BlockId, Reopened>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT r.path, r.hash, r.occurrence, r.previous, r.source_pr_number, r.source_revision,
                r.source_head_oid, r.source_applied_at,
                {title}
           FROM reopened_blocks r
          WHERE r.repository_id = ?1 AND r.pr_number = ?2",
        title = title_of(
            "r.source_pr_number",
            "(SELECT a.pr_title FROM applied_blocks a
               WHERE a.repository_id = ?1 AND a.pr_number = r.source_pr_number
                 AND a.pr_title IS NOT NULL LIMIT 1)"
        ),
    ))?;
    let rows = stmt.query_map(params![repository_id.0, number as i64], |row| {
        Ok((
            BlockId {
                path: row.get(0)?,
                hash: row.get(1)?,
                occurrence: row.get(2)?,
            },
            Reopened {
                previous: row.get(3)?,
                source: AppliedSource {
                    number: row.get::<_, i64>(4)? as u64,
                    revision: row.get(5)?,
                    head_oid: row.get(6)?,
                    applied_at: row.get(7)?,
                    title: row.get(8)?,
                },
            },
        ))
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// Replaces PR `number`'s reopened blocks (after a revision move). Run inside the move's
/// transaction.
pub(crate) fn replace_reopened(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    reopened: &[(BlockId, Reopened)],
) -> Result<()> {
    conn.execute(
        "DELETE FROM reopened_blocks WHERE repository_id = ?1 AND pr_number = ?2",
        params![repository_id.0, number as i64],
    )?;
    let mut stmt = conn.prepare(
        "INSERT INTO reopened_blocks
             (repository_id, pr_number, path, hash, occurrence, previous, source_pr_number,
              source_revision, source_head_oid, source_applied_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (id, block) in reopened {
        stmt.execute(params![
            repository_id.0,
            number as i64,
            id.path,
            id.hash,
            id.occurrence,
            block.previous,
            block.source.number as i64,
            block.source.revision,
            block.source.head_oid,
            block.source.applied_at,
        ])?;
    }
    Ok(())
}

/// The repository's matching scope.
pub(super) fn scope(conn: &Connection, repository_id: RepositoryId) -> Result<MatchScope> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT applied_scope FROM repositories WHERE id = ?1",
            [repository_id.0],
            |row| row.get(0),
        )
        .optional()?;
    match stored.as_deref() {
        None => Err(CoreError::RepositoryNotFound { id: repository_id }),
        Some("samePr") => Ok(MatchScope::SamePr),
        Some(_) => Ok(MatchScope::Repository),
    }
}

pub(super) fn set_scope(
    conn: &Connection,
    repository_id: RepositoryId,
    scope: MatchScope,
) -> Result<()> {
    let name = match scope {
        MatchScope::SamePr => "samePr",
        MatchScope::Repository => "repository",
    };
    let updated = conn.execute(
        "UPDATE repositories SET applied_scope = ?2 WHERE id = ?1",
        params![repository_id.0, name],
    )?;
    if updated == 0 {
        return Err(CoreError::RepositoryNotFound { id: repository_id });
    }
    Ok(())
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
            title: "A PR",
        }
    }

    fn sources(
        map: &HashMap<BlockId, AppliedSource>,
    ) -> std::collections::BTreeMap<String, (u64, u32)> {
        map.iter()
            .map(|(id, source)| (id.to_string(), (source.number, source.revision)))
            .collect()
    }

    fn repository(store: &Store) -> RepositoryId {
        store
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
            .unwrap()
    }

    /// Widening the match from the PR to the repository is only a parameter: the same rows,
    /// a different scope.
    #[test]
    fn matching_scope_is_a_parameter() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let repository = repository(&store);
        let files: BTreeSet<&str> = ["a.py", "b.py", "c.py"].into();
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
            .with(|conn| applied(conn, repository, 1, MatchScope::SamePr, &files))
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
            .with(|conn| applied(conn, repository, 1, MatchScope::Repository, &files))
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
        // Only the files asked for are read.
        let in_a = store
            .with(|conn| {
                applied(
                    conn,
                    repository,
                    1,
                    MatchScope::Repository,
                    &["a.py"].into(),
                )
            })
            .unwrap();
        assert_eq!(sources(&in_a), [("a.py@aaaa#0".to_string(), (1, 1))].into());
        assert_eq!(
            repository_wide[&c.id].title.as_deref(),
            Some("A PR"),
            "the stored title, as #4 isn't followed"
        );

        // Un-applying in #1 leaves #4's record alone, and overrides it in #1 only.
        store
            .with(|conn| delete(conn, repository, 1, &[b.id.clone(), c.id.clone()]))
            .unwrap();
        let after = store
            .with(|conn| applied(conn, repository, 1, MatchScope::Repository, &files))
            .unwrap();
        assert_eq!(
            sources(&after),
            [("a.py@aaaa#0".to_string(), (1, 1))].into()
        );
        let in_four = store
            .with(|conn| applied(conn, repository, 4, MatchScope::SamePr, &files))
            .unwrap();
        assert_eq!(in_four.len(), 2);

        // Applying in #1 again lifts the override.
        store
            .with(|conn| insert(conn, repository, &source(1, 2), &[&c]))
            .unwrap();
        let again = store
            .with(|conn| applied(conn, repository, 1, MatchScope::Repository, &files))
            .unwrap();
        assert_eq!(again.get(&c.id).map(|s| s.number), Some(1));
        assert!(!again.contains_key(&b.id), "b stays overridden");
    }

    #[test]
    fn the_scope_defaults_to_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let repository = repository(&store);
        let read = || store.with(|conn| scope(conn, repository)).unwrap();
        assert_eq!(read(), MatchScope::Repository);
        store
            .with(|conn| set_scope(conn, repository, MatchScope::SamePr))
            .unwrap();
        assert_eq!(read(), MatchScope::SamePr);
        let missing = RepositoryId(repository.0 + 1);
        assert!(matches!(
            store.with(|conn| scope(conn, missing)),
            Err(CoreError::RepositoryNotFound { .. })
        ));
    }
}
