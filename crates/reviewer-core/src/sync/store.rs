//! Sync's SQL over the followed-PR tables (`followed_pull_requests`, `pull_request_details`,
//! `pull_request_revisions`; see migrations 0004 and 0005).

use std::collections::HashMap;

use reviewer_git::Revision;
use reviewer_github::{PrRef, PrSnapshot, PullRequestDetails, RepoRef};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::follow::{insert_revision, save_details};
use crate::registry::RepositoryId;

/// A followed PR the sync polls: every one whose refs are still kept.
pub(super) struct Target {
    pub followed_pr_id: i64,
    pub repository_id: RepositoryId,
    pub owner: String,
    pub name: String,
    pub number: u64,
    pub seen: Seen,
    /// The stored details hold the review status (PRs synced before it was read don't).
    pub review_status_known: bool,
}

impl Target {
    pub fn pr_ref(&self) -> PrRef {
        RepoRef::new(&self.owner, &self.name).pr(self.number)
    }
}

/// What Reviewer last stored about a PR, in the terms of an R5 poll.
pub(super) struct Seen {
    pub head_ref_oid: String,
    pub base_ref_oid: String,
    pub base_ref_name: String,
    /// `OPEN`, `CLOSED` or `MERGED`.
    pub state: String,
    pub updated_at: String,
}

impl Seen {
    /// Whether the poll shows nothing new: same head, base, base branch, state and `updatedAt`.
    pub fn matches(&self, snapshot: &PrSnapshot) -> bool {
        !self.git_moved(snapshot)
            && self.state == state_text(snapshot.state)
            && self.updated_at == snapshot.updated_at
    }

    /// Whether the head, the base or the base branch moved, so there may be commits to fetch.
    pub fn git_moved(&self, snapshot: &PrSnapshot) -> bool {
        self.head_ref_oid != snapshot.head_ref_oid
            || self.base_ref_oid != snapshot.base_ref_oid
            || self.base_ref_name != snapshot.base_ref_name
    }
}

fn state_text(state: reviewer_github::PrState) -> &'static str {
    match state {
        reviewer_github::PrState::Open => "OPEN",
        reviewer_github::PrState::Closed => "CLOSED",
        reviewer_github::PrState::Merged => "MERGED",
    }
}

/// Every followed PR whose refs are still kept, by `owner/repo`, then number. PRs followed
/// before head and base were stored with the details compare against their latest revision.
pub(super) fn targets(conn: &Connection) -> Result<Vec<Target>> {
    let mut stmt = conn.prepare(
        "SELECT f.id, f.repository_id, rp.owner, rp.name, f.number,
                COALESCE(d.head_ref_oid, r.head_oid), COALESCE(d.base_ref_oid, r.base_oid),
                d.base_ref_name, d.state, d.updated_at, d.review_status IS NOT NULL
           FROM followed_pull_requests f
           JOIN repositories rp ON rp.id = f.repository_id
           JOIN pull_request_details d ON d.followed_pr_id = f.id
           JOIN pull_request_revisions r
             ON r.followed_pr_id = f.id
            AND r.number = (SELECT MAX(number) FROM pull_request_revisions
                             WHERE followed_pr_id = f.id)
          WHERE f.refs_deleted_at IS NULL
          ORDER BY rp.owner, rp.name, f.number",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Target {
            followed_pr_id: row.get(0)?,
            repository_id: RepositoryId(row.get(1)?),
            owner: row.get(2)?,
            name: row.get(3)?,
            number: row.get::<_, i64>(4)? as u64,
            seen: Seen {
                head_ref_oid: row.get(5)?,
                base_ref_oid: row.get(6)?,
                base_ref_name: row.get(7)?,
                state: row.get(8)?,
                updated_at: row.get(9)?,
            },
            review_status_known: row.get(10)?,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// The row id of a followed PR, if it is (still) followed.
pub(crate) fn followed_pr_id(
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

/// The newest recorded revision of a followed PR.
pub(super) struct Latest {
    pub number: u32,
    pub head_oid: String,
    pub merge_base_oid: String,
    pub base_ref_name: String,
}

impl Latest {
    /// Whether `fetched` (on `base_ref_name`) is a new revision. A base tip that moved without
    /// moving the merge-base leaves the PR's diff as it was, so it isn't one.
    pub fn differs(&self, fetched: &Revision, base_ref_name: &str) -> bool {
        self.head_oid != fetched.head.as_str()
            || self.merge_base_oid != fetched.merge_base.as_str()
            || self.base_ref_name != base_ref_name
    }
}

pub(super) fn latest_revision(conn: &Connection, followed_pr_id: i64) -> Result<Latest> {
    Ok(conn.query_row(
        "SELECT number, head_oid, merge_base_oid, base_ref_name
           FROM pull_request_revisions
          WHERE followed_pr_id = ?1
          ORDER BY number DESC
          LIMIT 1",
        [followed_pr_id],
        |row| {
            Ok(Latest {
                number: row.get(0)?,
                head_oid: row.get(1)?,
                merge_base_oid: row.get(2)?,
                base_ref_name: row.get(3)?,
            })
        },
    )?)
}

/// The head commit and base branch of each followed PR's newest revision in a repository, by
/// number: what the PR list compares GitHub's PRs against. PRs whose refs were deleted aren't
/// synced any more, so they're left out.
pub(crate) fn latest_heads(
    conn: &Connection,
    repository_id: RepositoryId,
) -> Result<HashMap<u64, (String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT f.number, r.head_oid, r.base_ref_name
           FROM followed_pull_requests f
           JOIN pull_request_revisions r ON r.followed_pr_id = f.id
          WHERE f.repository_id = ?1
            AND f.refs_deleted_at IS NULL
            AND r.number = (SELECT MAX(number) FROM pull_request_revisions
                             WHERE followed_pr_id = f.id)",
    )?;
    let rows = stmt.query_map([repository_id.0], |row| {
        Ok((
            row.get::<_, i64>(0)? as u64,
            (row.get::<_, String>(1)?, row.get::<_, String>(2)?),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A revision a sync recorded under `refs/reviewer/pr/<N>/rev/<number>`.
pub(super) struct NewRevision<'a> {
    pub number: u32,
    pub revision: &'a Revision,
    pub base_ref_name: &'a str,
}

/// Stores what a sync found for one PR, all or nothing: the new revision (if any), the fresh
/// details (R6, with the head and base the next poll compares against) and the sync time.
pub(super) fn record(
    conn: &mut Connection,
    followed_pr_id: i64,
    details: &PullRequestDetails,
    revision: Option<NewRevision<'_>>,
    now: &str,
) -> Result<()> {
    let tx = conn.transaction()?;
    if let Some(new) = revision {
        insert_revision(
            &tx,
            followed_pr_id,
            new.number,
            new.revision,
            new.base_ref_name,
        )?;
        tx.execute(
            "UPDATE pull_request_revisions SET fetched_at = ?3
              WHERE followed_pr_id = ?1 AND number = ?2",
            params![followed_pr_id, new.number, now],
        )?;
    }
    save_details(&tx, followed_pr_id, details)?;
    tx.execute(
        "UPDATE pull_request_details SET fetched_at = ?2 WHERE followed_pr_id = ?1",
        params![followed_pr_id, now],
    )?;
    tx.execute(
        "UPDATE followed_pull_requests SET last_synced_at = ?2 WHERE id = ?1",
        params![followed_pr_id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// Records that these PRs were checked and nothing changed.
pub(super) fn mark_synced(conn: &mut Connection, followed_pr_ids: &[i64], now: &str) -> Result<()> {
    let tx = conn.transaction()?;
    for id in followed_pr_ids {
        tx.execute(
            "UPDATE followed_pull_requests SET last_synced_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// A merged or closed PR due for cleanup: unfollowing it, or deleting its refs.
pub(super) struct Expired {
    pub followed_pr_id: i64,
    pub repository_id: RepositoryId,
    pub number: u64,
}

/// Followed PRs that were merged or closed at least `days` days before `now` and still have
/// their refs. GitHub's `closedAt` (also set on merge) says when; the time the closed state was
/// stored stands in if GitHub didn't send one.
pub(super) fn expired(conn: &Connection, now: &str, days: u32) -> Result<Vec<Expired>> {
    let mut stmt = conn.prepare(
        "SELECT f.id, f.repository_id, f.number
           FROM followed_pull_requests f
           JOIN pull_request_details d ON d.followed_pr_id = f.id
          WHERE f.refs_deleted_at IS NULL
            AND d.state IN ('MERGED', 'CLOSED')
            AND julianday(?1) - julianday(COALESCE(d.closed_at, d.merged_at, d.fetched_at)) >= ?2
          ORDER BY f.repository_id, f.number",
    )?;
    let rows = stmt.query_map(params![now, days], |row| {
        Ok(Expired {
            followed_pr_id: row.get(0)?,
            repository_id: RepositoryId(row.get(1)?),
            number: row.get::<_, i64>(2)? as u64,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// Followed PRs that were merged or closed at least `hours` hours before `now` and hold no
/// unfinished work: no unpublished drafts, nothing waiting in the outbox. When they closed is read
/// as [`expired`] reads it.
pub(super) fn finished(conn: &Connection, now: &str, hours: u32) -> Result<Vec<Expired>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT f.id, f.repository_id, f.number
           FROM followed_pull_requests f
           JOIN pull_request_details d ON d.followed_pr_id = f.id
          WHERE d.state IN ('MERGED', 'CLOSED')
            AND (julianday(?1) - julianday(COALESCE(d.closed_at, d.merged_at, d.fetched_at))) * 24
                >= ?2
            AND {NO_UNFINISHED_WORK}
          ORDER BY f.repository_id, f.number"
    ))?;
    let rows = stmt.query_map(params![now, hours], |row| {
        Ok(Expired {
            followed_pr_id: row.get(0)?,
            repository_id: RepositoryId(row.get(1)?),
            number: row.get::<_, i64>(2)? as u64,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

/// Deletes a finished PR's rows (everything stored about it goes with them), unless a draft or an
/// outbox item arrived since [`finished`] picked it. Whether it was deleted.
pub(super) fn delete_finished(conn: &Connection, followed_pr_id: i64) -> Result<bool> {
    let deleted = conn.execute(
        &format!(
            "DELETE FROM followed_pull_requests AS f WHERE f.id = ?1 AND {NO_UNFINISHED_WORK}"
        ),
        params![followed_pr_id],
    )?;
    Ok(deleted > 0)
}

/// `f` (a followed PR) has no unpublished drafts and nothing waiting in the outbox.
const NO_UNFINISHED_WORK: &str = "NOT EXISTS (SELECT 1 FROM drafts x WHERE x.followed_pr_id = f.id)
            AND NOT EXISTS (SELECT 1 FROM outbox_items o WHERE o.followed_pr_id = f.id)";

pub(super) fn mark_refs_deleted(conn: &Connection, followed_pr_id: i64, now: &str) -> Result<()> {
    conn.execute(
        "UPDATE followed_pull_requests SET refs_deleted_at = ?2 WHERE id = ?1",
        params![followed_pr_id, now],
    )?;
    Ok(())
}

/// The most recent time any followed PR was synced (or followed).
pub(super) fn last_synced_at(conn: &Connection) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT MAX(last_synced_at) FROM followed_pull_requests",
        [],
        |row| row.get(0),
    )?)
}
