//! The `drafts` table (migration 0008): one row per draft, owned by its followed PR.

use reviewer_anchor::Anchor;
use rusqlite::{Connection, OptionalExtension, Row, params};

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
                d.updated_at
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
