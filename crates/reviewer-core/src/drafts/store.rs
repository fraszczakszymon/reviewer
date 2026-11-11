//! The `drafts` table (migrations 0011 and 0014): one row per draft, owned by its followed PR,
//! with what re-anchoring found for it; and `draft_reanchorings` (0014), the last re-anchoring of
//! each PR's drafts.

use reviewer_anchor::Anchor;
use rusqlite::{Connection, OptionalExtension, Row, named_params, params};

use super::triage::{DraftsReanchored, Pending};
use super::{Draft, DraftId, PullRequestDrafts, StoredDraft};
use crate::error::{CoreError, Result};
use crate::follow::PrState;
use crate::registry::RepositoryId;

/// Which drafts to load.
pub(super) enum Filter {
    All,
    PullRequest(RepositoryId, u64),
    Draft(DraftId),
}

/// Stores a new draft on a followed PR and returns its id.
pub(super) fn insert(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    revision: u32,
    anchor: &Anchor,
    body: &str,
) -> Result<DraftId> {
    let anchor = serde_json::to_string(anchor)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let tx = conn.transaction()?;
    let followed_pr_id: i64 = tx
        .query_row(
            "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
            params![repository_id.0, number as i64],
            |row| row.get(0),
        )
        .optional()?
        // Unfollowed while the anchor was being captured.
        .ok_or(CoreError::NotFollowed {
            repository_id,
            number,
        })?;
    tx.execute(
        "INSERT INTO drafts (followed_pr_id, revision, anchor, body) VALUES (?1, ?2, ?3, ?4)",
        params![followed_pr_id, revision, anchor, body],
    )?;
    let id = DraftId(tx.last_insert_rowid());
    tx.commit()?;
    Ok(id)
}

/// Replaces a draft's body; false if there's no such draft.
pub(super) fn update_body(conn: &mut Connection, id: DraftId, body: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE drafts
            SET body = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
          WHERE id = ?1",
        params![id.0, body],
    )?;
    Ok(changed > 0)
}

pub(super) fn delete(conn: &mut Connection, id: DraftId) -> Result<()> {
    conn.execute("DELETE FROM drafts WHERE id = ?1", [id.0])?;
    Ok(())
}

/// Deletes published drafts, each only if it still reads as it was published (`updated_at`
/// unchanged), in one transaction. Returns how many were deleted.
pub(super) fn delete_published(conn: &mut Connection, drafts: &[(DraftId, &str)]) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut deleted = 0;
    for (id, updated_at) in drafts {
        deleted += tx.execute(
            "DELETE FROM drafts WHERE id = ?1 AND updated_at = ?2",
            params![id.0, updated_at],
        )?;
    }
    tx.commit()?;
    Ok(deleted)
}

/// Drafts matching `filter`, unordered.
pub(super) fn load(conn: &Connection, filter: Filter) -> Result<Vec<Draft>> {
    let (id, repository_id, number) = match filter {
        Filter::All => (None, None, None),
        Filter::PullRequest(repository_id, number) => {
            (None, Some(repository_id.0), Some(number as i64))
        }
        Filter::Draft(id) => (Some(id.0), None, None),
    };
    let mut stmt = conn.prepare(
        "SELECT d.id, f.repository_id, f.number, d.revision, d.anchor, d.body, d.created_at,
                d.updated_at, f.pinned_revision, d.general,
                -- Imported from an adopted pending review (ticket 19, `crate::adopt`).
                EXISTS (SELECT 1 FROM adopted_review_comments a WHERE a.draft_id = d.id)
           FROM drafts d
           JOIN followed_pull_requests f ON f.id = d.followed_pr_id
          WHERE (?1 IS NULL OR d.id = ?1)
            AND (?2 IS NULL OR (f.repository_id = ?2 AND f.number = ?3))",
    )?;
    let rows = stmt.query_map(params![id, repository_id, number], stored_draft)?;
    rows.map(|row| Ok(Draft::from(row?))).collect()
}

fn stored_draft(row: &Row<'_>) -> rusqlite::Result<StoredDraft> {
    let anchor: String = row.get(4)?;
    let anchor: Anchor = serde_json::from_str(&anchor).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(StoredDraft {
        id: DraftId(row.get(0)?),
        repository_id: RepositoryId(row.get(1)?),
        number: row.get::<_, i64>(2)? as u64,
        revision: row.get(3)?,
        anchor,
        body: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        pinned_revision: row.get(8)?,
        general: row.get(9)?,
        imported: row.get(10)?,
    })
}

/// Every followed PR that has drafts, with what the drafts panel shows about it (drafts not
/// filled in), in repository (`owner/repo`) order, then by number.
pub(super) fn pull_requests_with_drafts(conn: &Connection) -> Result<Vec<PullRequestDrafts>> {
    let mut stmt = conn.prepare(
        "SELECT f.repository_id, rp.owner, rp.name, f.number, d.title, d.state, r.head_oid
           FROM followed_pull_requests f
           JOIN repositories rp ON rp.id = f.repository_id
           JOIN pull_request_details d ON d.followed_pr_id = f.id
           JOIN pull_request_revisions r
             ON r.followed_pr_id = f.id AND r.number = f.pinned_revision
          WHERE EXISTS (SELECT 1 FROM drafts x WHERE x.followed_pr_id = f.id)
          ORDER BY rp.owner, rp.name, f.number",
    )?;
    let rows = stmt.query_map([], |row| {
        let owner: String = row.get(1)?;
        let name: String = row.get(2)?;
        let state: String = row.get(5)?;
        Ok(PullRequestDrafts {
            repository_id: RepositoryId(row.get(0)?),
            repository: format!("{owner}/{name}"),
            number: row.get::<_, i64>(3)? as u64,
            title: row.get(4)?,
            state: match state.as_str() {
                "MERGED" => PrState::Merged,
                "CLOSED" => PrState::Closed,
                _ => PrState::Open,
            },
            pinned_head_oid: row.get(6)?,
            drafts: Vec::new(),
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// A draft's stored triage: the revision it was re-anchored onto and what was found there.
/// `None` when nothing is stored.
pub(super) fn pending(conn: &Connection, id: DraftId) -> Result<Option<(u32, Pending)>> {
    let stored: Option<(u32, String)> = conn
        .query_row(
            "SELECT triage_revision, triage FROM drafts
              WHERE id = ?1 AND triage_revision IS NOT NULL AND triage IS NOT NULL",
            [id.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    // Something unreadable (written by another version) is simply re-anchored again.
    Ok(stored.and_then(|(revision, json)| {
        serde_json::from_str(&json)
            .ok()
            .map(|pending| (revision, pending))
    }))
}

/// The condition that the draft's PR is still pinned to revision `:pinned`, so nothing computed
/// for one pinned revision is written after the review moved on.
const STILL_PINNED: &str = "(SELECT f.pinned_revision FROM followed_pull_requests f
                             WHERE f.id = drafts.followed_pr_id) = :pinned";

/// Puts a draft at `anchor` on the pinned revision `pinned` (carried, confirmed or moved): it
/// needs no triage and is no general comment. With `from`, only if the draft is still on that
/// revision. Returns whether it was written.
pub(super) fn set_anchor(
    conn: &Connection,
    id: DraftId,
    from: Option<u32>,
    pinned: u32,
    anchor: &Anchor,
) -> Result<bool> {
    let anchor = to_json(anchor)?;
    let changed = conn.execute(
        &format!(
            "UPDATE drafts
                SET anchor = :anchor, revision = :pinned, triage_revision = NULL, triage = NULL,
                    general = 0
              WHERE id = :id AND (:from IS NULL OR revision = :from) AND {STILL_PINNED}"
        ),
        named_params! {
            ":anchor": anchor,
            ":pinned": pinned,
            ":id": id.0,
            ":from": from,
        },
    )?;
    Ok(changed > 0)
}

/// Stores what re-anchoring a draft (still on revision `from`) onto the pinned revision `pinned`
/// found. Returns whether it was written.
pub(super) fn set_pending(
    conn: &Connection,
    id: DraftId,
    from: u32,
    pinned: u32,
    pending: &Pending,
) -> Result<bool> {
    let pending = to_json(pending)?;
    let changed = conn.execute(
        &format!(
            "UPDATE drafts SET triage_revision = :pinned, triage = :pending
              WHERE id = :id AND revision = :from AND general = 0 AND {STILL_PINNED}"
        ),
        named_params! {
            ":pinned": pinned,
            ":pending": pending,
            ":id": id.0,
            ":from": from,
        },
    )?;
    Ok(changed > 0)
}

/// Turns a draft waiting for triage on the pinned revision `pinned` into a general PR comment.
/// Returns whether it was written.
pub(super) fn set_general(conn: &Connection, id: DraftId, pinned: u32) -> Result<bool> {
    let changed = conn.execute(
        &format!(
            "UPDATE drafts SET general = 1, triage_revision = NULL, triage = NULL
              WHERE id = :id AND general = 0 AND revision <> :pinned AND {STILL_PINNED}"
        ),
        named_params! { ":id": id.0, ":pinned": pinned },
    )?;
    Ok(changed > 0)
}

/// Records a re-anchoring of a followed PR's drafts onto revision `to`. A move (`from` given)
/// replaces the last record; catching up later (no `from`) adds to the record of the same
/// revision.
pub(super) fn record_reanchoring(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    from: Option<u32>,
    to: u32,
    counts: &DraftsReanchored,
) -> Result<()> {
    let Some(followed_pr_id) = followed_pr_id(conn, repository_id, number)? else {
        return Ok(());
    };
    if from.is_none() {
        let added = conn.execute(
            "UPDATE draft_reanchorings
                SET carried = carried + ?3, probable = probable + ?4, orphaned = orphaned + ?5,
                    reanchored_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
              WHERE followed_pr_id = ?1 AND to_revision = ?2",
            params![
                followed_pr_id,
                to,
                counts.carried,
                counts.probable,
                counts.orphaned
            ],
        )?;
        if added > 0 {
            return Ok(());
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO draft_reanchorings
             (followed_pr_id, from_revision, to_revision, carried, probable, orphaned)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            followed_pr_id,
            from,
            to,
            counts.carried,
            counts.probable,
            counts.orphaned
        ],
    )?;
    Ok(())
}

/// The last re-anchoring of a followed PR's drafts: `(from, to, carried)`.
pub(super) fn last_reanchoring(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<(Option<u32>, u32, u32)>> {
    Ok(conn
        .query_row(
            "SELECT r.from_revision, r.to_revision, r.carried
               FROM draft_reanchorings r
               JOIN followed_pull_requests f ON f.id = r.followed_pr_id
              WHERE f.repository_id = ?1 AND f.number = ?2",
            params![repository_id.0, number as i64],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?)
}

fn followed_pr_id(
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

fn to_json(value: &impl serde::Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?)
}
