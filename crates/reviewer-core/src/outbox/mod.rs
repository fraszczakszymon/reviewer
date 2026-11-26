//! The outbox (spec: user stories 70–73, 127, 209; Implementation Decisions › Drafts and outbox,
//! Publisher; catalog operations W3, W6, W7, W8, W10; ticket 18): replies to review threads,
//! resolve and unresolve actions, top-level PR comments and reactions, queued on this machine
//! (offline too) until they are sent.
//!
//! - **Items** ([`OutboxKind`]): a reply to a thread, which may carry a resolve or unresolve of
//!   that thread (the reply box's "Resolve thread") to follow it once it's posted; a resolve
//!   action on its own (one per thread: queueing another replaces it); a top-level PR comment; a
//!   reaction added to (or taken back from) a comment or review (one per comment and emoji:
//!   queueing another replaces it, and [`Core::queue_reaction`] toggling back drops it). Replies
//!   and resolve actions are checked against the thread as last synced (it must be on the PR,
//!   and GitHub must let you reply or resolve), reactions against the cached comments. Items are
//!   edited (reactions aren't) and deleted while queued, and are sent oldest first.
//! - **Publishing** ([`crate::publisher`]) sends them with the review: replies inside it with
//!   W3 after its new threads, then, once W4 submitted it, resolve actions with W7, comments
//!   with W8 and reactions with W10. Queued replies make a review even without drafts or a
//!   summary (W1, W3…, W4); resolve actions, comments and reactions alone go out without one. A
//!   W7, W8 or W10 that fails after W4 can't take the review back, so the publish reports it as
//!   partial and those items stay queued.
//! - **Send now** ([`Core::send_now`] for what's in a reply or comment box,
//!   [`Core::send_outbox_item_now`] for a queued item) posts one item right away: a reply with W6
//!   then its action with W7, a resolve action with W7, a comment with W8, a reaction with W10.
//!   It needs GitHub: an R5 poll first refuses it while offline, before anything is written.
//!   When a reply goes out but its action fails, the action stays queued on its own. Afterwards
//!   the PR's threads (R7) or conversation (R8, R9) are fetched again, so what was posted shows
//!   at once (a reaction's W10 answers with the comment's reactions, which are cached).
//! - **Queued reactions show at once** wherever the comment does: the conversation and threads
//!   apply them to GitHub's counts as last synced, marked pending
//!   ([`crate::reactions::Reaction::pending`]).
//! - **Sent items leave the outbox**, unless they were edited while being sent (what they say
//!   now wasn't sent). Unfollowing a PR deletes its items.
//! - Every write is recorded in the audit log, scoped to the PR (see [`crate::audit`]).

mod send;
mod store;

pub(crate) use send::Sender;
pub(crate) use store::{Settled, queued_reactions};

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::SystemTime;

use reviewer_github::{PrRef, ReactionContent, RepoRef, ReviewThread};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::audit;
use crate::error::{CoreError, Result};
use crate::follow::PrState;
use crate::github::github_failure;
use crate::registry::RepositoryId;
use crate::threads::ThreadOrigin;

/// An outbox item's id, unique across every PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutboxItemId(pub i64);

impl std::fmt::Display for OutboxItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What an outbox item sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutboxKind {
    /// A reply to a review thread (W3 inside a review, or W6), maybe followed by an action.
    Reply,
    /// Resolving or unresolving a thread (W7), on its own.
    ResolveAction,
    /// A top-level PR comment (W8).
    Comment,
    /// A reaction added to a comment or review, or yours taken back (W10).
    Reaction,
}

/// What kind of comment a reaction is queued on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReactionSubjectKind {
    /// A submitted review (its summary).
    Review,
    /// A top-level PR comment.
    Comment,
    /// A comment in a review thread.
    ThreadComment,
}

/// The comment or review a reaction is queued on, as last synced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionSubject {
    pub kind: ReactionSubjectKind,
    /// Who wrote it (`None` for a deleted account).
    pub author: Option<String>,
    /// What it says (markdown).
    pub body: String,
    /// A thread comment's thread.
    pub thread: Option<OutboxThread>,
}

/// Resolve or unresolve a thread (W7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadAction {
    Resolve,
    Unresolve,
}

impl ThreadAction {
    /// Whether the thread ends up resolved.
    pub fn resolves(self) -> bool {
        self == ThreadAction::Resolve
    }

    fn noun(self) -> &'static str {
        match self {
            ThreadAction::Resolve => "resolve",
            ThreadAction::Unresolve => "unresolve",
        }
    }

    fn gerund(self) -> &'static str {
        match self {
            ThreadAction::Resolve => "resolving",
            ThreadAction::Unresolve => "unresolving",
        }
    }
}

/// The thread an item is about, as last synced: where it was written, whether it's resolved,
/// and its first comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxThread {
    pub origin: ThreadOrigin,
    pub is_resolved: bool,
    /// Who wrote the first comment (`None` for a deleted account).
    pub author: Option<String>,
    /// The first comment (markdown).
    pub body: String,
}

/// One queued item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxItem {
    pub id: OutboxItemId,
    pub repository_id: RepositoryId,
    pub number: u64,
    pub kind: OutboxKind,
    /// The review thread's node id (replies and resolve actions).
    pub thread_id: Option<String>,
    /// Markdown, as it will be sent (replies and comments).
    pub body: Option<String>,
    /// A resolve action's action, or the one following a reply (`None` for a plain reply or a
    /// comment).
    pub action: Option<ThreadAction>,
    /// The thread, for showing the item away from it; `None` for comments and reactions, and for
    /// a thread the last sync didn't find any more.
    pub thread: Option<OutboxThread>,
    /// A reaction's comment or review node id.
    pub subject_id: Option<String>,
    /// A reaction's emoji.
    pub reaction: Option<ReactionContent>,
    /// A reaction adds yours (`false`: takes it back).
    pub reacted: Option<bool>,
    /// What a reaction is on, for showing it away from it; `None` for the other kinds, and for a
    /// comment the last sync didn't find any more.
    pub subject: Option<ReactionSubject>,
    pub created_at: String,
    pub updated_at: String,
}

/// The queued items of one followed PR, for the outbox list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestOutbox {
    pub repository_id: RepositoryId,
    /// `owner/repo`.
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub state: PrState,
    /// Oldest first: the order they're sent in.
    pub items: Vec<OutboxItem>,
}

/// An item to queue, or to send now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewOutboxItem {
    /// A reply to a thread; `action` follows it once it's posted.
    #[serde(rename_all = "camelCase")]
    Reply {
        thread_id: String,
        body: String,
        #[serde(default)]
        action: Option<ThreadAction>,
    },
    /// Resolving or unresolving a thread on its own.
    #[serde(rename_all = "camelCase")]
    ResolveAction {
        thread_id: String,
        action: ThreadAction,
    },
    /// A top-level PR comment.
    Comment { body: String },
    /// A reaction added to a comment or review (`reacted` false: yours taken back).
    #[serde(rename_all = "camelCase")]
    Reaction {
        subject_id: String,
        content: ReactionContent,
        reacted: bool,
    },
}

impl NewOutboxItem {
    fn kind(&self) -> OutboxKind {
        match self {
            NewOutboxItem::Reply { .. } => OutboxKind::Reply,
            NewOutboxItem::ResolveAction { .. } => OutboxKind::ResolveAction,
            NewOutboxItem::Comment { .. } => OutboxKind::Comment,
            NewOutboxItem::Reaction { .. } => OutboxKind::Reaction,
        }
    }

    /// What it is, for messages: "reply", "resolve", "comment", "reaction".
    fn noun(&self) -> &'static str {
        match self {
            NewOutboxItem::Reply { .. } => "reply",
            NewOutboxItem::ResolveAction { action, .. } => action.noun(),
            NewOutboxItem::Comment { .. } => "comment",
            NewOutboxItem::Reaction { .. } => "reaction",
        }
    }

    fn row(&self) -> store::NewRow<'_> {
        match self {
            NewOutboxItem::Reply {
                thread_id,
                body,
                action,
            } => store::NewRow {
                kind: OutboxKind::Reply,
                thread_id: Some(thread_id),
                body: Some(body),
                action: *action,
                reaction: None,
            },
            NewOutboxItem::ResolveAction { thread_id, action } => store::NewRow {
                kind: OutboxKind::ResolveAction,
                thread_id: Some(thread_id),
                body: None,
                action: Some(*action),
                reaction: None,
            },
            NewOutboxItem::Comment { body } => store::NewRow {
                kind: OutboxKind::Comment,
                thread_id: None,
                body: Some(body),
                action: None,
                reaction: None,
            },
            NewOutboxItem::Reaction {
                subject_id,
                content,
                reacted,
            } => store::NewRow {
                kind: OutboxKind::Reaction,
                thread_id: None,
                body: None,
                action: None,
                reaction: Some((subject_id, *content, *reacted)),
            },
        }
    }
}

impl From<&OutboxItem> for NewOutboxItem {
    fn from(item: &OutboxItem) -> Self {
        let thread_id = item.thread_id.clone().unwrap_or_default();
        let body = item.body.clone().unwrap_or_default();
        match item.kind {
            OutboxKind::Reply => NewOutboxItem::Reply {
                thread_id,
                body,
                action: item.action,
            },
            OutboxKind::ResolveAction => NewOutboxItem::ResolveAction {
                thread_id,
                action: item.action.unwrap_or(ThreadAction::Resolve),
            },
            OutboxKind::Comment => NewOutboxItem::Comment { body },
            OutboxKind::Reaction => NewOutboxItem::Reaction {
                subject_id: item.subject_id.clone().unwrap_or_default(),
                content: item.reaction.unwrap_or(ReactionContent::ThumbsUp),
                reacted: item.reacted.unwrap_or(true),
            },
        }
    }
}

/// A change to a queued item. A reply takes both (`action: None` drops the one following it);
/// a resolve action takes `action`; a comment takes `body`. Left out, a body stays as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxEdit {
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub action: Option<ThreadAction>,
}

/// What "Send now" did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentNow {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// The reply or comment on GitHub, when one was posted.
    pub url: Option<String>,
    /// Whether the thread is resolved now, when a resolve action was applied (W7).
    pub resolved: Option<bool>,
    /// The comment's reactions now, when a reaction was sent (W10).
    pub reactions: Option<Vec<crate::reactions::Reaction>>,
    /// Only the reply went out: its resolve action failed and stays in the outbox. Says so, for
    /// the user.
    pub partial: Option<String>,
    /// What stays queued after a partial send (the resolve action).
    pub queued: Option<OutboxItem>,
}

impl Core {
    /// Queues a reply, resolve action, top-level comment or reaction on a followed PR. Works
    /// offline: a reply or action is checked against the thread as last synced, a reaction
    /// against the cached comments. Queueing a resolve action on a thread that already has one on
    /// its own replaces it; likewise a reaction on a comment that has one with the same emoji.
    pub fn queue_outbox_item(
        &self,
        repository_id: RepositoryId,
        number: u64,
        item: &NewOutboxItem,
    ) -> Result<OutboxItem> {
        let item = self.checked_item(repository_id, number, item)?;
        let id = self.store.with(|conn| {
            let tx = conn.transaction()?;
            // Unfollowed meanwhile: say so rather than fail on the missing PR.
            let followed_pr_id = store::followed_pr_id(&tx, repository_id, number)?.ok_or(
                CoreError::NotFollowed {
                    repository_id,
                    number,
                },
            )?;
            let replaced = match &item {
                NewOutboxItem::ResolveAction { thread_id, action } => {
                    store::replace_action(&tx, followed_pr_id, thread_id, *action)?
                }
                NewOutboxItem::Reaction {
                    subject_id,
                    content,
                    reacted,
                } => match store::queued_reaction(&tx, followed_pr_id, subject_id, *content)? {
                    Some((id, _)) => {
                        store::set_reacted(&tx, id, *reacted)?;
                        Some(id)
                    }
                    None => None,
                },
                _ => None,
            };
            let id = match replaced {
                Some(id) => id,
                None => store::insert(&tx, followed_pr_id, &item.row())?,
            };
            tx.commit()?;
            Ok(id)
        })?;
        self.outbox_item(id)
    }

    /// Changes a queued item (see [`OutboxEdit`]); checked as when it was queued. A reaction has
    /// nothing to edit: react again instead.
    pub fn update_outbox_item(&self, id: OutboxItemId, edit: &OutboxEdit) -> Result<OutboxItem> {
        let current = self.outbox_item(id)?;
        if current.kind == OutboxKind::Reaction {
            return Err(invalid(
                "A queued reaction has nothing to edit: delete it, or react again.",
            ));
        }
        let thread_id = current.thread_id.clone().unwrap_or_default();
        let body = || {
            edit.body
                .clone()
                .or_else(|| current.body.clone())
                .unwrap_or_default()
        };
        let changed = match current.kind {
            OutboxKind::Reply => NewOutboxItem::Reply {
                thread_id,
                body: body(),
                action: edit.action,
            },
            OutboxKind::ResolveAction => NewOutboxItem::ResolveAction {
                thread_id,
                action: edit
                    .action
                    .or(current.action)
                    .unwrap_or(ThreadAction::Resolve),
            },
            OutboxKind::Comment => NewOutboxItem::Comment { body: body() },
            OutboxKind::Reaction => NewOutboxItem::from(&current),
        };
        let changed = self.checked_item(current.repository_id, current.number, &changed)?;
        let row = changed.row();
        if !self
            .store
            .with(|conn| store::update(conn, id, row.body, row.action))?
        {
            return Err(CoreError::OutboxItemNotFound { id: id.0 });
        }
        self.outbox_item(id)
    }

    /// Deletes a queued item. Deleting one that is already gone does nothing.
    pub fn delete_outbox_item(&self, id: OutboxItemId) -> Result<()> {
        self.store.with(|conn| store::delete(conn, id))
    }

    /// One queued item.
    pub fn outbox_item(&self, id: OutboxItemId) -> Result<OutboxItem> {
        self.outbox_items(store::Filter::Item(id))?
            .pop()
            .ok_or(CoreError::OutboxItemNotFound { id: id.0 })
    }

    /// The queued items of a followed PR, oldest first (the order they're sent in).
    pub fn pull_request_outbox(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Vec<OutboxItem>> {
        // Only followed PRs have an outbox; say so rather than answer with an empty list.
        self.followed_pull_request(repository_id, number)?;
        self.outbox_items(store::Filter::PullRequest(repository_id, number))
    }

    /// Every queued item on every followed PR, grouped by PR (repository `owner/repo` order,
    /// then PR number). PRs with nothing queued are left out.
    pub fn list_outbox(&self) -> Result<Vec<PullRequestOutbox>> {
        let mut groups = self
            .store
            .with(|conn| store::pull_requests_with_items(conn))?;
        for item in self.outbox_items(store::Filter::All)? {
            if let Some(group) = groups
                .iter_mut()
                .find(|g| g.repository_id == item.repository_id && g.number == item.number)
            {
                group.items.push(item);
            }
        }
        groups.retain(|group| !group.items.is_empty());
        Ok(groups)
    }

    /// Sends a reply, resolve action, comment or reaction right away, without queueing it (see
    /// the module docs). Refused while offline, with nothing written; a reply whose action failed
    /// leaves the action queued ([`SentNow::partial`]).
    pub fn send_now(
        &self,
        repository_id: RepositoryId,
        number: u64,
        item: &NewOutboxItem,
    ) -> Result<SentNow> {
        self.ensure_writable()?;
        let item = self.checked_item(repository_id, number, item)?;
        // One write to GitHub at a time per app: never alongside a publish.
        let _sending = self
            .publish_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.send_item(repository_id, number, &item, None)
    }

    /// Sends a queued item right away; it leaves the outbox once it's on GitHub. Refused while
    /// offline, and the item stays.
    pub fn send_outbox_item_now(&self, id: OutboxItemId) -> Result<SentNow> {
        self.ensure_writable()?;
        let _sending = self
            .publish_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Read under the lock: a publish that just sent it removed it.
        let item = self.outbox_item(id)?;
        let content = NewOutboxItem::from(&item);
        self.send_item(item.repository_id, item.number, &content, Some(&item))
    }

    /// A [`Sender`] for a followed PR's items, knowing the comments already on GitHub as last
    /// synced.
    pub(crate) fn outbox_sender<'a>(
        &'a self,
        repository_id: RepositoryId,
        number: u64,
        pr: &'a PrRef,
    ) -> Result<Sender<'a>> {
        let viewer = self.viewer_login()?;
        let known =
            self.store.with(
                |conn| match store::followed_pr_id(conn, repository_id, number)? {
                    Some(id) => store::known_comment_ids(conn, id),
                    None => Ok(Default::default()),
                },
            )?;
        Ok(Sender::new(self.github.as_ref(), pr, viewer, known))
    }

    /// Settles items a publish sent (see [`Settled`]). Returns how many left the outbox.
    pub(crate) fn settle_outbox(&self, settled: &[Settled<'_>]) -> Result<usize> {
        if settled.is_empty() {
            return Ok(0);
        }
        self.store.with(|conn| store::settle(conn, settled))
    }

    /// Sends one checked item; `queued` is the outbox item it came from, if any.
    fn send_item(
        &self,
        repository_id: RepositoryId,
        number: u64,
        item: &NewOutboxItem,
        queued: Option<&OutboxItem>,
    ) -> Result<SentNow> {
        let repository = self.repository(repository_id)?;
        let pr = RepoRef::new(&repository.owner, &repository.name).pr(number);
        let _audit = audit::scope(&repository.full_name, number);

        // R5 first, so nothing is written while GitHub can't be reached. It also gives the PR's
        // node id, which a comment (W8) is posted on.
        let kept = queued.is_some();
        let pull_request_id = self
            .github
            .poll_pull_requests(std::slice::from_ref(&pr))
            .map_err(|error| refused_now(item, &error, kept))?
            .into_iter()
            .next()
            .and_then(|poll| poll.snapshot)
            .map(|snapshot| snapshot.id)
            .ok_or_else(|| CoreError::GitHub {
                message: format!(
                    "GitHub doesn't show PR #{number} of {} any more: it was deleted, or your `gh` login lost access to it.{}",
                    repository.full_name,
                    kept_note(kept)
                ),
            })?;

        // Images and videos pasted into it go up first (story 194).
        let mut item = item.clone();
        if let NewOutboxItem::Reply { body, .. } | NewOutboxItem::Comment { body } = &mut item {
            self.upload_local_attachments(&repository, &mut [body])?;
        }
        let item = &item;

        let mut sender = self.outbox_sender(repository_id, number, &pr)?;
        let mut sent = SentNow {
            repository_id,
            number,
            url: None,
            resolved: None,
            reactions: None,
            partial: None,
            queued: None,
        };
        let mut action_left = false;
        match item {
            NewOutboxItem::Reply {
                thread_id,
                body,
                action,
            } => {
                let posted = sender
                    .reply_now(thread_id, body)
                    .map_err(|error| send_failure(item, &error, kept))?;
                sent.url = posted.url;
                if let Some(action) = action {
                    match sender.set_resolved(thread_id, action.resolves()) {
                        Ok(resolution) => sent.resolved = Some(resolution.is_resolved),
                        Err(error) => {
                            sent.partial = Some(format!(
                                "Your reply is on GitHub, but {} the thread failed ({error}). The {} stays in the outbox: send it again from there, or it goes out with your next review.",
                                action.gerund(),
                                action.noun()
                            ));
                            action_left = true;
                        }
                    }
                }
            }
            NewOutboxItem::ResolveAction { thread_id, action } => {
                let resolution = sender
                    .set_resolved(thread_id, action.resolves())
                    .map_err(|error| send_failure(item, &error, kept))?;
                sent.resolved = Some(resolution.is_resolved);
            }
            NewOutboxItem::Comment { body } => {
                let posted = sender
                    .comment(&pull_request_id, body)
                    .map_err(|error| send_failure(item, &error, kept))?;
                sent.url = posted.url;
            }
            NewOutboxItem::Reaction {
                subject_id,
                content,
                reacted,
            } => {
                let after = sender
                    .set_reaction(subject_id, *content, *reacted)
                    .map_err(|error| send_failure(item, &error, kept))?;
                self.save_reactions(repository_id, number, &after)?;
                sent.reactions = Some(crate::reactions::reactions_of(&after.reactions));
            }
        }

        // What was sent leaves the outbox; an action that failed stays.
        match (queued, action_left) {
            (Some(queued), left) => {
                let settled = if left {
                    Settled::ActionLeft {
                        id: queued.id,
                        updated_at: &queued.updated_at,
                    }
                } else {
                    Settled::Sent {
                        id: queued.id,
                        updated_at: &queued.updated_at,
                    }
                };
                self.settle_outbox(&[settled])?;
                if left {
                    sent.queued = self.outbox_item(queued.id).ok();
                }
            }
            (None, true) => {
                if let NewOutboxItem::Reply {
                    thread_id,
                    action: Some(action),
                    ..
                } = item
                {
                    let left = NewOutboxItem::ResolveAction {
                        thread_id: thread_id.clone(),
                        action: *action,
                    };
                    sent.queued = Some(self.queue_outbox_item(repository_id, number, &left)?);
                }
            }
            (None, false) => {}
        }

        self.refresh_after_send(repository_id, number, &pr, item.kind());
        Ok(sent)
    }

    /// Fetches what was just posted, so it shows without waiting for a sync: the threads after
    /// a reply or resolve action, the conversation after a comment (a reaction's W10 already
    /// answered with what to cache). Best effort: the write already happened, and the next sync
    /// catches up anyway.
    fn refresh_after_send(
        &self,
        repository_id: RepositoryId,
        number: u64,
        pr: &PrRef,
        kind: OutboxKind,
    ) {
        let now = crate::sync::rfc3339(SystemTime::now());
        match kind {
            OutboxKind::Comment => {
                if let Ok(fetched) = self.fetch_conversation(pr) {
                    let _ = self.save_conversation(repository_id, number, &fetched, &now);
                }
            }
            OutboxKind::Reply | OutboxKind::ResolveAction => {
                if let Ok(threads) = self.fetch_threads(pr) {
                    let _ = self.save_threads(repository_id, number, &threads, &now);
                }
            }
            OutboxKind::Reaction => {}
        }
    }

    /// `item` with its text tidied, checked against the PR's threads as last synced.
    fn checked_item(
        &self,
        repository_id: RepositoryId,
        number: u64,
        item: &NewOutboxItem,
    ) -> Result<NewOutboxItem> {
        self.followed_pull_request(repository_id, number)?;
        let threads =
            self.store.with(
                |conn| match store::followed_pr_id(conn, repository_id, number)? {
                    Some(id) => store::cached_threads(conn, id),
                    None => Ok(HashMap::new()),
                },
            )?;
        Ok(match item {
            NewOutboxItem::Reply {
                thread_id,
                body,
                action,
            } => {
                let thread = thread_of(&threads, thread_id)?;
                if !thread.viewer_can_reply {
                    return Err(invalid(
                        "GitHub doesn't let you reply to this thread (it may be locked, or your `gh` login can't write to the repository).",
                    ));
                }
                if let Some(action) = action {
                    check_action(thread, *action)?;
                }
                NewOutboxItem::Reply {
                    thread_id: thread_id.clone(),
                    body: checked_body(body, "reply")?.to_owned(),
                    action: *action,
                }
            }
            NewOutboxItem::ResolveAction { thread_id, action } => {
                check_action(thread_of(&threads, thread_id)?, *action)?;
                item.clone()
            }
            NewOutboxItem::Comment { body } => NewOutboxItem::Comment {
                body: checked_body(body, "comment")?.to_owned(),
            },
            NewOutboxItem::Reaction { subject_id, .. } => {
                self.reaction_subject(repository_id, number, subject_id)?;
                item.clone()
            }
        })
    }

    /// The comment or review `subject_id` of a followed PR, as last synced; refused when the
    /// cache doesn't hold it (deleted on GitHub, or not one of this PR's).
    pub(crate) fn reaction_subject(
        &self,
        repository_id: RepositoryId,
        number: u64,
        subject_id: &str,
    ) -> Result<ReactionSubject> {
        self.store
            .with(
                |conn| match store::followed_pr_id(conn, repository_id, number)? {
                    Some(id) => {
                        let threads = store::cached_threads(conn, id)?;
                        store::reaction_subject(conn, id, &threads, subject_id)
                    }
                    None => Ok(None),
                },
            )?
            .ok_or_else(|| {
                invalid(
                    "That comment isn't on this PR any more (as of the last sync): it may have been deleted on GitHub.",
                )
            })
    }

    /// Stored items with the threads they're about filled in.
    fn outbox_items(&self, filter: store::Filter) -> Result<Vec<OutboxItem>> {
        self.store.with(|conn| {
            let stored = store::load(conn, filter)?;
            let mut threads: HashMap<i64, HashMap<String, ReviewThread>> = HashMap::new();
            let mut items = Vec::with_capacity(stored.len());
            for row in stored {
                let cached = match threads.entry(row.followed_pr_id) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        entry.insert(store::cached_threads(conn, row.followed_pr_id)?)
                    }
                };
                let thread = row
                    .thread_id
                    .as_ref()
                    .and_then(|id| cached.get(id))
                    .map(outbox_thread);
                let subject = match &row.subject_id {
                    Some(subject_id) => {
                        store::reaction_subject(conn, row.followed_pr_id, cached, subject_id)?
                    }
                    None => None,
                };
                items.push(OutboxItem {
                    id: row.id,
                    repository_id: row.repository_id,
                    number: row.number,
                    kind: row.kind,
                    thread_id: row.thread_id,
                    body: row.body,
                    action: row.action,
                    thread,
                    subject_id: row.subject_id,
                    reaction: row.reaction,
                    reacted: row.reacted,
                    subject,
                    created_at: row.created_at,
                    updated_at: row.updated_at,
                });
            }
            Ok(items)
        })
    }
}

/// Queues a reply that your pending review on github.com already holds, inside the caller's
/// transaction, so it's recorded as imported in the same breath (adopting the review, ticket 19:
/// [`crate::adopt`]). Unchecked: GitHub took it, on a thread R10 just returned.
pub(crate) fn insert_imported_reply(
    conn: &rusqlite::Connection,
    followed_pr_id: i64,
    thread_id: &str,
    body: &str,
) -> Result<OutboxItemId> {
    store::insert(
        conn,
        followed_pr_id,
        &store::NewRow {
            kind: OutboxKind::Reply,
            thread_id: Some(thread_id),
            body: Some(body),
            action: None,
            reaction: None,
        },
    )
}

/// Queues a reaction from the reactions under a comment ([`Core::queue_reaction`]), in the
/// caller's transaction: toggling back what's queued drops it, and asking for what GitHub already
/// shows (as last synced: `cached` is whether you reacted with `content` then) queues nothing.
pub(crate) fn toggle_queued_reaction(
    conn: &rusqlite::Connection,
    followed_pr_id: i64,
    subject_id: &str,
    content: ReactionContent,
    reacted: bool,
    cached: bool,
) -> Result<()> {
    match store::queued_reaction(conn, followed_pr_id, subject_id, content)? {
        Some((id, queued)) if queued != reacted => store::delete(conn, id),
        Some(_) => Ok(()),
        None if cached == reacted => Ok(()),
        None => {
            let item = NewOutboxItem::Reaction {
                subject_id: subject_id.to_owned(),
                content,
                reacted,
            };
            store::insert(conn, followed_pr_id, &item.row()).map(|_| ())
        }
    }
}

fn outbox_thread(thread: &ReviewThread) -> OutboxThread {
    let first = thread.comments.first();
    OutboxThread {
        origin: crate::threads::origin(thread),
        is_resolved: thread.is_resolved,
        author: first.and_then(|c| c.author.as_ref().map(|a| a.login.clone())),
        body: first.map(|c| c.body.clone()).unwrap_or_default(),
    }
}

fn invalid(message: &str) -> CoreError {
    CoreError::InvalidOutboxItem {
        message: message.to_owned(),
    }
}

/// The thread `id` as last synced.
fn thread_of<'t>(threads: &'t HashMap<String, ReviewThread>, id: &str) -> Result<&'t ReviewThread> {
    threads.get(id).ok_or_else(|| {
        invalid(
            "That thread isn't on this PR any more (as of the last sync): it may have been deleted on GitHub.",
        )
    })
}

/// Whether GitHub lets you resolve (or unresolve) the thread, as last synced. Asking for the
/// state it's already in is allowed: it changes nothing.
fn check_action(thread: &ReviewThread, action: ThreadAction) -> Result<()> {
    let allowed = match action {
        ThreadAction::Resolve => thread.is_resolved || thread.viewer_can_resolve,
        ThreadAction::Unresolve => !thread.is_resolved || thread.viewer_can_unresolve,
    };
    if allowed {
        Ok(())
    } else {
        Err(CoreError::InvalidOutboxItem {
            message: format!(
                "GitHub doesn't let you {} this thread (your `gh` login needs write access to the repository).",
                action.noun()
            ),
        })
    }
}

/// The body to store and send: without trailing whitespace, and not empty.
fn checked_body<'b>(body: &'b str, what: &str) -> Result<&'b str> {
    let body = body.trim_end();
    if body.trim().is_empty() {
        return Err(CoreError::InvalidOutboxItem {
            message: format!("Write something first: a {what} can't be empty."),
        });
    }
    Ok(body)
}

/// What the user is told about an item that wasn't sent but is kept.
fn kept_note(kept: bool) -> &'static str {
    if kept { " It stays in the outbox." } else { "" }
}

/// "Send now" refused before anything was written (the R5 poll failed).
fn refused_now(item: &NewOutboxItem, error: &reviewer_github::Error, kept: bool) -> CoreError {
    if error.is_offline() {
        let next = if kept {
            "It stays in the outbox and goes out with your next review."
        } else {
            "Queue it instead: it goes out with your next review."
        };
        return CoreError::Offline {
            message: format!(
                "You're offline, so your {} can't be sent now. {next}",
                item.noun()
            ),
        };
    }
    with_note(
        github_failure(&format!("send your {} now", item.noun()), error),
        kept,
    )
}

/// A write of "Send now" failed (after its one retry).
fn send_failure(item: &NewOutboxItem, error: &reviewer_github::Error, kept: bool) -> CoreError {
    with_note(
        github_failure(&format!("send your {}", item.noun()), error),
        kept,
    )
}

fn with_note(error: CoreError, kept: bool) -> CoreError {
    match error {
        CoreError::Offline { message } => CoreError::Offline {
            message: format!("{message}{}", kept_note(kept)),
        },
        CoreError::GitHub { message } => CoreError::GitHub {
            message: format!("{message}{}", kept_note(kept)),
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_items_round_trip_as_the_ui_sends_them() {
        let reply: NewOutboxItem = serde_json::from_str(
            r#"{"kind":"reply","threadId":"PRRT_1","body":"Done.","action":"resolve"}"#,
        )
        .unwrap();
        assert_eq!(
            reply,
            NewOutboxItem::Reply {
                thread_id: "PRRT_1".into(),
                body: "Done.".into(),
                action: Some(ThreadAction::Resolve),
            }
        );
        let plain: NewOutboxItem =
            serde_json::from_str(r#"{"kind":"reply","threadId":"PRRT_1","body":"Ok"}"#).unwrap();
        assert!(matches!(plain, NewOutboxItem::Reply { action: None, .. }));
        let action: NewOutboxItem = serde_json::from_str(
            r#"{"kind":"resolveAction","threadId":"PRRT_1","action":"unresolve"}"#,
        )
        .unwrap();
        assert_eq!(action.noun(), "unresolve");
        let comment: NewOutboxItem =
            serde_json::from_str(r#"{"kind":"comment","body":"Thanks!"}"#).unwrap();
        assert_eq!(comment.kind(), OutboxKind::Comment);
    }

    #[test]
    fn bodies_lose_trailing_whitespace_and_must_say_something() {
        assert_eq!(checked_body("  Nice.\n\n", "reply").unwrap(), "  Nice.");
        assert!(matches!(
            checked_body(" \n\t", "comment"),
            Err(CoreError::InvalidOutboxItem { .. })
        ));
    }
}
