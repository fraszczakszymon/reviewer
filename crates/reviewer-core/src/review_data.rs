//! Clearing your review of a PR (spec: user story 193): what Reviewer recorded while you reviewed
//! it, never the PR itself.
//!
//! [`Core::review_data`] counts it and [`Core::clear_review_data`] deletes it, in one transaction:
//!
//! - the blocks marked viewed in the PR (`applied_blocks` recorded there). They're the
//!   repository's, so a PR that shares a block (a stack's bottom PR collecting its upper PRs) no
//!   longer finds it viewed through this one;
//! - the PR's local overrides (inherited blocks marked unviewed here) and reopened blocks;
//! - its unpublished drafts (and the summary of their last re-anchoring) and its outbox items
//!   (queued replies, resolve actions and comments).
//!
//! What stays: following it (refs, revisions, the pinned revision), what came from GitHub
//! (details, conversation, review threads), a pending review adopted from github.com (its
//! imported comments that were cleared aren't imported again), and LLM runs, whose usage is
//! history. Works for a PR that isn't followed: what it has left is the blocks viewed in it.

use rusqlite::{Connection, params};
use serde::Serialize;

use crate::Core;
use crate::error::Result;
use crate::registry::RepositoryId;

/// What Reviewer recorded while you reviewed a PR, by kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewData {
    /// Blocks marked viewed in the PR.
    pub viewed: u32,
    /// Blocks viewed through another PR, marked unviewed in this one.
    pub unviewed: u32,
    /// Blocks that reopened when the review moved to another revision.
    pub reopened: u32,
    /// Unpublished drafts.
    pub drafts: u32,
    /// Queued replies, resolve actions and comments.
    pub outbox: u32,
}

impl ReviewData {
    pub fn is_empty(&self) -> bool {
        *self == ReviewData::default()
    }
}

impl Core {
    /// What Reviewer recorded while you reviewed PR `number` (followed or not). See the module
    /// docs.
    pub fn review_data(&self, repository_id: RepositoryId, number: u64) -> Result<ReviewData> {
        self.store.with(|conn| count(conn, repository_id, number))
    }

    /// Deletes what Reviewer recorded while you reviewed PR `number`, and returns what it was.
    /// The PR stays followed (when it is). See the module docs.
    pub fn clear_review_data(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<ReviewData> {
        // Not while a review (or "Send now") of it is going out with its drafts and outbox.
        let _publishing = self
            .publish_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.store.with(|conn| {
            let tx = conn.transaction()?;
            let cleared = count(&tx, repository_id, number)?;
            let pr = params![repository_id.0, number as i64];
            for table in ["applied_blocks", "applied_overrides", "reopened_blocks"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE repository_id = ?1 AND pr_number = ?2"),
                    pr,
                )?;
            }
            for table in ["drafts", "draft_reanchorings", "outbox_items"] {
                tx.execute(
                    &format!(
                        "DELETE FROM {table} WHERE followed_pr_id IN
                           (SELECT id FROM followed_pull_requests
                             WHERE repository_id = ?1 AND number = ?2)"
                    ),
                    pr,
                )?;
            }
            tx.commit()?;
            Ok(cleared)
        })
    }
}

fn count(conn: &Connection, repository_id: RepositoryId, number: u64) -> Result<ReviewData> {
    let pr = params![repository_id.0, number as i64];
    let by_pr = |table: &str| -> Result<u32> {
        Ok(conn.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE repository_id = ?1 AND pr_number = ?2"),
            pr,
            |row| row.get(0),
        )?)
    };
    let by_followed = |table: &str| -> Result<u32> {
        Ok(conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM {table} x
                   JOIN followed_pull_requests f ON f.id = x.followed_pr_id
                  WHERE f.repository_id = ?1 AND f.number = ?2"
            ),
            pr,
            |row| row.get(0),
        )?)
    };
    Ok(ReviewData {
        viewed: by_pr("applied_blocks")?,
        unviewed: by_pr("applied_overrides")?,
        reopened: by_pr("reopened_blocks")?,
        drafts: by_followed("drafts")?,
        outbox: by_followed("outbox_items")?,
    })
}
