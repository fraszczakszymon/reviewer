//! The GitHub audit log (spec: user story 80; Implementation Decisions › GitHub client; ticket
//! 17): every write the GitHub client attempts (W1–W8) is recorded on this machine, with the
//! time, the catalog operation, the PR, a short summary of what was sent and what GitHub
//! answered. Settings › GitHub access shows the recent entries ([`Core::audit_log`]).
//!
//! Recording happens in the GitHub client's write observer ([`reviewer_github::WriteObserver`]),
//! so no write can skip it: [`Core::open`] installs it on the `gh` client it builds, and a caller
//! that injects its own client (tests, with `FakeGitHub`) installs [`Core::audit_observer`] on it.
//!
//! **Which PR.** A write request doesn't always name its PR (W2, W4 and W5 only carry the review
//! id), so the code making writes wraps them in [`scope`]: entries recorded on that thread while
//! the scope lives name its PR. Both clients call the observer synchronously, on the thread that
//! made the write. Outside a scope, a write on a review this app started is attributed through
//! the W1 entry that created the review; otherwise the PR is left blank.
//!
//! A failure to record never fails the write itself: the write already happened on GitHub.

use std::cell::RefCell;
use std::sync::Arc;

use reviewer_github::{OperationId, ThreadAnchor, WriteObserver, WriteOutcome, WriteRequest};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Core;
use crate::error::Result;
use crate::storage::Store;

/// How much of a body the summary keeps.
const BODY_CHARS: usize = 80;

/// One write the app attempted on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: i64,
    /// When it was sent (UTC, RFC 3339).
    pub at: String,
    /// The catalog operation, `W1`…`W8`.
    pub operation: String,
    /// `owner/name`, when known.
    pub repository: Option<String>,
    pub number: Option<u64>,
    /// What was sent, in short: the target and the first ~80 characters of any text.
    pub summary: String,
    pub succeeded: bool,
    /// The node id GitHub created or changed, or why it failed.
    pub result: String,
}

impl Core {
    /// The most recent writes to GitHub, newest first (at most `limit`).
    pub fn audit_log(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        self.store.with(|conn| load(conn, limit))
    }

    /// The observer that records writes in the audit log. [`Core::open`] installs it on the `gh`
    /// client; install it on an injected client (`FakeGitHub::set_write_observer`) too.
    pub fn audit_observer(&self) -> Arc<dyn WriteObserver> {
        Arc::new(AuditRecorder {
            store: Arc::clone(&self.store),
        })
    }
}

/// The write observer behind the audit log.
pub(crate) struct AuditRecorder {
    pub(crate) store: Arc<Store>,
}

impl WriteObserver for AuditRecorder {
    fn on_write(&self, request: &WriteRequest, outcome: WriteOutcome<'_>) {
        let scoped = SCOPE.with(|scope| scope.borrow().clone());
        let operation = operation_name(request.operation());
        let summary = summarize(request);
        let (succeeded, result) = match outcome {
            Ok(id) => (true, id.to_owned()),
            Err(error) => (false, error.to_string()),
        };
        // Recording must never fail the write, which already happened.
        let _ = self.store.with(|conn| {
            let pr = match scoped {
                Some(pr) => Some(pr),
                None => review_of(request)
                    .map(|review| pr_of_review(conn, review))
                    .transpose()?
                    .flatten(),
            };
            conn.execute(
                "INSERT INTO github_audit_log
                     (operation, repository, number, summary, succeeded, result)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    operation,
                    pr.as_ref().map(|(repository, _)| repository.as_str()),
                    pr.as_ref().map(|(_, number)| *number as i64),
                    summary,
                    succeeded,
                    result
                ],
            )?;
            Ok(())
        });
    }
}

thread_local! {
    /// The PR that writes made on this thread are about (`owner/name`, number).
    static SCOPE: RefCell<Option<(String, u64)>> = const { RefCell::new(None) };
}

/// While the returned guard lives, writes made on this thread are recorded against PR `number`
/// of `repository` (`owner/name`).
pub(crate) fn scope(repository: &str, number: u64) -> AuditScope {
    let previous = SCOPE.with(|scope| scope.replace(Some((repository.to_owned(), number))));
    AuditScope { previous }
}

/// Restores the enclosing scope when dropped.
pub(crate) struct AuditScope {
    previous: Option<(String, u64)>,
}

impl Drop for AuditScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SCOPE.with(|scope| *scope.borrow_mut() = previous);
    }
}

/// Whether review `review_id` was started by this app (a successful W1 recorded it).
pub(crate) fn started_here(conn: &Connection, review_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM github_audit_log
              WHERE operation = 'W1' AND succeeded = 1 AND result = ?1
              LIMIT 1",
            [review_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The PR of a review this app started, from the W1 entry that created it.
fn pr_of_review(conn: &Connection, review_id: &str) -> Result<Option<(String, u64)>> {
    Ok(conn
        .query_row(
            "SELECT repository, number FROM github_audit_log
              WHERE operation = 'W1' AND succeeded = 1 AND result = ?1
                AND repository IS NOT NULL AND number IS NOT NULL
              ORDER BY id DESC
              LIMIT 1",
            [review_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64)),
        )
        .optional()?)
}

fn load(conn: &Connection, limit: usize) -> Result<Vec<AuditEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, at, operation, repository, number, summary, succeeded, result
           FROM github_audit_log
          ORDER BY id DESC
          LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit.min(i64::MAX as usize) as i64], |row| {
        Ok(AuditEntry {
            id: row.get(0)?,
            at: row.get(1)?,
            operation: row.get(2)?,
            repository: row.get(3)?,
            number: row.get::<_, Option<i64>>(4)?.map(|n| n as u64),
            summary: row.get(5)?,
            succeeded: row.get(6)?,
            result: row.get(7)?,
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}

fn operation_name(operation: OperationId) -> String {
    format!("{operation:?}")
}

/// The review a write belongs to, for writes that don't name their PR.
fn review_of(request: &WriteRequest) -> Option<&str> {
    match request {
        WriteRequest::AddReviewThread(i) => Some(&i.review_id),
        WriteRequest::AddReviewReply(i) => Some(&i.review_id),
        WriteRequest::SubmitReview(i) => Some(&i.review_id),
        WriteRequest::DeleteReview(i) => Some(&i.review_id),
        _ => None,
    }
}

/// What a write sends, in one line: its target and the start of any text.
pub(crate) fn summarize(request: &WriteRequest) -> String {
    match request {
        WriteRequest::StartReview(i) => {
            format!("start a pending review at {}", short(&i.commit_oid))
        }
        WriteRequest::AddReviewThread(i) => {
            let at = match i.anchor.normalized() {
                ThreadAnchor::File => format!("file thread on {}", i.path),
                ThreadAnchor::Line { line, side, start } => {
                    let lines = match start {
                        Some(start) if start.side != side => {
                            format!(
                                "{} {}–{} {}",
                                side_name(start.side),
                                start.line,
                                side_name(side),
                                line
                            )
                        }
                        Some(start) => format!("{}–{} {}", start.line, line, side_name(side)),
                        None => format!("{line} {}", side_name(side)),
                    };
                    format!("line thread on {}:{lines}", i.path)
                }
            };
            format!("{at}: {}", excerpt(&i.body))
        }
        WriteRequest::AddReviewReply(i) => {
            format!(
                "reply in the review on thread {}: {}",
                i.thread_id,
                excerpt(&i.body)
            )
        }
        WriteRequest::SubmitReview(i) => {
            let event = match i.event {
                reviewer_github::ReviewEvent::Comment => "Comment",
                reviewer_github::ReviewEvent::Approve => "Approve",
                reviewer_github::ReviewEvent::RequestChanges => "Request changes",
            };
            if i.body.trim().is_empty() {
                format!("submit review {} as {event}", i.review_id)
            } else {
                format!(
                    "submit review {} as {event}: {}",
                    i.review_id,
                    excerpt(&i.body)
                )
            }
        }
        WriteRequest::DeleteReview(i) => format!("delete pending review {}", i.review_id),
        WriteRequest::ReplyNow(i) => {
            format!("reply now on thread {}: {}", i.thread_id, excerpt(&i.body))
        }
        WriteRequest::SetThreadResolved(i) => format!(
            "{} thread {}",
            if i.resolved { "resolve" } else { "unresolve" },
            i.thread_id
        ),
        WriteRequest::AddPrComment(i) => format!("PR comment: {}", excerpt(&i.body)),
        WriteRequest::SetAssigned(i) => format!(
            "{} {}",
            if i.assigned { "assign" } else { "unassign" },
            if i.login.is_empty() {
                &i.user_id
            } else {
                &i.login
            }
        ),
        WriteRequest::SetReaction(i) => format!(
            "{} {} on {}",
            if i.reacted { "react" } else { "take back" },
            reaction_name(i.content),
            i.subject_id
        ),
        WriteRequest::UploadAttachment(i) => format!(
            "upload {} ({}, {} KB) for a comment",
            i.name,
            i.content_type,
            i.bytes.div_ceil(1024)
        ),
    }
}

fn side_name(side: reviewer_github::DiffSide) -> &'static str {
    match side {
        reviewer_github::DiffSide::Left => "LEFT",
        reviewer_github::DiffSide::Right => "RIGHT",
    }
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// The first [`BODY_CHARS`] characters of `text`, on one line.
fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(BODY_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// A reaction as the audit log names it.
fn reaction_name(content: reviewer_github::ReactionContent) -> &'static str {
    use reviewer_github::ReactionContent::*;
    match content {
        ThumbsUp => "👍",
        ThumbsDown => "👎",
        Laugh => "😄",
        Hooray => "🎉",
        Confused => "😕",
        Heart => "❤️",
        Rocket => "🚀",
        Eyes => "👀",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_are_one_short_line() {
        assert_eq!(excerpt("Nice.\n\nVery  nice."), "Nice. Very nice.");
        let long = "a".repeat(200);
        let cut = excerpt(&long);
        assert_eq!(cut.chars().count(), BODY_CHARS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn scopes_nest_and_restore() {
        let current = || SCOPE.with(|scope| scope.borrow().clone());
        assert_eq!(current(), None);
        {
            let _outer = scope("acme/widgets", 1);
            {
                let _inner = scope("acme/widgets", 2);
                assert_eq!(current(), Some(("acme/widgets".into(), 2)));
            }
            assert_eq!(current(), Some(("acme/widgets".into(), 1)));
        }
        assert_eq!(current(), None);
    }
}
