//! The PR conversation (spec: user stories 67–69; catalog operations R6, R8, R9).
//!
//! The panel shows the PR description (cached R6 details), review summaries (R8) and top-level
//! comments (R9) in time order. R8 and R9 are fetched when a PR is followed and when a sync finds
//! the PR changed, and cached in SQLite, so the conversation reads offline.
//!
//! In the item list: pending reviews (the viewer's own drafts on GitHub) are left out, and so
//! are COMMENTED reviews with an empty body, which only carry inline threads. Approvals, change
//! requests and dismissals stay even when their body is empty, since their state is the point.
//! Bots are flagged by GitHub (`__typename == "Bot"`); recognising CodeRabbit's walkthrough is
//! the UI's job.

mod store;

pub(crate) use store::Fetched;

use serde::Serialize;

use crate::Core;
use crate::error::{CoreError, Result};
use crate::github::github_failure;
use crate::registry::RepositoryId;
use reviewer_github::PrRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Description,
    Review,
    Comment,
}

/// One entry of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationItem {
    pub kind: ItemKind,
    pub id: String,
    /// `None` for a deleted account.
    pub author: Option<String>,
    pub is_bot: bool,
    /// Reviews only: `COMMENTED`, `APPROVED`, `CHANGES_REQUESTED` or `DISMISSED`.
    pub state: Option<String>,
    /// GitHub-flavoured markdown (with embedded HTML, as bots write it).
    pub body: String,
    /// Created time (description, comments) or submitted time (reviews), RFC 3339 UTC.
    pub at: String,
    pub url: String,
    /// Reactions people left (none on the description).
    pub reactions: Vec<crate::reactions::Reaction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    /// Oldest first; the description comes first.
    pub items: Vec<ConversationItem>,
    /// When R8 and R9 were last fetched from GitHub; `None` if never.
    pub fetched_at: Option<String>,
}

impl Core {
    /// The conversation of a followed PR, from this machine only (works offline).
    pub fn conversation(&self, repository_id: RepositoryId, number: u64) -> Result<Conversation> {
        let (mut items, fetched_at) = self
            .store
            .with(|conn| store::load(conn, repository_id, number))?
            .ok_or(CoreError::NotFollowed {
                repository_id,
                number,
            })?;
        items.retain(|item| {
            item.kind != ItemKind::Review
                || match item.state.as_deref() {
                    Some("PENDING") => false,
                    Some("COMMENTED") => !item.body.trim().is_empty(),
                    _ => true,
                }
        });
        // Your reactions waiting in the outbox show as if sent, marked pending (story 209).
        let queued = self.queued_reactions(repository_id, number)?;
        for item in &mut items {
            if let Some(queued) = queued.get(&item.id) {
                crate::reactions::with_queued(&mut item.reactions, queued);
            }
        }
        // The description is the oldest thing by construction, but keep it first regardless.
        items.sort_by(|a, b| {
            (a.kind != ItemKind::Description, &a.at, &a.id).cmp(&(
                b.kind != ItemKind::Description,
                &b.at,
                &b.id,
            ))
        });
        Ok(Conversation { items, fetched_at })
    }

    /// Fetches R8 and R9 for a PR.
    pub(crate) fn fetch_conversation(&self, pr: &PrRef) -> Result<Fetched> {
        let context = format!("load the conversation of PR #{}", pr.number);
        let reviews = self
            .github
            .reviews(pr)
            .map_err(|error| github_failure(&context, &error))?;
        let comments = self
            .github
            .conversation_comments(pr)
            .map_err(|error| github_failure(&context, &error))?;
        Ok(Fetched { reviews, comments })
    }

    /// Stores a fetched conversation for a followed PR (nothing if it was unfollowed meanwhile).
    pub(crate) fn save_conversation(
        &self,
        repository_id: RepositoryId,
        number: u64,
        fetched: &Fetched,
        now: &str,
    ) -> Result<()> {
        self.store.with(
            |conn| match store::followed_pr_id(conn, repository_id, number)? {
                Some(id) => store::save(conn, id, fetched, now),
                None => Ok(()),
            },
        )
    }
}
