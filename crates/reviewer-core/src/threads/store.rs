//! Thread tables (migration 0012): `review_threads`, `review_thread_comments`,
//! `review_thread_fetches`, `review_thread_placements`, and `followed_pull_requests.opened_at`.

use std::collections::{HashMap, HashSet};

use reviewer_anchor::ThreadPlacement;
use reviewer_github::ReviewThread;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::registry::RepositoryId;

/// The row id of a followed PR.
pub(super) fn followed_pr_id(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
            params![repository_id.0, number as i64],
            |row| row.get(0),
        )
        .optional()?)
}

/// A followed PR's cached threads.
pub(super) struct Stored {
    pub followed_pr_id: i64,
    /// In the order GitHub listed them.
    pub threads: Vec<ReviewThread>,
    /// Ids of the comments seen when the PR was last opened (or followed).
    pub seen: HashSet<String>,
    /// When R7 was last fetched; `None` if never.
    pub fetched_at: Option<String>,
    /// Your GitHub login as R1 last reported it: your own comments are never new.
    pub viewer: Option<String>,
}

fn to_json<T: serde::Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
}

/// Replaces the cached threads of a followed PR, all or nothing. Comments seen before stay seen;
/// on the first fetch (following the PR) everything counts as seen, so a newly followed PR
/// starts without a "new replies" badge. Placements of threads that are gone are dropped; the
/// others stay, and are recomputed on the next read if what they were computed from changed.
pub(super) fn save(
    conn: &mut Connection,
    followed_pr_id: i64,
    threads: &[ReviewThread],
    now: &str,
) -> Result<()> {
    let tx = conn.transaction()?;
    let first_fetch = tx
        .query_row(
            "SELECT 1 FROM review_thread_fetches WHERE followed_pr_id = ?1",
            [followed_pr_id],
            |_| Ok(()),
        )
        .optional()?
        .is_none();
    let seen_before: HashSet<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM review_thread_comments WHERE followed_pr_id = ?1 AND seen = 1",
        )?;
        let ids = stmt.query_map([followed_pr_id], |row| row.get(0))?;
        ids.collect::<rusqlite::Result<_>>()?
    };
    for table in ["review_threads", "review_thread_comments"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE followed_pr_id = ?1"),
            [followed_pr_id],
        )?;
    }
    for (position, thread) in threads.iter().enumerate() {
        tx.execute(
            "INSERT OR REPLACE INTO review_threads (followed_pr_id, id, position, thread)
             VALUES (?1, ?2, ?3, ?4)",
            params![followed_pr_id, thread.id, position as i64, to_json(thread)?],
        )?;
        for comment in &thread.comments {
            tx.execute(
                "INSERT OR REPLACE INTO review_thread_comments
                     (followed_pr_id, id, thread_id, author_login, created_at, seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    followed_pr_id,
                    comment.id,
                    thread.id,
                    comment.author.as_ref().map(|a| a.login.as_str()),
                    comment.created_at,
                    first_fetch || seen_before.contains(&comment.id),
                ],
            )?;
        }
    }
    tx.execute(
        "DELETE FROM review_thread_placements
          WHERE followed_pr_id = ?1
            AND thread_id NOT IN (SELECT id FROM review_threads WHERE followed_pr_id = ?1)",
        [followed_pr_id],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO review_thread_fetches (followed_pr_id, fetched_at)
         VALUES (?1, ?2)",
        params![followed_pr_id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// The cached threads of a followed PR; `None` when it isn't followed.
pub(super) fn load(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<Stored>> {
    let Some(followed_pr_id) = followed_pr_id(conn, repository_id, number)? else {
        return Ok(None);
    };
    let mut stmt = conn
        .prepare("SELECT thread FROM review_threads WHERE followed_pr_id = ?1 ORDER BY position")?;
    let rows = stmt.query_map([followed_pr_id], |row| {
        let json: String = row.get(0)?;
        serde_json::from_str::<ReviewThread>(&json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, error.into())
        })
    })?;
    let threads = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = conn
        .prepare("SELECT id FROM review_thread_comments WHERE followed_pr_id = ?1 AND seen = 1")?;
    let seen = stmt
        .query_map([followed_pr_id], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    let fetched_at = conn
        .query_row(
            "SELECT fetched_at FROM review_thread_fetches WHERE followed_pr_id = ?1",
            [followed_pr_id],
            |row| row.get(0),
        )
        .optional()?;
    let viewer = conn
        .query_row("SELECT login FROM github_viewer WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(Some(Stored {
        followed_pr_id,
        threads,
        seen,
        fetched_at,
        viewer,
    }))
}

/// A cached placement: the hash of what it was computed from, and where the thread landed.
pub(super) type CachedPlacement = (String, ThreadPlacement);

/// The cached placements of a PR's threads on one revision, by thread id. A row that no longer
/// decodes is left out (and so placed again).
pub(super) fn placements(
    conn: &Connection,
    followed_pr_id: i64,
    revision: u32,
) -> Result<HashMap<String, CachedPlacement>> {
    let mut stmt = conn.prepare(
        "SELECT thread_id, input_hash, placement FROM review_thread_placements
          WHERE followed_pr_id = ?1 AND revision = ?2",
    )?;
    let rows = stmt.query_map(params![followed_pr_id, revision], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (thread, hash, json) = row?;
        if let Ok(placement) = serde_json::from_str(&json) {
            out.insert(thread, (hash, placement));
        }
    }
    Ok(out)
}

/// Stores placements on one revision (replacing older ones of the same threads). Nothing is
/// stored for threads a refresh removed meanwhile.
pub(super) fn save_placements(
    conn: &mut Connection,
    followed_pr_id: i64,
    revision: u32,
    placements: &[(String, String, ThreadPlacement)],
) -> Result<()> {
    let tx = conn.transaction()?;
    for (thread, hash, placement) in placements {
        tx.execute(
            "INSERT OR REPLACE INTO review_thread_placements
                 (followed_pr_id, revision, thread_id, input_hash, placement)
             SELECT ?1, ?2, ?3, ?4, ?5
              WHERE EXISTS (SELECT 1 FROM review_threads WHERE followed_pr_id = ?1 AND id = ?3)",
            params![followed_pr_id, revision, thread, hash, to_json(placement)?],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Records that the reviewer opened the PR: every cached comment is seen from now on. False if
/// the PR isn't followed.
pub(super) fn mark_opened(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    now: &str,
) -> Result<bool> {
    let tx = conn.transaction()?;
    let Some(followed_pr_id) = followed_pr_id(&tx, repository_id, number)? else {
        return Ok(false);
    };
    tx.execute(
        "UPDATE followed_pull_requests SET opened_at = ?2 WHERE id = ?1",
        params![followed_pr_id, now],
    )?;
    tx.execute(
        "UPDATE review_thread_comments SET seen = 1 WHERE followed_pr_id = ?1 AND seen = 0",
        [followed_pr_id],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Followed PRs whose threads were never fetched (followed before threads were cached).
pub(crate) fn never_fetched(conn: &Connection) -> Result<HashSet<i64>> {
    let mut stmt = conn.prepare(
        "SELECT f.id FROM followed_pull_requests f
          WHERE NOT EXISTS (SELECT 1 FROM review_thread_fetches t WHERE t.followed_pr_id = f.id)",
    )?;
    let ids = stmt.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// The SQL expression counting a followed PR's new replies (for `f`, a `followed_pull_requests`
/// row): thread comments not seen yet, except your own.
pub(crate) const NEW_REPLIES_SQL: &str = "(SELECT COUNT(*) FROM review_thread_comments c
      WHERE c.followed_pr_id = f.id AND c.seen = 0
        AND (c.author_login IS NULL
             OR NOT EXISTS (SELECT 1 FROM github_viewer v
                             WHERE v.login = c.author_login COLLATE NOCASE)))";
