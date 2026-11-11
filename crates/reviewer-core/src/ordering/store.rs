//! SQL for `orderings`, `ordering_dismissals` and `ordering_followups`.

use std::collections::{BTreeMap, BTreeSet};

use reviewer_llm::{CallMeta, Ordering, OrderingSession, ValidationReport};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::FollowUpTarget;
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// An ordering run as stored: the validated result and everything needed to show it on a later
/// revision and to continue its conversation.
#[derive(Debug, Clone)]
pub(super) struct StoredOrdering {
    pub id: i64,
    pub head_oid: String,
    pub merge_base_oid: String,
    pub fingerprint: String,
    pub ordering: Ordering,
    pub report: ValidationReport,
    /// Node id → its block identities when it was sent.
    pub node_blocks: BTreeMap<String, Vec<String>>,
    pub session: OrderingSession,
    pub meta: CallMeta,
}

/// What a new ordering row holds.
pub(super) struct NewOrdering<'a> {
    pub head_oid: &'a str,
    pub merge_base_oid: &'a str,
    pub fingerprint: &'a str,
    pub ordering: &'a Ordering,
    pub report: &'a ValidationReport,
    pub node_blocks: &'a BTreeMap<String, Vec<String>>,
    pub session: &'a OrderingSession,
    pub meta: &'a CallMeta,
}

#[derive(Debug, Clone)]
pub(super) struct StoredFollowUp {
    pub id: i64,
    pub target: FollowUpTarget,
    pub question: String,
    pub answer: String,
    pub meta: CallMeta,
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn from_json<T: DeserializeOwned>(json: &str) -> Result<T> {
    serde_json::from_str(json).map_err(|_| CoreError::Ordering {
        message: "The saved ordering couldn't be read. Generate it again.".into(),
    })
}

pub(super) fn followed_pr_id(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<i64> {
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

/// Stores a run, replacing any earlier one for the same revision (and with it, its dismissals
/// and follow-ups). Returns the new row id.
pub(super) fn insert(
    conn: &mut Connection,
    repository_id: RepositoryId,
    number: u64,
    new: &NewOrdering<'_>,
) -> Result<i64> {
    let tx = conn.transaction()?;
    let pr = followed_pr_id(&tx, repository_id, number)?;
    tx.execute(
        "DELETE FROM orderings
         WHERE followed_pr_id = ?1 AND head_oid = ?2 AND merge_base_oid = ?3",
        params![pr, new.head_oid, new.merge_base_oid],
    )?;
    tx.execute(
        "INSERT INTO orderings (
            followed_pr_id, head_oid, merge_base_oid, fingerprint, ordering, report, node_blocks,
            session, meta, created_unix
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            pr,
            new.head_oid,
            new.merge_base_oid,
            new.fingerprint,
            to_json(new.ordering),
            to_json(new.report),
            to_json(new.node_blocks),
            to_json(new.session),
            to_json(new.meta),
            new.meta.created_unix,
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

/// The ordering to show on a revision: the one generated for it, else the most recent one of the
/// PR (shown as stale). `None` when the PR has none.
pub(super) fn find(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    head_oid: &str,
    merge_base_oid: &str,
) -> Result<Option<StoredOrdering>> {
    let pr = followed_pr_id(conn, repository_id, number)?;
    let exact: Option<i64> = conn
        .query_row(
            "SELECT id FROM orderings
             WHERE followed_pr_id = ?1 AND head_oid = ?2 AND merge_base_oid = ?3",
            params![pr, head_oid, merge_base_oid],
            |row| row.get(0),
        )
        .optional()?;
    let id = match exact {
        Some(id) => Some(id),
        None => conn
            .query_row(
                "SELECT id FROM orderings WHERE followed_pr_id = ?1
                 ORDER BY created_unix DESC, id DESC LIMIT 1",
                [pr],
                |row| row.get(0),
            )
            .optional()?,
    };
    id.map(|id| load(conn, id)).transpose()
}

/// One ordering by id, if it belongs to the PR.
pub(super) fn find_by_id(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    id: i64,
) -> Result<Option<StoredOrdering>> {
    let pr = followed_pr_id(conn, repository_id, number)?;
    let found: Option<i64> = conn
        .query_row(
            "SELECT id FROM orderings WHERE id = ?1 AND followed_pr_id = ?2",
            params![id, pr],
            |row| row.get(0),
        )
        .optional()?;
    found.map(|id| load(conn, id)).transpose()
}

fn load(conn: &Connection, id: i64) -> Result<StoredOrdering> {
    let row = conn.query_row(
        "SELECT head_oid, merge_base_oid, fingerprint, ordering, report, node_blocks, session,
                meta
         FROM orderings WHERE id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        },
    )?;
    let (head_oid, merge_base_oid, fingerprint, ordering, report, node_blocks, session, meta) = row;
    Ok(StoredOrdering {
        id,
        head_oid,
        merge_base_oid,
        fingerprint,
        ordering: from_json(&ordering)?,
        report: from_json(&report)?,
        node_blocks: from_json(&node_blocks)?,
        session: from_json(&session)?,
        meta: from_json(&meta)?,
    })
}

/// Keeps the session's cache-warm deadline current after a follow-up.
pub(super) fn update_session(conn: &Connection, id: i64, session: &OrderingSession) -> Result<()> {
    conn.execute(
        "UPDATE orderings SET session = ?2 WHERE id = ?1",
        params![id, to_json(session)],
    )?;
    Ok(())
}

pub(super) fn dismissed(conn: &Connection, ordering_id: i64) -> Result<BTreeSet<String>> {
    let mut stmt =
        conn.prepare("SELECT node_id FROM ordering_dismissals WHERE ordering_id = ?1")?;
    let rows = stmt.query_map([ordering_id], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn set_dismissed(
    conn: &Connection,
    ordering_id: i64,
    node_id: &str,
    dismissed: bool,
) -> Result<()> {
    if dismissed {
        conn.execute(
            "INSERT OR IGNORE INTO ordering_dismissals (ordering_id, node_id) VALUES (?1, ?2)",
            params![ordering_id, node_id],
        )?;
    } else {
        conn.execute(
            "DELETE FROM ordering_dismissals WHERE ordering_id = ?1 AND node_id = ?2",
            params![ordering_id, node_id],
        )?;
    }
    Ok(())
}

pub(super) fn insert_followup(
    conn: &Connection,
    ordering_id: i64,
    target: &FollowUpTarget,
    question: &str,
    answer: &str,
    meta: &CallMeta,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO ordering_followups (ordering_id, target, question, answer, meta, created_unix)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            ordering_id,
            to_json(target),
            question,
            answer,
            to_json(meta),
            meta.created_unix,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// An ordering's follow-ups, oldest first.
pub(super) fn followups(conn: &Connection, ordering_id: i64) -> Result<Vec<StoredFollowUp>> {
    let mut stmt = conn.prepare(
        "SELECT id, target, question, answer, meta FROM ordering_followups
         WHERE ordering_id = ?1 ORDER BY created_unix, id",
    )?;
    let rows = stmt.query_map([ordering_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, target, question, answer, meta) = row?;
        out.push(StoredFollowUp {
            id,
            target: from_json(&target)?,
            question,
            answer,
            meta: from_json(&meta)?,
        });
    }
    Ok(out)
}

pub(super) fn delete_followup(conn: &Connection, ordering_id: i64, id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM ordering_followups WHERE id = ?1 AND ordering_id = ?2",
        params![id, ordering_id],
    )?;
    Ok(())
}
