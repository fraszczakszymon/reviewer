//! The writes that send outbox items outside a review: W6 (a reply posted right away), W7
//! (resolve or unresolve), W8 (a top-level PR comment) and W10 (a reaction). "Send now" uses all
//! four; a publish uses W7, W8 and W10 once its review is submitted.
//!
//! Like the publisher's steps, each write is retried once when GitHub's failure is retryable
//! (offline, timeout, rate limit, 5xx), but never so that it could post twice: before retrying
//! W6 or W8, a read (R7, R9) checks whether the first attempt landed with only its answer lost.
//! W7 and W10 are safe to repeat (adding a reaction you already left, or taking back one you
//! didn't, changes nothing). Every write is recorded in the audit log by the client's observer;
//! the caller holds the [`crate::audit::scope`] naming the PR.

use std::collections::HashSet;

use reviewer_github::{
    AddPrComment, Author, CommentState, CreatedComment, GitHub, PrRef, ReactionContent, Reactions,
    ReplyNow, Result, SetReaction, SetThreadResolved, ThreadResolution,
};

/// Sends outbox items of one PR.
pub(crate) struct Sender<'a> {
    github: &'a (dyn GitHub + Send + Sync),
    pr: &'a PrRef,
    /// Your login as R1 last reported it: a landed write is yours.
    viewer: Option<String>,
    /// Comments already on GitHub (as last synced, and posted by this sender), never taken for
    /// a write whose answer was lost.
    known: HashSet<String>,
}

impl<'a> Sender<'a> {
    pub(crate) fn new(
        github: &'a (dyn GitHub + Send + Sync),
        pr: &'a PrRef,
        viewer: Option<String>,
        known: HashSet<String>,
    ) -> Self {
        Self {
            github,
            pr,
            viewer,
            known,
        }
    }

    /// W6: a reply on `thread_id`, posted right away (outside any review).
    pub(crate) fn reply_now(&mut self, thread_id: &str, body: &str) -> Result<CreatedComment> {
        let input = ReplyNow {
            thread_id: thread_id.to_owned(),
            body: body.to_owned(),
        };
        let created = match self.github.reply_now(&input) {
            Ok(created) => created,
            Err(error) if error.is_retryable() => match self.landed_reply(thread_id, body) {
                Ok(Some(landed)) => landed,
                Ok(None) => self.github.reply_now(&input)?,
                // Can't tell: don't risk posting it twice.
                Err(_) => return Err(error),
            },
            Err(error) => return Err(error),
        };
        self.known.insert(created.comment_id.clone());
        Ok(created)
    }

    /// W7: resolves (or unresolves) a thread. Repeating it changes nothing, so a retryable
    /// failure is simply retried once.
    pub(crate) fn set_resolved(&self, thread_id: &str, resolved: bool) -> Result<ThreadResolution> {
        let input = SetThreadResolved {
            thread_id: thread_id.to_owned(),
            resolved,
        };
        match self.github.set_thread_resolved(&input) {
            Err(error) if error.is_retryable() => self.github.set_thread_resolved(&input),
            other => other,
        }
    }

    /// W10: adds a reaction to a comment or review, or (`reacted` false) takes yours back.
    /// Repeating it changes nothing, so a retryable failure is simply retried once.
    pub(crate) fn set_reaction(
        &self,
        subject_id: &str,
        content: ReactionContent,
        reacted: bool,
    ) -> Result<Reactions> {
        let input = SetReaction {
            subject_id: subject_id.to_owned(),
            content,
            reacted,
        };
        match self.github.set_reaction(&input) {
            Err(error) if error.is_retryable() => self.github.set_reaction(&input),
            other => other,
        }
    }

    /// W8: a top-level comment on the PR whose node id is `pull_request_id`.
    pub(crate) fn comment(&mut self, pull_request_id: &str, body: &str) -> Result<CreatedComment> {
        let input = AddPrComment {
            pull_request_id: pull_request_id.to_owned(),
            body: body.to_owned(),
        };
        let created = match self.github.add_pr_comment(&input) {
            Ok(created) => created,
            Err(error) if error.is_retryable() => match self.landed_comment(body) {
                Ok(Some(landed)) => landed,
                Ok(None) => self.github.add_pr_comment(&input)?,
                Err(_) => return Err(error),
            },
            Err(error) => return Err(error),
        };
        self.known.insert(created.comment_id.clone());
        Ok(created)
    }

    /// R7: a reply of yours on the thread, reading `body`, that wasn't there before.
    fn landed_reply(&self, thread_id: &str, body: &str) -> Result<Option<CreatedComment>> {
        let threads = self.github.review_threads(self.pr)?;
        Ok(threads
            .into_iter()
            .find(|thread| thread.id == thread_id)
            .and_then(|thread| {
                thread.comments.into_iter().find(|comment| {
                    comment.state == CommentState::Submitted
                        && self.is_new_and_mine(&comment.id, comment.author.as_ref())
                        && comment.body.trim() == body.trim()
                })
            })
            .map(|comment| CreatedComment {
                comment_id: comment.id,
                url: Some(comment.url),
            }))
    }

    /// R9: a top-level comment of yours, reading `body`, that wasn't there before.
    fn landed_comment(&self, body: &str) -> Result<Option<CreatedComment>> {
        let comments = self.github.conversation_comments(self.pr)?;
        Ok(comments
            .into_iter()
            .find(|comment| {
                self.is_new_and_mine(&comment.id, comment.author.as_ref())
                    && comment.body.trim() == body.trim()
            })
            .map(|comment| CreatedComment {
                comment_id: comment.id,
                url: Some(comment.url),
            }))
    }

    fn is_new_and_mine(&self, id: &str, author: Option<&Author>) -> bool {
        if self.known.contains(id) {
            return false;
        }
        match (&self.viewer, author) {
            (Some(viewer), Some(author)) => viewer.eq_ignore_ascii_case(&author.login),
            // Your login was never asked for: any new comment reading the same counts.
            (None, _) => true,
            (Some(_), None) => false,
        }
    }
}
