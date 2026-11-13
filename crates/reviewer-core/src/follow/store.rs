//! Followed PR tables: `followed_pull_requests`, `pull_request_revisions` and
//! `pull_request_details`.

use std::collections::HashSet;

use reviewer_git::Revision;
use reviewer_github::{PullRequestDetails, ReviewStatus};
use rusqlite::{Connection, Row, params};

use super::{FollowedPr, PrLabel, PrState, RevisionInfo};
use crate::error::Result;
use crate::pull_requests::PrAuthor;
use crate::registry::RepositoryId;

/// Numbers of the PRs followed in a repository.
pub(crate) fn followed_numbers(
    conn: &Connection,
    repository_id: RepositoryId,
) -> Result<HashSet<u64>> {
    let mut stmt =
        conn.prepare("SELECT number FROM followed_pull_requests WHERE repository_id = ?1")?;
    let numbers = stmt.query_map([repository_id.0], |row| row.get::<_, i64>(0))?;
    numbers.map(|number| Ok(number? as u64)).collect()
}

/// Stores a newly followed PR with revision 1, pinned, and its details, all or nothing.
pub(super) fn insert_followed(
    conn: &mut Connection,
    repository_id: RepositoryId,
    details: &PullRequestDetails,
    revision: &Revision,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO followed_pull_requests (repository_id, number, pinned_revision)
         VALUES (?1, ?2, 1)",
        params![repository_id.0, details.summary.number as i64],
    )?;
    let id = tx.last_insert_rowid();
    insert_revision(&tx, id, 1, revision, &details.summary.base_ref_name)?;
    save_details(&tx, id, details)?;
    tx.commit()?;
    Ok(())
}

/// Records revision `number` of a followed PR (its head is kept alive by
/// `refs/reviewer/pr/<N>/rev/<number>`).
pub(crate) fn insert_revision(
    conn: &Connection,
    followed_pr_id: i64,
    number: u32,
    revision: &Revision,
    base_ref_name: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO pull_request_revisions
             (followed_pr_id, number, head_oid, base_oid, merge_base_oid, base_ref_name)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            followed_pr_id,
            number,
            revision.head.as_str(),
            revision.base.as_str(),
            revision.merge_base.as_str(),
            base_ref_name,
        ],
    )?;
    Ok(())
}

/// Stores (or replaces) the cached R6 details of a followed PR.
pub(crate) fn save_details(
    conn: &Connection,
    followed_pr_id: i64,
    details: &PullRequestDetails,
) -> Result<()> {
    let summary = &details.summary;
    let labels: Vec<PrLabel> = details
        .labels
        .iter()
        .map(|label| PrLabel {
            name: label.name.clone(),
            color: label.color.clone(),
        })
        .collect();
    let labels = serde_json::to_string(&labels)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let state = match PrState::from(details) {
        PrState::Open => "OPEN",
        PrState::Closed => "CLOSED",
        PrState::Merged => "MERGED",
    };
    conn.execute(
        "INSERT OR REPLACE INTO pull_request_details
             (followed_pr_id, node_id, title, body, url, author_login, author_is_bot, state,
              is_draft, base_ref_name, head_ref_name, is_cross_repository, head_repository,
              head_repository_url, labels, created_at, updated_at, merged_at, closed_at,
              head_ref_oid, base_ref_oid, review_status, author_name)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
                 ?19, ?20, ?21, ?22, ?23)",
        params![
            followed_pr_id,
            summary.id,
            summary.title,
            details.body,
            summary.url,
            summary.author.as_ref().map(|author| author.login.as_str()),
            summary.author.as_ref().is_some_and(|author| author.is_bot),
            state,
            summary.is_draft,
            summary.base_ref_name,
            summary.head_ref_name,
            summary.is_cross_repository,
            details.head_repository.as_ref().map(ToString::to_string),
            details.head_repository_url,
            labels,
            summary.created_at,
            summary.updated_at,
            details.merged_at,
            details.closed_at,
            summary.head_ref_oid,
            summary.base_ref_oid,
            review_status_text(details.review_status),
            summary.author_name,
        ],
    )?;
    Ok(())
}

fn review_status_text(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Waiting => "waiting",
        ReviewStatus::ChangesRequested => "changes_requested",
        ReviewStatus::Approved => "approved",
    }
}

fn review_status_of(text: Option<String>) -> Option<ReviewStatus> {
    match text?.as_str() {
        "waiting" => Some(ReviewStatus::Waiting),
        "changes_requested" => Some(ReviewStatus::ChangesRequested),
        "approved" => Some(ReviewStatus::Approved),
        _ => None,
    }
}

/// Pins a followed PR's review to revision `to`, if it is still pinned to `from`. Returns whether
/// it was.
pub(crate) fn move_pinned_revision(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    from: u32,
    to: u32,
) -> Result<bool> {
    let updated = conn.execute(
        "UPDATE followed_pull_requests SET pinned_revision = ?4
          WHERE repository_id = ?1 AND number = ?2 AND pinned_revision = ?3
            AND EXISTS (SELECT 1 FROM pull_request_revisions r
                         WHERE r.followed_pr_id = followed_pull_requests.id AND r.number = ?4)",
        params![repository_id.0, number as i64, from, to],
    )?;
    Ok(updated == 1)
}

/// Forgets a followed PR; its revisions and details go with it.
pub(super) fn delete_followed(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<()> {
    conn.execute(
        "DELETE FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
        params![repository_id.0, number as i64],
    )?;
    Ok(())
}

/// Every recorded revision of a followed PR, oldest first (none if it isn't followed).
pub(super) fn revisions(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Vec<RevisionInfo>> {
    let mut stmt = conn.prepare(
        "SELECT r.number, r.head_oid, r.base_oid, r.merge_base_oid, r.base_ref_name, r.fetched_at
           FROM pull_request_revisions r
           JOIN followed_pull_requests f ON f.id = r.followed_pr_id
          WHERE f.repository_id = ?1 AND f.number = ?2
          ORDER BY r.number",
    )?;
    let rows = stmt.query_map(params![repository_id.0, number as i64], |row| {
        Ok(RevisionInfo {
            number: row.get(0)?,
            head_oid: row.get(1)?,
            base_oid: row.get(2)?,
            merge_base_oid: row.get(3)?,
            base_ref_name: row.get(4)?,
            fetched_at: row.get(5)?,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// Followed PRs (all, or just one), by `owner/repo`, then number.
pub(super) fn load(
    conn: &Connection,
    only: Option<(RepositoryId, u64)>,
) -> Result<Vec<FollowedPr>> {
    let (repository_id, number) = match only {
        Some((repository_id, number)) => (Some(repository_id.0), Some(number as i64)),
        None => (None, None),
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT f.repository_id, f.number, f.followed_at, f.last_synced_at,
                d.title, d.body, d.url, d.author_login, d.author_is_bot, d.state, d.is_draft,
                d.base_ref_name, d.head_ref_name, d.is_cross_repository, d.head_repository,
                d.head_repository_url, d.labels, d.created_at, d.updated_at, d.merged_at,
                d.closed_at,
                r.number, r.head_oid, r.base_oid, r.merge_base_oid, r.base_ref_name, r.fetched_at,
                lr.number, lr.head_oid, lr.base_oid, lr.merge_base_oid, lr.base_ref_name,
                lr.fetched_at,
                f.refs_deleted_at,
                {new_replies},
                {drafts}, {needing_triage},
                d.review_status, d.author_name
           FROM followed_pull_requests f
           JOIN repositories rp ON rp.id = f.repository_id
           JOIN pull_request_details d ON d.followed_pr_id = f.id
           JOIN pull_request_revisions r
             ON r.followed_pr_id = f.id AND r.number = f.pinned_revision
           JOIN pull_request_revisions lr
             ON lr.followed_pr_id = f.id
            AND lr.number = (SELECT MAX(number) FROM pull_request_revisions
                              WHERE followed_pr_id = f.id)
          WHERE ?1 IS NULL OR (f.repository_id = ?1 AND f.number = ?2)
          ORDER BY rp.owner, rp.name, f.number",
        new_replies = crate::threads::NEW_REPLIES_SQL,
        drafts = crate::drafts::DRAFT_COUNT_SQL,
        needing_triage = crate::drafts::NEEDS_TRIAGE_COUNT_SQL,
    ))?;
    let rows = stmt.query_map(params![repository_id, number], followed_pr)?;
    rows.map(|row| Ok(row?)).collect()
}

fn followed_pr(row: &Row<'_>) -> rusqlite::Result<FollowedPr> {
    let author_login: Option<String> = row.get(7)?;
    let labels: String = row.get(16)?;
    let state: String = row.get(9)?;
    let pinned_number: u32 = row.get(21)?;
    let latest_revision: u32 = row.get(27)?;
    let state = match state.as_str() {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ => PrState::Open,
    };
    let drafts: u32 = row.get(35)?;
    Ok(FollowedPr {
        repository_id: RepositoryId(row.get(0)?),
        number: row.get::<_, i64>(1)? as u64,
        followed_at: row.get(2)?,
        last_synced_at: row.get(3)?,
        title: row.get(4)?,
        body: row.get(5)?,
        url: row.get(6)?,
        author: author_login
            .map(|login| -> rusqlite::Result<PrAuthor> {
                Ok(PrAuthor {
                    login,
                    is_bot: row.get(8)?,
                    name: row.get(38)?,
                })
            })
            .transpose()?,
        state,
        is_draft: row.get(10)?,
        base_ref_name: row.get(11)?,
        head_ref_name: row.get(12)?,
        is_cross_repository: row.get(13)?,
        head_repository: row.get(14)?,
        head_repository_url: row.get(15)?,
        labels: serde_json::from_str(&labels).unwrap_or_default(),
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
        merged_at: row.get(19)?,
        closed_at: row.get(20)?,
        pinned_revision: RevisionInfo {
            number: pinned_number,
            head_oid: row.get(22)?,
            base_oid: row.get(23)?,
            merge_base_oid: row.get(24)?,
            base_ref_name: row.get(25)?,
            fetched_at: row.get(26)?,
        },
        latest_revision,
        latest: RevisionInfo {
            number: latest_revision,
            head_oid: row.get(28)?,
            base_oid: row.get(29)?,
            merge_base_oid: row.get(30)?,
            base_ref_name: row.get(31)?,
            fetched_at: row.get(32)?,
        },
        has_new_revision: latest_revision > pinned_number,
        refs_deleted_at: row.get(33)?,
        new_replies: row.get(34)?,
        drafts,
        drafts_needing_triage: row.get(36)?,
        unpublished_drafts_warning: state != PrState::Open && drafts > 0,
        review_status: review_status_of(row.get(37)?),
    })
}
