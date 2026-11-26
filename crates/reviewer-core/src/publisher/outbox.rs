//! The outbox in a publish (ticket 18; see [`crate::outbox`]).
//!
//! - Queued **replies** go inside the review with W3 (`pullRequestReviewId` set), after its new
//!   threads (W2) and before it's submitted (W4). A reply that fails is a step like any other:
//!   retried once (unless R10 shows it landed), then the review is rolled back (W5) and every
//!   draft and outbox item stays.
//! - Queued **resolve actions** (W7), **top-level comments** (W8) and **reactions** (W10) can't
//!   be part of a review: they go out once the review is submitted, or on their own when there's
//!   no review to submit (nothing but those queued, and no summary). A failure there can't take
//!   the review back, so the publish reports it as partial and those items stay queued.
//!
//! What was sent leaves the outbox; a reply whose action failed keeps only the action.

use std::collections::HashSet;

use reviewer_github::{AddReviewReply, PendingReview, ReactionContent, Reactions};
use serde::Serialize;

use super::{PublishProgress, Run, Staged};
use crate::outbox::{
    OutboxItem, OutboxItemId, OutboxKind, OutboxThread, Sender, Settled, ThreadAction,
};

/// What a publish sends from the outbox, in order.
pub(super) struct OutboxPlan {
    /// W3, inside the review.
    pub replies: Vec<OutboxItem>,
    /// W7 after the review: actions following replies and actions on their own, oldest first.
    pub resolutions: Vec<PreviewResolution>,
    /// W8 after the review.
    pub comments: Vec<OutboxItem>,
    /// W10 after the review.
    pub reactions: Vec<OutboxItem>,
    /// Every item this publish sends.
    pub items: Vec<OutboxItem>,
}

/// A queued resolve or unresolve, as a publish applies it (W7, after the review).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResolution {
    /// The outbox item: the reply it follows, or the action on its own.
    pub item_id: OutboxItemId,
    pub thread_id: String,
    pub action: ThreadAction,
    /// It follows a queued reply (the reply box's "Resolve thread").
    pub follows_reply: bool,
    /// The thread as last synced (`None` if the last sync didn't find it).
    pub thread: Option<OutboxThread>,
}

/// Sorts a PR's queued items into what each step of the publish sends.
pub(super) fn plan(items: Vec<OutboxItem>) -> OutboxPlan {
    let mut replies = Vec::new();
    let mut resolutions = Vec::new();
    let mut comments = Vec::new();
    let mut reactions = Vec::new();
    // Items come oldest first: a later action on the same thread wins, as it should.
    for item in &items {
        match item.kind {
            OutboxKind::Reply => replies.push(item.clone()),
            OutboxKind::Comment => comments.push(item.clone()),
            OutboxKind::Reaction => reactions.push(item.clone()),
            OutboxKind::ResolveAction => {}
        }
        if let (Some(thread_id), Some(action)) = (&item.thread_id, item.action) {
            resolutions.push(PreviewResolution {
                item_id: item.id,
                thread_id: thread_id.clone(),
                action,
                follows_reply: item.kind == OutboxKind::Reply,
                thread: item.thread.clone(),
            });
        }
    }
    OutboxPlan {
        replies,
        resolutions,
        comments,
        reactions,
        items,
    }
}

impl OutboxPlan {
    /// Anything to send after the review (or instead of one).
    pub fn after_review(&self) -> bool {
        !self.resolutions.is_empty() || !self.comments.is_empty() || !self.reactions.is_empty()
    }
}

impl Run<'_> {
    /// W3 for each queued reply, inside the pending review.
    pub(super) fn add_replies(
        &mut self,
        review_id: &str,
        replies: &[OutboxItem],
    ) -> Result<(), Staged> {
        let total = replies.len();
        for (index, reply) in replies.iter().enumerate() {
            (self.progress)(PublishProgress::Replying {
                index: index + 1,
                total,
            });
            let input = AddReviewReply {
                review_id: review_id.to_owned(),
                thread_id: reply.thread_id.clone().unwrap_or_default(),
                body: reply.body.clone().unwrap_or_default(),
            };
            let step = format!("posting reply {} of {total}", index + 1);
            let comment_id = self.add_reply(&input, &step)?;
            self.replies_posted.push(comment_id);
        }
        Ok(())
    }

    /// W3, retried once on a retryable failure unless R10 shows the first attempt landed.
    fn add_reply(&mut self, input: &AddReviewReply, step: &str) -> Result<String, Staged> {
        let error = match self.github.add_review_reply(input) {
            Ok(created) => return Ok(created.comment_id),
            Err(error) if error.is_retryable() => error,
            Err(error) => return Err(Staged::failed(step, error)),
        };
        match self.github.pending_review(self.pr) {
            Ok(Some(pending)) if pending.id == input.review_id => {
                if let Some(comment_id) = self.landed_reply(&pending, input) {
                    return Ok(comment_id);
                }
                self.github
                    .add_review_reply(input)
                    .map(|created| created.comment_id)
                    .map_err(|error| Staged::failed(step, error))
            }
            // The review is gone, or GitHub can't be asked: don't risk a duplicate.
            _ => Err(Staged::failed(step, error)),
        }
    }

    /// A reply of the pending review on the thread that reads like `input` and isn't one posted
    /// before: the first attempt landed and only its answer was lost.
    fn landed_reply(&self, pending: &PendingReview, input: &AddReviewReply) -> Option<String> {
        pending
            .replies()
            .find(|(thread, comment)| {
                thread.id == input.thread_id
                    && !self.replies_posted.contains(&comment.id)
                    && comment.body.trim() == input.body.trim()
            })
            .map(|(_, comment)| comment.id.clone())
    }
}

/// How the writes after the review went.
#[derive(Default)]
pub(super) struct AfterReview {
    /// Items whose W7 or W8 went through.
    pub done: HashSet<OutboxItemId>,
    /// The last comment posted, for linking to when there was no review.
    pub url: Option<String>,
    pub resolved: usize,
    pub commented: usize,
    /// The comments' reactions as each W10 left them, to cache.
    pub reacted: Vec<Reactions>,
    /// Why actions failed (one per failed W7).
    pub failed_resolutions: Vec<String>,
    /// Why comments failed (one per failed W8).
    pub failed_comments: Vec<String>,
    /// Why reactions failed (one per failed W10).
    pub failed_reactions: Vec<String>,
}

impl AfterReview {
    fn failed(&self) -> usize {
        self.failed_resolutions.len() + self.failed_comments.len() + self.failed_reactions.len()
    }
}

/// W7 for each queued action, then W8 for each queued comment (on the PR whose node id is
/// `pull_request_id`), then W10 for each queued reaction. Each is tried (and retried once) on its
/// own: one failing doesn't stop the rest.
pub(super) fn send_after_review(
    sender: &mut Sender<'_>,
    pull_request_id: &str,
    plan: &OutboxPlan,
    progress: &mut dyn FnMut(PublishProgress),
) -> AfterReview {
    let mut after = AfterReview::default();
    let total = plan.resolutions.len();
    for (index, resolution) in plan.resolutions.iter().enumerate() {
        progress(PublishProgress::Resolving {
            index: index + 1,
            total,
        });
        match sender.set_resolved(&resolution.thread_id, resolution.action.resolves()) {
            Ok(_) => {
                after.done.insert(resolution.item_id);
                after.resolved += 1;
            }
            Err(error) => after.failed_resolutions.push(error.to_string()),
        }
    }
    let total = plan.comments.len();
    for (index, comment) in plan.comments.iter().enumerate() {
        progress(PublishProgress::Commenting {
            index: index + 1,
            total,
        });
        let body = comment.body.as_deref().unwrap_or_default();
        match sender.comment(pull_request_id, body) {
            Ok(created) => {
                after.done.insert(comment.id);
                after.commented += 1;
                if created.url.is_some() {
                    after.url = created.url;
                }
            }
            Err(error) => after.failed_comments.push(error.to_string()),
        }
    }
    let total = plan.reactions.len();
    for (index, reaction) in plan.reactions.iter().enumerate() {
        progress(PublishProgress::Reacting {
            index: index + 1,
            total,
        });
        let subject_id = reaction.subject_id.as_deref().unwrap_or_default();
        let content = reaction.reaction.unwrap_or(ReactionContent::ThumbsUp);
        match sender.set_reaction(subject_id, content, reaction.reacted.unwrap_or(true)) {
            Ok(reactions) => {
                after.done.insert(reaction.id);
                after.reacted.push(reactions);
            }
            Err(error) => after.failed_reactions.push(error.to_string()),
        }
    }
    after
}

/// What became of each item once the review (if any) is on GitHub: replies went with it, and
/// leave the outbox unless their action failed; actions and comments leave if they went out.
pub(super) fn settled<'p>(plan: &'p OutboxPlan, after: &AfterReview) -> Vec<Settled<'p>> {
    plan.items
        .iter()
        .filter_map(|item| {
            let (id, updated_at) = (item.id, item.updated_at.as_str());
            match item.kind {
                OutboxKind::Reply if item.action.is_some() && !after.done.contains(&id) => {
                    Some(Settled::ActionLeft { id, updated_at })
                }
                OutboxKind::Reply => Some(Settled::Sent { id, updated_at }),
                _ if after.done.contains(&id) => Some(Settled::Sent { id, updated_at }),
                _ => None,
            }
        })
        .collect()
}

/// Nothing at all went out: no review, and every action and comment failed.
pub(super) fn nothing_sent(number: u64, after: &AfterReview) -> Option<String> {
    if after.done.is_empty() && after.failed() > 0 {
        Some(format!(
            "Couldn't publish on #{number}: {}. Your outbox is kept: publish again when you're ready.",
            failures(after)
        ))
    } else {
        None
    }
}

/// What failed after the review was submitted, for the user; `None` when everything went out.
pub(super) fn partial(review: bool, after: &AfterReview) -> Option<String> {
    let failed = after.failed();
    if failed == 0 {
        return None;
    }
    let lead = if review {
        "Your review is on GitHub, but"
    } else {
        "Part of your outbox went out, but"
    };
    let them = if failed == 1 { "It stays" } else { "They stay" };
    Some(format!(
        "{lead} {}. {them} in the outbox: send again from there, or with your next review.",
        failures(after)
    ))
}

/// "resolving 1 thread failed (…), and posting 2 comments failed (…), and sending 1 reaction
/// failed (…)".
fn failures(after: &AfterReview) -> String {
    let mut parts = Vec::new();
    if let Some(first) = after.failed_resolutions.first() {
        let count = after.failed_resolutions.len();
        let threads = if count == 1 {
            "1 thread".to_owned()
        } else {
            format!("{count} threads")
        };
        parts.push(format!(
            "resolving or unresolving {threads} failed ({first})"
        ));
    }
    if let Some(first) = after.failed_comments.first() {
        let count = after.failed_comments.len();
        let comments = if count == 1 {
            "1 comment".to_owned()
        } else {
            format!("{count} comments")
        };
        parts.push(format!("posting {comments} failed ({first})"));
    }
    if let Some(first) = after.failed_reactions.first() {
        let count = after.failed_reactions.len();
        let reactions = if count == 1 {
            "1 reaction".to_owned()
        } else {
            format!("{count} reactions")
        };
        parts.push(format!("sending {reactions} failed ({first})"));
    }
    parts.join(", and ")
}
