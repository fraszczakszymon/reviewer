//! `adopted_reviews` and `adopted_review_comments` (migration 0017): the pending review adopted
//! on each followed PR, and every comment of it that was imported (as a draft or a queued reply).

use std::collections::HashSet;

use reviewer_github::PendingReview;
use rusqlite::{Connection, OptionalExtension, params};

use super::{AdoptedReview, Import, Imported};
use crate::drafts::DraftId;
use crate::error::{CoreError, Result};
use crate::outbox::{OutboxItemId, insert_imported_reply};
use crate::registry::RepositoryId;

fn followed_pr_id(conn: &Connection, repository_id: RepositoryId, number: u64) -> Result<i64> {
    conn.query_row(
        "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
        params![repository_id.0, number as i64],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(CoreError::NotFollowed {
        repository_id,
        number,
    })
}

/// The review adopted on a followed PR, if any.
pub(super) fn load(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<AdoptedReview>> {
    Ok(conn
        .query_row(
            "SELECT a.review_id, a.commit_oid, a.body, a.comments, a.adopted_at, a.checked_at,
                    (SELECT COUNT(*) FROM adopted_review_comments c
                      WHERE c.followed_pr_id = a.followed_pr_id AND c.draft_id IS NOT NULL),
                    (SELECT COUNT(*) FROM adopted_review_comments c
                      WHERE c.followed_pr_id = a.followed_pr_id AND c.outbox_item_id IS NOT NULL)
               FROM adopted_reviews a
               JOIN followed_pull_requests f ON f.id = a.followed_pr_id
              WHERE f.repository_id = ?1 AND f.number = ?2",
            params![repository_id.0, number as i64],
            |row| {
                Ok(AdoptedReview {
                    repository_id,
                    number,
                    review_id: row.get(0)?,
                    commit_oid: row.get(1)?,
                    body: row.get(2)?,
                    comments: row.get(3)?,
                    adopted_at: row.get(4)?,
                    checked_at: row.get(5)?,
                    drafts: row.get(6)?,
                    replies: row.get(7)?,
                })
            },
        )
        .optional()?)
}

/// Adopts `pending` on a followed PR, or records the check of the one already adopted. Adopting
/// another review releases the previous one (what was imported from it stays).
pub(super) fn adopt(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    pending: &PendingReview,
    comments: u32,
) -> Result<()> {
    let tx = conn.transaction()?;
    let followed_pr_id = followed_pr_id(&tx, repository_id, number)?;
    tx.execute(
        "DELETE FROM adopted_reviews WHERE followed_pr_id = ?1 AND review_id <> ?2",
        params![followed_pr_id, pending.id],
    )?;
    // An upsert, never a replace: replacing the row would drop its imported comments.
    tx.execute(
        "INSERT INTO adopted_reviews (followed_pr_id, review_id, commit_oid, body, comments)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (followed_pr_id) DO UPDATE
            SET commit_oid = excluded.commit_oid, body = excluded.body,
                comments = excluded.comments,
                checked_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
        params![
            followed_pr_id,
            pending.id,
            pending.commit_oid,
            pending.body,
            comments
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// The ids of every comment imported from the review adopted on a followed PR.
pub(super) fn imported_comments(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT c.comment_id
           FROM adopted_review_comments c
           JOIN followed_pull_requests f ON f.id = c.followed_pr_id
          WHERE f.repository_id = ?1 AND f.number = ?2",
    )?;
    let rows = stmt.query_map(params![repository_id.0, number as i64], |row| row.get(0))?;
    rows.map(|row| Ok(row?)).collect()
}

/// The drafts and outbox items imported from the adopted review that are still here.
pub(super) fn imported_here(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<(Vec<DraftId>, Vec<OutboxItemId>)> {
    let mut stmt = conn.prepare(
        "SELECT c.draft_id, c.outbox_item_id
           FROM adopted_review_comments c
           JOIN followed_pull_requests f ON f.id = c.followed_pr_id
          WHERE f.repository_id = ?1 AND f.number = ?2",
    )?;
    let rows = stmt.query_map(params![repository_id.0, number as i64], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?))
    })?;
    let mut drafts = Vec::new();
    let mut items = Vec::new();
    for row in rows {
        let (draft, item) = row?;
        drafts.extend(draft.map(DraftId));
        items.extend(item.map(OutboxItemId));
    }
    Ok((drafts, items))
}

/// Stores what an import found, in one transaction: each comment is claimed once, so a check
/// running alongside never imports it twice. Returns what was created.
pub(super) fn insert(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    imports: &[Import<'_>],
) -> Result<Imported> {
    let tx = conn.transaction()?;
    let followed_pr_id = followed_pr_id(&tx, repository_id, number)?;
    let mut imported = Imported::default();
    for import in imports {
        let comment_id = match import {
            Import::Draft { comment_id, .. } | Import::Reply { comment_id, .. } => *comment_id,
        };
        let claimed = tx.execute(
            "INSERT INTO adopted_review_comments (followed_pr_id, comment_id) VALUES (?1, ?2)
             ON CONFLICT DO NOTHING",
            params![followed_pr_id, comment_id],
        )?;
        if claimed == 0 {
            continue;
        }
        let (draft, item) = match import {
            Import::Draft {
                revision,
                anchor,
                body,
                ..
            } => {
                let anchor = serde_json::to_string(anchor)
                    .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
                tx.execute(
                    "INSERT INTO drafts (followed_pr_id, revision, anchor, body)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![followed_pr_id, revision, anchor, body],
                )?;
                let id = DraftId(tx.last_insert_rowid());
                imported.drafts.push(id);
                (Some(id.0), None)
            }
            Import::Reply {
                thread_id, body, ..
            } => {
                let id = insert_imported_reply(&tx, followed_pr_id, thread_id, body)?;
                imported.replies.push(id);
                (None, Some(id.0))
            }
        };
        tx.execute(
            "UPDATE adopted_review_comments SET draft_id = ?3, outbox_item_id = ?4
              WHERE followed_pr_id = ?1 AND comment_id = ?2",
            params![followed_pr_id, comment_id, draft, item],
        )?;
    }
    tx.commit()?;
    Ok(imported)
}

/// Releases the adopted review `review_id` of a followed PR (if it's still the adopted one): what
/// was imported from it stays, as ordinary drafts and replies, except that with `drop_unedited`
/// (it was submitted on github.com) the ones nobody edited here are deleted. Returns how many were
/// deleted.
pub(super) fn release(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    review_id: &str,
    drop_unedited: bool,
) -> Result<u32> {
    let tx = conn.transaction()?;
    let Some(followed_pr_id) = tx
        .query_row(
            "SELECT a.followed_pr_id FROM adopted_reviews a
               JOIN followed_pull_requests f ON f.id = a.followed_pr_id
              WHERE f.repository_id = ?1 AND f.number = ?2 AND a.review_id = ?3",
            params![repository_id.0, number as i64, review_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
    else {
        return Ok(0);
    };
    let mut removed = 0;
    if drop_unedited {
        removed += tx.execute(
            "DELETE FROM drafts
              WHERE updated_at = created_at
                AND id IN (SELECT draft_id FROM adopted_review_comments
                            WHERE followed_pr_id = ?1 AND draft_id IS NOT NULL)",
            [followed_pr_id],
        )?;
        removed += tx.execute(
            "DELETE FROM outbox_items
              WHERE updated_at = created_at
                AND id IN (SELECT outbox_item_id FROM adopted_review_comments
                            WHERE followed_pr_id = ?1 AND outbox_item_id IS NOT NULL)",
            [followed_pr_id],
        )?;
    }
    // Its imported comments go with it.
    tx.execute(
        "DELETE FROM adopted_reviews WHERE followed_pr_id = ?1",
        [followed_pr_id],
    )?;
    tx.commit()?;
    Ok(removed as u32)
}
