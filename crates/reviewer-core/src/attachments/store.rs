//! The attachment cache's index (`attachments`, migration 0025), and reading the cached bodies
//! that link attachments.

use std::collections::HashMap;

use reviewer_github::{AttachmentKind, ReviewThread};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Stored,
    TooLarge,
    Failed,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Stored => "stored",
            Status::TooLarge => "too_large",
            Status::Failed => "failed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "stored" => Some(Status::Stored),
            "too_large" => Some(Status::TooLarge),
            "failed" => Some(Status::Failed),
            _ => None,
        }
    }
}

fn kind_text(kind: AttachmentKind) -> &'static str {
    match kind {
        AttachmentKind::Image => "image",
        AttachmentKind::Video => "video",
    }
}

fn parse_kind(text: Option<String>) -> Option<AttachmentKind> {
    match text.as_deref() {
        Some("image") => Some(AttachmentKind::Image),
        Some("video") => Some(AttachmentKind::Video),
        _ => None,
    }
}

/// One row of `attachments`.
pub(super) struct Row {
    pub key: String,
    pub status: Status,
    pub kind: Option<AttachmentKind>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub bytes: Option<u64>,
    pub fetched_at: String,
}

/// What's recorded about `keys`, by key. Keys never seen are left out.
pub(super) fn rows(conn: &Connection, keys: &[String]) -> Result<HashMap<String, Row>> {
    let mut stmt = conn.prepare_cached(
        "SELECT key, status, kind, file_name, content_type, bytes, fetched_at
           FROM attachments WHERE key = ?1",
    )?;
    let mut found = HashMap::new();
    for key in keys {
        let row = stmt
            .query_row([key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .optional()?;
        let Some((key, status, kind, file_name, content_type, bytes, fetched_at)) = row else {
            continue;
        };
        // A status this version doesn't know (a newer app wrote it) reads as never seen.
        let Some(status) = Status::parse(&status) else {
            continue;
        };
        found.insert(
            key.clone(),
            Row {
                key,
                status,
                kind: parse_kind(kind),
                file_name,
                content_type,
                bytes: bytes.and_then(|b| u64::try_from(b).ok()),
                fetched_at,
            },
        );
    }
    Ok(found)
}

/// Records the outcome for `key`, replacing what was recorded before.
pub(super) fn save(conn: &Connection, row: &Row) -> Result<()> {
    conn.execute(
        "INSERT INTO attachments (key, status, kind, file_name, content_type, bytes, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (key) DO UPDATE SET
             status = excluded.status,
             kind = COALESCE(excluded.kind, attachments.kind),
             file_name = excluded.file_name,
             content_type = excluded.content_type,
             bytes = excluded.bytes,
             fetched_at = excluded.fetched_at",
        params![
            row.key,
            row.status.as_str(),
            row.kind.map(kind_text),
            row.file_name,
            row.content_type,
            row.bytes.and_then(|b| i64::try_from(b).ok()),
            row.fetched_at,
        ],
    )?;
    Ok(())
}

/// An image or video put into a comment box, waiting on this Mac (`local_attachments`), with its
/// file as the cache indexes it.
pub(super) struct Local {
    pub name: String,
    pub uploaded_url: Option<String>,
    pub kind: Option<AttachmentKind>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
}

pub(super) fn save_local(
    conn: &Connection,
    key: &str,
    repository_id: i64,
    pr_number: u64,
    name: &str,
    now: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO local_attachments (key, repository_id, pr_number, name, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![key, repository_id, pr_number as i64, name, now],
    )?;
    Ok(())
}

/// What's recorded about the local attachments `keys`, by key. Keys never seen are left out.
pub(super) fn locals(conn: &Connection, keys: &[String]) -> Result<HashMap<String, Local>> {
    let mut stmt = conn.prepare_cached(
        "SELECT l.name, l.uploaded_url, a.kind, a.file_name, a.content_type
           FROM local_attachments l LEFT JOIN attachments a ON a.key = l.key
          WHERE l.key = ?1",
    )?;
    let mut found = HashMap::new();
    for key in keys {
        let local = stmt
            .query_row([key], |row| {
                Ok(Local {
                    name: row.get(0)?,
                    uploaded_url: row.get(1)?,
                    kind: parse_kind(row.get(2)?),
                    file_name: row.get(3)?,
                    content_type: row.get(4)?,
                })
            })
            .optional()?;
        if let Some(local) = local {
            found.insert(key.clone(), local);
        }
    }
    Ok(found)
}

pub(super) fn set_uploaded(conn: &Connection, key: &str, url: &str, now: &str) -> Result<()> {
    conn.execute(
        "UPDATE local_attachments SET uploaded_url = ?2, uploaded_at = ?3 WHERE key = ?1",
        params![key, url, now],
    )?;
    Ok(())
}

/// Every cached body of the followed PRs `followed_pr_ids`, with the node id GitHub knows it by:
/// the PR descriptions, reviews, conversation comments and review thread comments, in that
/// order.
pub(super) fn bodies(conn: &Connection, followed_pr_ids: &[i64]) -> Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for id in followed_pr_ids {
        for sql in [
            "SELECT node_id, body FROM pull_request_details WHERE followed_pr_id = ?1",
            "SELECT id, body FROM conversation_reviews WHERE followed_pr_id = ?1 ORDER BY at, id",
            "SELECT id, body FROM conversation_comments WHERE followed_pr_id = ?1 ORDER BY at, id",
        ] {
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            for row in rows {
                found.push(row?);
            }
        }
        let mut stmt = conn.prepare_cached(
            "SELECT thread FROM review_threads WHERE followed_pr_id = ?1 ORDER BY position",
        )?;
        let threads = stmt.query_map([id], |row| row.get::<_, String>(0))?;
        for thread in threads {
            // A thread this version can't read has nothing to offer here.
            let Ok(thread) = serde_json::from_str::<ReviewThread>(&thread?) else {
                continue;
            };
            found.extend(thread.comments.into_iter().map(|c| (c.id, c.body)));
        }
    }
    Ok(found)
}
