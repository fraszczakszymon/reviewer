//! Clearing your review of a PR (spec: user stories 193, 206): what Reviewer recorded while you
//! reviewed it, never the PR itself. Afterwards the PR reads as not reviewed at all.
//!
//! [`Core::review_data`] counts it and [`Core::clear_review_data`] clears it, in one transaction:
//!
//! - the blocks marked viewed in the PR (`applied_blocks` recorded there). They're the
//!   repository's, so a PR that shares a block (a stack's bottom PR collecting its upper PRs) no
//!   longer finds it viewed through this one;
//! - the blocks of a followed PR's pinned revision that show as viewed only through another PR
//!   (a stack's upper PRs merged into this one, the same change in an earlier PR): each gets a
//!   local override, so it reads unviewed here while that PR keeps it (story 206). Overrides
//!   already there stay: they are part of "not viewed here";
//! - its reopened blocks;
//! - its unpublished drafts (and the summary of their last re-anchoring) and its outbox items
//!   (queued replies, resolve actions and comments).
//!
//! What stays: following it (refs, revisions, the pinned revision), what came from GitHub
//! (details, conversation, review threads), a pending review adopted from github.com (its
//! imported comments that were cleared aren't imported again), and LLM runs, whose usage is
//! history. Works for a PR that isn't followed: what it has left is the blocks viewed in it.

use std::sync::Arc;

use reviewer_git as git;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::Core;
use crate::error::Result;
use crate::registry::RepositoryId;
use crate::review_state::{add_overrides, viewed_through_other_prs};

/// What Reviewer recorded while you reviewed a PR, by kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewData {
    /// Blocks marked viewed in the PR.
    pub viewed: u32,
    /// Blocks of a followed PR's pinned revision that show as viewed only through another PR.
    pub inherited: u32,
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
        let diff = self.pinned_diff(repository_id, number);
        self.store.with(|conn| {
            let mut data = count(conn, repository_id, number)?;
            if let Some(diff) = &diff {
                data.inherited =
                    viewed_through_other_prs(conn, repository_id, number, diff)?.len() as u32;
            }
            Ok(data)
        })
    }

    /// Clears what Reviewer recorded while you reviewed PR `number`, and returns what it was.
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
        let diff = self.pinned_diff(repository_id, number);
        self.store.with(|conn| {
            let tx = conn.transaction()?;
            let mut cleared = count(&tx, repository_id, number)?;
            if let Some(diff) = &diff {
                cleared.inherited =
                    viewed_through_other_prs(&tx, repository_id, number, diff)?.len() as u32;
            }
            let pr = params![repository_id.0, number as i64];
            for table in ["applied_blocks", "reopened_blocks"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE repository_id = ?1 AND pr_number = ?2"),
                    pr,
                )?;
            }
            // With this PR's own records gone, whatever still shows as viewed comes from other
            // PRs (including blocks both had viewed): unviewed here only.
            if let Some(diff) = &diff {
                let shown = viewed_through_other_prs(&tx, repository_id, number, diff)?;
                let ids: Vec<&git::BlockId> = shown.iter().collect();
                add_overrides(&tx, repository_id, number, &ids)?;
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

    /// The diff of a followed PR's pinned revision, or `None` for a PR that isn't followed or
    /// whose commits are gone (a merged PR held by its drafts): then nothing shows as viewed
    /// through other PRs, and clearing deals with its own records only.
    fn pinned_diff(&self, repository_id: RepositoryId, number: u64) -> Option<Arc<git::Diff>> {
        let revision = self.pinned_revision(repository_id, number).ok()?;
        self.revision_diff(repository_id, &revision).ok()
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
        inherited: 0,
        reopened: by_pr("reopened_blocks")?,
        drafts: by_followed("drafts")?,
        outbox: by_followed("outbox_items")?,
    })
}
