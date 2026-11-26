//! The publisher (spec: user stories 74–80; Implementation Decisions › Publisher, Drafts and
//! outbox; catalog operations R5, R10, W1, W2, W4, W5; ticket 17): every draft of a followed PR
//! goes out as **one** GitHub review with a summary and Comment, Approve or Request changes.
//! This is the first feature that writes to GitHub.
//!
//! **What is sent** ([`Core::publish_preview`] shows exactly this, offline):
//! - line, range and suggestion drafts inside the diff become line threads at
//!   [`reviewer_anchor::Anchor::thread_anchor`];
//! - file-level drafts become file-level threads;
//! - drafts on lines outside the diff become file-level threads whose body starts with a link
//!   to the lines at the pinned head (old lines: at the merge base) and a quote of them;
//! - drafts on a file that isn't part of the diff can't hold a thread at all: they are appended
//!   to the review summary with the same link and quote;
//! - drafts turned into general PR comments during triage ([`Draft::general`], ticket 16) are
//!   appended to the summary too, quoted and linked at the revision they were written on.
//!
//! **Before anything is written** ([`Core::publish_review`]) the publish is refused, with a
//! [`PublishError`] saying why, when:
//! - drafts wait for triage ([`Draft::needs_triage`]): the review moved to another revision and
//!   re-anchoring couldn't carry them over on its own (ticket 16). The UI offers triage;
//! - there's nothing to send (no comment and no summary, except for an approval);
//! - Approve or Request changes is asked for on your own PR (GitHub refuses those);
//! - GitHub can't be reached;
//! - the PR moved on GitHub (one R5 poll): its head, its base branch, or its base when that
//!   changes the merge base (or can't be told apart locally) differs from the pinned revision.
//!   The error names where it is now and the recorded revision to move to, if a sync already
//!   fetched it. Moving there ([`Core::move_to_revision`]) re-anchors the drafts; those it can't
//!   carry over need triage before publishing;
//! - your pending review on github.com (R10) changed since it was last imported: comments added
//!   there are imported first (drafts and queued replies), or it was submitted there and the
//!   copies of its comments are removed, so the publish stops for a look at the preview (ticket
//!   19, [`crate::adopt`]).
//!
//! **A pending review already on the PR** (R10; GitHub allows one per user per PR): one this app
//! started (the audit log has its W1) is a leftover of a publish that couldn't clean up, and is
//! deleted (W5) first. One you started on github.com is **adopted** ([`crate::adopt`]): its
//! comments were imported as drafts and queued replies, so it is deleted (W5) right before W1 and
//! they go out in the new review with the rest. Should the publish fail after that, they are still
//! here, as ordinary drafts and replies.
//!
//! **The staged flow**: W1 starts a pending review at the pinned head (invisible to others),
//! W2 adds each thread to it, W4 submits it with the summary and event. Every write is recorded
//! in the audit log ([`crate::audit`]) by the GitHub client's write observer, scoped to the PR.
//!
//! **Failures.** A step that fails with a retryable error (offline, timeout, rate limit, 5xx) is
//! retried once, after checking with R10 that the first attempt didn't land with its answer
//! lost (so a retry never duplicates a comment). If the publish still can't complete, W5 deletes
//! the pending review so nothing is left on GitHub, and every draft is kept for another try. If
//! W5 fails too, the error says a pending review may be left (invisible to others). A W4 whose
//! answer was lost is confirmed through R10 and R8 rather than retried blindly.
//!
//! **Success** deletes the published drafts (a draft edited while publishing is kept), and the
//! caller syncs the PR so the new threads show (the app wakes its background sync).
//!
//! **The outbox** (ticket 18, [`crate::outbox`], `outbox.rs` here) goes out with the review:
//! queued replies inside it with W3 after the threads (so the order is W1, W2…, W3…, W4), then
//! queued resolve actions with W7, top-level comments with W8 and reactions with W10 (story 209)
//! once it's submitted. Queued replies make a review even without drafts or a summary; resolve
//! actions, comments and reactions alone go out without one (no W1/W4, no revision check). A W7,
//! W8 or W10 failing after W4 can't take the review back: [`PublishedReview::partial`] says so,
//! and those items stay queued. Drafts that need triage still refuse the whole publish, outbox
//! included.

mod outbox;
mod plan;

pub use outbox::PreviewResolution;

use reviewer_github::{
    AddReviewThread, DeleteReview, Error as GitHubError, GitHub, PendingReview, PrRef, PrSnapshot,
    RepoRef, ReviewState as GitHubReviewState, StartReview, SubmitReview, ThreadAnchor,
    ThreadSubject,
};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::adopt::{AdoptedReview, ReplacedReview};
use crate::attachments::LOCAL_LINK;
use crate::audit;
use crate::drafts::{DiffSide, Draft, DraftId, DraftKind};
use crate::error::{CoreError, ErrorMessage};
use crate::follow::{FollowedPr, RevisionInfo};
use crate::outbox::{OutboxItem, OutboxItemId};
use crate::registry::{Repository, RepositoryId};

use plan::Plan;

/// What the review says overall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

impl From<ReviewEvent> for reviewer_github::ReviewEvent {
    fn from(event: ReviewEvent) -> Self {
        match event {
            ReviewEvent::Comment => reviewer_github::ReviewEvent::Comment,
            ReviewEvent::Approve => reviewer_github::ReviewEvent::Approve,
            ReviewEvent::RequestChanges => reviewer_github::ReviewEvent::RequestChanges,
        }
    }
}

/// A review to publish: the summary (markdown, may be empty) and the event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRequest {
    pub body: String,
    pub event: ReviewEvent,
}

/// How a draft is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewPlacement {
    /// A line thread (W2, `subjectType: LINE`) on `start_line..=end_line` of `side`.
    Line,
    /// A file-level thread (W2, `subjectType: FILE`); for a draft outside the diff, its body
    /// starts with a link to the lines and a quote of them.
    File,
    /// Part of the review summary (W4): the file isn't in the diff, so it can't hold a thread.
    Summary,
}

/// One draft exactly as it will be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewComment {
    pub draft_id: DraftId,
    pub kind: DraftKind,
    pub placement: PreviewPlacement,
    pub path: String,
    /// The draft's lines (`None` for a file-level draft). A [`PreviewPlacement::Line`] thread is
    /// sent on exactly these; for the other placements they're quoted in the body.
    pub side: Option<DiffSide>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// The lines are outside the diff, so it goes out as a file comment with a quote and link.
    pub outside_diff: bool,
    /// Turned into a general PR comment in triage (ticket 16): it goes into the summary.
    pub general: bool,
    /// The markdown sent, quote and permalink included.
    pub body: String,
}

/// Exactly what publishing would send now, worked out from this machine only (works offline).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishPreview {
    pub repository_id: RepositoryId,
    pub number: u64,
    pub event: ReviewEvent,
    /// The commit the review is started at (W1): the pinned head.
    pub commit_oid: String,
    /// The review summary as it will be sent (W4): yours, then any drafts that can only be
    /// general comments.
    pub body: String,
    /// Every draft, in the order it is sent: threads (W2), then those in the summary.
    pub comments: Vec<PreviewComment>,
    /// The PR is yours (by the login R1 last reported): Approve and Request changes aren't
    /// offered.
    pub own_pull_request: bool,
    /// Why publishing would be refused, as far as this machine can tell (drafts waiting for
    /// triage, nothing to send, approving your own PR). GitHub is checked when publishing.
    pub blocked: Option<PublishFailure>,
    /// A review is started and submitted (W1…W4). False when only queued resolve actions and
    /// top-level comments go out.
    pub starts_review: bool,
    /// Queued replies, sent inside the review after its threads (W3), oldest first.
    pub replies: Vec<OutboxItem>,
    /// Queued resolve and unresolve actions, applied once the review is submitted (W7).
    pub resolutions: Vec<PreviewResolution>,
    /// Queued top-level comments, posted once the review is submitted (W8).
    pub top_level_comments: Vec<OutboxItem>,
    /// Queued reactions, sent once the review is submitted (W10).
    pub reactions: Vec<OutboxItem>,
    /// Your pending review on github.com, adopted (ticket 19): publishing replaces it with this
    /// one (W5 before W1), which carries what was imported from it.
    pub adopted_review: Option<AdoptedReview>,
}

/// A published review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedReview {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// The submitted review; `None` when only queued resolve actions and comments went out.
    pub review_id: Option<String>,
    /// The review on GitHub, when GitHub said where (without a review: the last comment posted).
    pub url: Option<String>,
    pub event: ReviewEvent,
    /// Threads posted (W2).
    pub threads: usize,
    /// Drafts deleted because they were published.
    pub drafts_deleted: usize,
    /// Published drafts kept on this machine: edited while publishing (what they say now wasn't
    /// sent), or local storage failed to delete them.
    pub drafts_kept: usize,
    /// Queued replies sent inside the review (W3).
    pub replies: usize,
    /// Queued resolve actions applied (W7), top-level comments posted (W8) and reactions sent
    /// (W10) after it.
    pub resolutions: usize,
    pub top_level_comments: usize,
    pub reactions: usize,
    /// Outbox items that left the outbox because they were sent.
    pub outbox_sent: usize,
    /// What couldn't be sent after the review was submitted (W7, W8), for the user; those items
    /// stay in the outbox.
    pub partial: Option<String>,
}

/// Where a publish is, for "Posting 2/5 comments…".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "camelCase")]
pub enum PublishProgress {
    /// Checking the PR on GitHub (R5, R10).
    Checking,
    /// Uploading the images and videos pasted into what's sent (R2, W11; story 194).
    Uploading,
    /// Starting the pending review (W1).
    Starting,
    /// Deleting your pending review from github.com, which this one replaces (W5, ticket 19).
    Replacing,
    /// Posting comment `index` of `total` (W2), 1-based.
    Posting { index: usize, total: usize },
    /// Posting queued reply `index` of `total` inside the review (W3), 1-based.
    Replying { index: usize, total: usize },
    /// Submitting the review (W4).
    Submitting,
    /// Applying queued resolve action `index` of `total` (W7), 1-based.
    Resolving { index: usize, total: usize },
    /// Posting queued top-level comment `index` of `total` (W8), 1-based.
    Commenting { index: usize, total: usize },
    /// Sending queued reaction `index` of `total` (W10), 1-based.
    Reacting { index: usize, total: usize },
    /// Deleting the pending review after a failure (W5).
    RollingBack,
}

/// Where a PR is on GitHub after it moved away from the pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedTo {
    pub head_oid: String,
    pub base_oid: String,
    pub base_ref_name: String,
    /// The head moved (otherwise the base did).
    pub head_moved: bool,
    /// What the UI calls it: its short head commit, with its base when only the base moved.
    pub name: String,
    /// The recorded revision to move to; `None` until a sync fetches it.
    pub revision: Option<u32>,
}

/// Why a publish didn't happen (or didn't finish). The `Display` text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error("{}", moved_message(*number, moved_to))]
    RevisionMoved { number: u64, moved_to: MovedTo },

    /// Drafts wait for triage after the review moved (ticket 16): the UI offers "Triage".
    #[error("{}", needs_triage_message(*count, pinned))]
    DraftsNeedTriage {
        count: usize,
        /// Short head commit of the pinned revision.
        pinned: String,
    },

    #[error(
        "You can't approve or request changes on your own PR: GitHub doesn't allow it. Publish your review as a comment instead."
    )]
    OwnPullRequest,

    #[error("There's nothing to publish: write a summary or add a comment first.")]
    EmptyReview,

    /// Your pending review on github.com changed since it was imported (ticket 19): new comments
    /// were imported, or it was submitted there. Nothing was sent; the preview needs another look.
    #[error("{message}")]
    PendingReviewChanged { message: String },

    #[error("You're offline. Drafts stay saved; publish once you're back online.")]
    Offline,

    /// A step failed and the pending review was deleted: nothing is left on GitHub.
    #[error("{message}")]
    Failed { message: String },

    /// A step failed and deleting the pending review failed too.
    #[error("{message}")]
    RollbackFailed { message: String },

    /// The submit (W4) may or may not have gone through, and GitHub couldn't be asked which.
    #[error("{message}")]
    Unconfirmed { message: String },

    #[error(transparent)]
    Core(#[from] CoreError),
}

impl PublishError {
    /// A stable, machine-readable kind the UI can branch on.
    pub fn code(&self) -> &'static str {
        match self {
            Self::RevisionMoved { .. } => "revision_moved",
            Self::DraftsNeedTriage { .. } => "drafts_need_triage",
            Self::OwnPullRequest => "own_pull_request",
            Self::EmptyReview => "empty_review",
            Self::PendingReviewChanged { .. } => "pending_review_changed",
            Self::Offline => "offline",
            Self::Failed { .. } => "publish_failed",
            Self::RollbackFailed { .. } => "rollback_failed",
            Self::Unconfirmed { .. } => "publish_unconfirmed",
            Self::Core(error) => error.code(),
        }
    }
}

/// A [`PublishError`] as the UI receives it: an [`ErrorMessage`] (`code`, `message`) with the
/// details the dialog acts on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishFailure {
    pub code: String,
    pub message: String,
    /// Set for `revision_moved`: where the PR is now, for "Move to `f00ba12`".
    pub moved_to: Option<Box<MovedTo>>,
    /// A pending review may be left on GitHub (invisible to others).
    pub pending_review_left: bool,
}

impl From<&PublishError> for PublishFailure {
    fn from(error: &PublishError) -> Self {
        PublishFailure {
            code: error.code().to_owned(),
            message: error.to_string(),
            moved_to: match error {
                PublishError::RevisionMoved { moved_to, .. } => Some(Box::new(moved_to.clone())),
                _ => None,
            },
            pending_review_left: matches!(error, PublishError::RollbackFailed { .. }),
        }
    }
}

impl From<PublishError> for PublishFailure {
    fn from(error: PublishError) -> Self {
        PublishFailure::from(&error)
    }
}

impl From<ErrorMessage> for PublishFailure {
    fn from(error: ErrorMessage) -> Self {
        PublishFailure {
            code: error.code,
            message: error.message,
            moved_to: None,
            pending_review_left: false,
        }
    }
}

type Result<T, E = PublishError> = std::result::Result<T, E>;

/// A followed PR with what publishing needs.
struct Target {
    repository: Repository,
    pr: FollowedPr,
    drafts: Vec<Draft>,
    /// Every recorded revision: general comments link the one they were written on.
    revisions: Vec<RevisionInfo>,
    /// Queued replies, resolve actions, comments and reactions (ticket 18, story 209).
    outbox: Vec<OutboxItem>,
}

impl Target {
    fn repo(&self) -> RepoRef {
        RepoRef::new(&self.repository.owner, &self.repository.name)
    }

    fn pr_ref(&self) -> PrRef {
        self.repo().pr(self.pr.number)
    }

    fn plan(&self, request: &PublishRequest) -> Plan {
        plan::plan(
            &self.repo(),
            &self.pr.pinned_revision,
            &self.revisions,
            self.drafts.clone(),
            self.outbox.clone(),
            request,
        )
    }

    fn is_own(&self, viewer_login: Option<&str>) -> bool {
        match (viewer_login, &self.pr.author) {
            (Some(login), Some(author)) => login.eq_ignore_ascii_case(&author.login),
            _ => false,
        }
    }
}

impl Core {
    /// Exactly what [`Core::publish_review`] would send for `request` now: the threads with their
    /// anchors and bodies, the summary and the event, and what would stop it as far as this
    /// machine can tell. Works offline; nothing reaches GitHub.
    pub fn publish_preview(
        &self,
        repository_id: RepositoryId,
        number: u64,
        request: &PublishRequest,
    ) -> crate::Result<PublishPreview> {
        let target = self.publish_target(repository_id, number)?;
        let plan = target.plan(request);
        let own_pull_request = target.is_own(self.viewer_login()?.as_deref());
        let blocked = self
            .ensure_writable()
            .err()
            .map(|error| PublishFailure::from(&PublishError::Core(error)))
            .or_else(|| {
                local_refusal(&target, &plan, request, own_pull_request)
                    .map(|error| PublishFailure::from(&error))
            });
        Ok(PublishPreview {
            repository_id,
            number,
            event: request.event,
            commit_oid: plan.commit_oid,
            body: plan.body,
            comments: plan.comments,
            own_pull_request,
            blocked,
            starts_review: plan.review,
            replies: plan.outbox.replies,
            resolutions: plan.outbox.resolutions,
            top_level_comments: plan.outbox.comments,
            reactions: plan.outbox.reactions,
            adopted_review: self.adopted_review(repository_id, number)?,
        })
    }

    /// Publishes every draft of a followed PR as one review: see the module docs. The caller
    /// syncs the PR afterwards so the new threads show.
    pub fn publish_review(
        &self,
        repository_id: RepositoryId,
        number: u64,
        request: &PublishRequest,
    ) -> Result<PublishedReview> {
        self.publish_review_with_progress(repository_id, number, request, &mut |_| {})
    }

    /// [`Core::publish_review`], reporting each step to `progress` as it starts.
    pub fn publish_review_with_progress(
        &self,
        repository_id: RepositoryId,
        number: u64,
        request: &PublishRequest,
        progress: &mut dyn FnMut(PublishProgress),
    ) -> Result<PublishedReview> {
        // Read-only credentials can't write: refuse before anything is sent (ticket 31).
        self.ensure_writable()?;
        // One publish at a time: a second "Publish" waits, then finds the drafts gone.
        let _publishing = self
            .publish_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let target = self.publish_target(repository_id, number)?;
        let plan = target.plan(request);
        let stored_login = self.viewer_login()?;
        if let Some(refusal) = local_refusal(
            &target,
            &plan,
            request,
            target.is_own(stored_login.as_deref()),
        ) {
            return Err(refusal);
        }

        let pr = target.pr_ref();
        let _audit = audit::scope(&target.repository.full_name, number);
        progress(PublishProgress::Checking);
        let snapshot = self.remote_snapshot(&pr)?;
        // Images and videos pasted into what's sent go up first (story 194): nothing else is
        // written until GitHub has them.
        let mut plan = plan;
        self.upload_plan_attachments(&target.repository, &mut plan, &mut *progress)?;
        // Sends queued resolve actions and comments after the review (ticket 18).
        let mut sender = self.outbox_sender(repository_id, number, &pr)?;

        // Only queued resolve actions and comments: no review to start, so neither the pinned
        // revision nor a pending review matters.
        let mut submitted = None;
        if plan.review {
            self.check_revision(&target, &snapshot)?;
            if stored_login.is_none() && request.event != ReviewEvent::Comment {
                // Never asked yet (R1): ask now, since GitHub refuses these on your own PR.
                let viewer = self
                    .github
                    .viewer()
                    .map_err(|error| refused("check your GitHub login", &error))?;
                let _ = self.remember_viewer_login(&viewer.login);
                if target.is_own(Some(&viewer.login)) {
                    return Err(PublishError::OwnPullRequest);
                }
            }
            let planned = (
                plan.drafts.iter().map(|draft| draft.id).collect::<Vec<_>>(),
                plan.outbox
                    .items
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
            );
            let replaced =
                self.clear_leftover_review(repository_id, &pr, &planned, &mut *progress)?;

            let mut run = Run {
                github: self.github.as_ref(),
                pr: &pr,
                review_id: None,
                threads_posted: Vec::new(),
                replies_posted: Vec::new(),
                progress: &mut *progress,
            };
            // Once the adopted review was deleted, a failure says its comments are still here.
            let published = run.publish(&snapshot.id, &plan, request);
            submitted = Some(published.map_err(|error| match &replaced {
                Some(replaced) => replaced.note(error),
                None => error,
            })?);
        }

        let published: Vec<&Draft> = plan.drafts.iter().collect();
        let drafts_deleted = self.delete_published_drafts(&published).unwrap_or(0);

        // What can only follow the review: queued resolve actions (W7) and comments (W8).
        let after = outbox::send_after_review(&mut sender, &snapshot.id, &plan.outbox, progress);
        // What GitHub says the reacted comments carry now shows at once (best effort: the next
        // sync catches up anyway).
        for reactions in &after.reacted {
            let _ = self.save_reactions(repository_id, number, reactions);
        }
        if submitted.is_none()
            && let Some(message) = outbox::nothing_sent(number, &after)
        {
            return Err(PublishError::Failed { message });
        }
        let outbox_sent = self
            .settle_outbox(&outbox::settled(&plan.outbox, &after))
            .unwrap_or(0);
        let review = submitted.is_some();
        let (review_id, url) = match submitted {
            Some(submitted) => (Some(submitted.review_id), submitted.url),
            None => (None, after.url.clone()),
        };
        Ok(PublishedReview {
            repository_id,
            number,
            review_id,
            url,
            event: request.event,
            threads: plan.threads.len(),
            drafts_deleted,
            drafts_kept: published.len() - drafts_deleted,
            replies: if review { plan.outbox.replies.len() } else { 0 },
            resolutions: after.resolved,
            top_level_comments: after.commented,
            reactions: after.reacted.len(),
            outbox_sent,
            partial: outbox::partial(review, &after),
        })
    }

    /// Uploads the files waiting on this Mac that the plan's bodies link, and links GitHub's
    /// copies instead ([`Core::upload_local_attachments`]).
    fn upload_plan_attachments(
        &self,
        repository: &Repository,
        plan: &mut Plan,
        progress: &mut dyn FnMut(PublishProgress),
    ) -> crate::Result<()> {
        let mut bodies: Vec<&mut String> = vec![&mut plan.body];
        bodies.extend(plan.threads.iter_mut().map(|thread| &mut thread.body));
        bodies.extend(
            plan.outbox
                .replies
                .iter_mut()
                .chain(plan.outbox.comments.iter_mut())
                .filter_map(|item| item.body.as_mut()),
        );
        if bodies.iter().any(|body| body.contains(LOCAL_LINK)) {
            progress(PublishProgress::Uploading);
        }
        self.upload_local_attachments(repository, &mut bodies)?;
        Ok(())
    }

    fn publish_target(&self, repository_id: RepositoryId, number: u64) -> crate::Result<Target> {
        let pr = self.followed_pull_request(repository_id, number)?;
        let repository = self.repository(repository_id)?;
        let drafts = self.pull_request_drafts(repository_id, number)?;
        let revisions = self.pull_request_revisions(repository_id, number)?;
        let outbox = self.pull_request_outbox(repository_id, number)?;
        Ok(Target {
            repository,
            pr,
            drafts,
            revisions,
            outbox,
        })
    }

    /// R5 for one PR.
    fn remote_snapshot(&self, pr: &PrRef) -> Result<PrSnapshot> {
        let polls = self
            .github
            .poll_pull_requests(std::slice::from_ref(pr))
            .map_err(|error| refused("check the PR on GitHub", &error))?;
        polls
            .into_iter()
            .next()
            .and_then(|poll| poll.snapshot)
            .ok_or_else(|| {
                PublishError::Core(CoreError::GitHub {
                    message: format!(
                        "GitHub doesn't show PR #{} of {} any more: it was deleted, or your `gh` login lost access to it. Your drafts are kept.",
                        pr.number, pr.repo
                    ),
                })
            })
    }

    /// Refuses when the PR on GitHub isn't at the pinned revision any more.
    fn check_revision(&self, target: &Target, remote: &PrSnapshot) -> Result<()> {
        let pinned = &target.pr.pinned_revision;
        let head_moved = !remote.head_ref_oid.eq_ignore_ascii_case(&pinned.head_oid);
        let retargeted = remote.base_ref_name != pinned.base_ref_name;
        let base_moved = !head_moved
            && !retargeted
            && !remote.base_ref_oid.eq_ignore_ascii_case(&pinned.base_oid)
            && !self.same_merge_base(target, &remote.base_ref_oid);
        if !(head_moved || retargeted || base_moved) {
            return Ok(());
        }
        let revisions = self.pull_request_revisions(target.pr.repository_id, target.pr.number)?;
        // The newest recorded revision that is where the PR is now (a sync may have fetched it).
        let recorded = revisions.iter().rev().find(|revision| {
            revision.number != pinned.number
                && revision.head_oid.eq_ignore_ascii_case(&remote.head_ref_oid)
                && revision.base_ref_name == remote.base_ref_name
                && (head_moved || revision.merge_base_oid != pinned.merge_base_oid || retargeted)
        });
        let name = if head_moved {
            short(&remote.head_ref_oid).to_owned()
        } else {
            let base = recorded.map_or(remote.base_ref_oid.as_str(), |r| r.merge_base_oid.as_str());
            format!("{} · base {}", short(&remote.head_ref_oid), short(base))
        };
        Err(PublishError::RevisionMoved {
            number: target.pr.number,
            moved_to: MovedTo {
                head_oid: remote.head_ref_oid.clone(),
                base_oid: remote.base_ref_oid.clone(),
                base_ref_name: remote.base_ref_name.clone(),
                head_moved,
                name,
                revision: recorded.map(|revision| revision.number),
            },
        })
    }

    /// Whether the PR's base moving to `base` left the merge base (and so the diff) as pinned.
    /// False when that can't be told locally (the commit isn't in the clone yet).
    fn same_merge_base(&self, target: &Target, base: &str) -> bool {
        let pinned = &target.pr.pinned_revision;
        let check = || -> Option<bool> {
            let repo = self.open_git_repo_of(&target.repository).ok()?;
            let base = reviewer_git::Oid::new(base).ok()?;
            let head = reviewer_git::Oid::new(&pinned.head_oid).ok()?;
            if !repo.has_commit(&base).ok()? {
                return None;
            }
            let merge_base = repo.merge_base(&base, &head).ok()?;
            Some(
                merge_base
                    .as_str()
                    .eq_ignore_ascii_case(&pinned.merge_base_oid),
            )
        };
        check().unwrap_or(false)
    }

    /// R10 before W1: GitHub allows one pending review per PR. A leftover of an earlier publish
    /// from this app is deleted (W5). Otherwise ticket 19 takes over ([`crate::adopt`]): one you
    /// started on github.com is adopted and deleted (W5) so that this review replaces it, carrying
    /// what was imported from it. `planned` holds the drafts and outbox items this publish sends.
    fn clear_leftover_review(
        &self,
        repository_id: RepositoryId,
        pr: &PrRef,
        planned: &(Vec<DraftId>, Vec<OutboxItemId>),
        progress: &mut dyn FnMut(PublishProgress),
    ) -> Result<Option<ReplacedReview>> {
        let number = pr.number;
        let pending = self
            .github
            .pending_review(pr)
            .map_err(|error| refused("check for a pending review on GitHub", &error))?;
        let leftover = match &pending {
            Some(pending) => self
                .store
                .with(|conn| audit::started_here(conn, &pending.id))?,
            None => false,
        };
        let Some(pending) = pending.as_ref().filter(|_| leftover) else {
            return self.replace_adopted_review(
                repository_id,
                pr,
                pending.as_ref(),
                planned,
                progress,
            );
        };
        delete_pending(self.github.as_ref(), pr, &pending.id).map_err(|error| {
            PublishError::Failed {
                message: format!(
                    "A pending review left on #{number} by an earlier publish couldn't be removed ({error}). Nothing new was sent, and your drafts are kept: try again in a moment."
                ),
            }
        })?;
        Ok(None)
    }
}

/// Refusals this machine can tell on its own (the preview shows them too).
fn local_refusal(
    target: &Target,
    plan: &Plan,
    request: &PublishRequest,
    own_pull_request: bool,
) -> Option<PublishError> {
    // Every draft that isn't on the pinned revision (and isn't a general comment) waits for
    // triage: moving re-anchors the rest.
    let waiting = target
        .drafts
        .iter()
        .filter(|draft| draft.needs_triage)
        .count();
    if waiting > 0 {
        return Some(PublishError::DraftsNeedTriage {
            count: waiting,
            pinned: short(&target.pr.pinned_revision.head_oid).to_owned(),
        });
    }
    if own_pull_request && request.event != ReviewEvent::Comment {
        return Some(PublishError::OwnPullRequest);
    }
    // A review needs something in it unless it approves; without one, queued resolve actions
    // and comments still go out on their own (but Request changes needs a review).
    let review_content =
        !plan.threads.is_empty() || !plan.outbox.replies.is_empty() || !plan.body.trim().is_empty();
    if !review_content
        && request.event != ReviewEvent::Approve
        && (request.event == ReviewEvent::RequestChanges || !plan.outbox.after_review())
    {
        return Some(PublishError::EmptyReview);
    }
    None
}

/// The staged writes of one publish, and what it has created so far (for the rollback).
struct Run<'a> {
    github: &'a (dyn GitHub + Send + Sync),
    pr: &'a PrRef,
    /// The pending review, once W1 answered (or R10 found it).
    review_id: Option<String>,
    /// Threads created so far, so a reconciliation never takes one for another.
    threads_posted: Vec<String>,
    /// Queued replies posted so far (W3), likewise.
    replies_posted: Vec<String>,
    progress: &'a mut dyn FnMut(PublishProgress),
}

/// A step that failed: what it was doing, and GitHub's answer.
struct StepFailure {
    step: String,
    error: GitHubError,
    /// It was W4, whose answer may have been lost after the review went through.
    submitting: bool,
}

/// What W4 gave back.
struct Submitted {
    review_id: String,
    url: Option<String>,
}

impl Run<'_> {
    fn publish(
        &mut self,
        pull_request_id: &str,
        plan: &Plan,
        request: &PublishRequest,
    ) -> Result<Submitted> {
        match self.stage(pull_request_id, plan, request) {
            Ok(submitted) => Ok(submitted),
            Err(Staged::Failed(failure)) => Err(self.roll_back(*failure)),
            Err(Staged::Unconfirmed(message)) => Err(PublishError::Unconfirmed { message }),
        }
    }

    fn stage(
        &mut self,
        pull_request_id: &str,
        plan: &Plan,
        request: &PublishRequest,
    ) -> Result<Submitted, Staged> {
        (self.progress)(PublishProgress::Starting);
        let review_id = self.start(pull_request_id, &plan.commit_oid)?;

        let total = plan.threads.len();
        for (index, thread) in plan.threads.iter().enumerate() {
            (self.progress)(PublishProgress::Posting {
                index: index + 1,
                total,
            });
            let input = AddReviewThread {
                review_id: review_id.clone(),
                path: thread.path.clone(),
                body: thread.body.clone(),
                anchor: thread.anchor.clone(),
            };
            let step = format!("posting comment {} of {total}", index + 1);
            let thread_id = self.add_thread(&input, &step)?;
            self.threads_posted.push(thread_id);
        }

        // Queued replies (ticket 18), inside the review after its threads.
        self.add_replies(&review_id, &plan.outbox.replies)?;

        (self.progress)(PublishProgress::Submitting);
        self.submit(&SubmitReview {
            review_id,
            event: request.event.into(),
            body: plan.body.clone(),
        })
    }

    /// W1, retried once on a retryable failure unless R10 shows the first attempt landed.
    fn start(&mut self, pull_request_id: &str, commit_oid: &str) -> Result<String, Staged> {
        let step = "starting the review";
        let input = StartReview {
            pull_request_id: pull_request_id.to_owned(),
            commit_oid: commit_oid.to_owned(),
        };
        let started = match self.github.start_review(&input) {
            Ok(started) => Ok(started.review_id),
            Err(error) if error.is_retryable() => match self.github.pending_review(self.pr) {
                // There was none before W1, so this one is ours: the answer was lost.
                Ok(Some(pending)) => Ok(pending.id),
                Ok(None) => self
                    .github
                    .start_review(&input)
                    .map(|started| started.review_id),
                Err(_) => Err(error),
            },
            Err(error) => Err(error),
        };
        match started {
            Ok(review_id) => {
                self.review_id = Some(review_id.clone());
                Ok(review_id)
            }
            Err(error) => Err(Staged::failed(step, error)),
        }
    }

    /// W2, retried once on a retryable failure unless R10 shows the first attempt landed.
    fn add_thread(&mut self, input: &AddReviewThread, step: &str) -> Result<String, Staged> {
        let error = match self.github.add_review_thread(input) {
            Ok(created) => return Ok(created.thread_id),
            Err(error) if error.is_retryable() => error,
            Err(error) => return Err(Staged::failed(step, error)),
        };
        match self.github.pending_review(self.pr) {
            Ok(Some(pending)) if pending.id == input.review_id => {
                if let Some(thread_id) = self.landed_thread(&pending, input) {
                    return Ok(thread_id);
                }
                self.github
                    .add_review_thread(input)
                    .map(|created| created.thread_id)
                    .map_err(|error| Staged::failed(step, error))
            }
            // The review is gone, or GitHub can't be asked: don't risk a duplicate.
            _ => Err(Staged::failed(step, error)),
        }
    }

    /// A thread of the pending review that matches `input` and isn't one posted before: the
    /// first attempt landed and only its answer was lost.
    fn landed_thread(&self, pending: &PendingReview, input: &AddReviewThread) -> Option<String> {
        let (subject, line) = match input.anchor.normalized() {
            ThreadAnchor::Line { line, .. } => (ThreadSubject::Line, Some(line)),
            ThreadAnchor::File => (ThreadSubject::File, None),
        };
        pending
            .new_threads()
            .find(|thread| {
                !self.threads_posted.contains(&thread.id)
                    && thread.path == input.path
                    && thread.subject == subject
                    && (line.is_none() || thread.line == line || thread.original_line == line)
                    && thread
                        .comments
                        .first()
                        .is_some_and(|c| c.body.trim() == input.body.trim())
            })
            .map(|thread| thread.id.clone())
    }

    /// W4. A retryable failure is checked first: if the review is no longer pending it went
    /// through (R8 confirms it); if it still is, W4 is retried once.
    fn submit(&mut self, input: &SubmitReview) -> Result<Submitted, Staged> {
        let error = match self.github.submit_review(input) {
            Ok(submitted) => {
                return Ok(Submitted {
                    review_id: submitted.review_id,
                    url: submitted.url,
                });
            }
            Err(error) if error.is_retryable() => error,
            Err(error) => return Err(Staged::submit_failed(error)),
        };
        match self.github.pending_review(self.pr) {
            Ok(Some(pending)) if pending.id == input.review_id => self
                .github
                .submit_review(input)
                .map(|submitted| Submitted {
                    review_id: submitted.review_id,
                    url: submitted.url,
                })
                .map_err(Staged::submit_failed),
            Ok(_) => {
                // Not pending any more: submitted with its answer lost, or deleted on GitHub.
                let submitted = self.github.reviews(self.pr).ok().and_then(|reviews| {
                    reviews.into_iter().find(|review| {
                        review.id == input.review_id && review.state != GitHubReviewState::Pending
                    })
                });
                match submitted {
                    Some(review) => Ok(Submitted {
                        review_id: review.id,
                        url: Some(review.url),
                    }),
                    None => Err(Staged::Unconfirmed(format!(
                        "GitHub stopped answering while submitting your review on #{} ({error}), and Reviewer couldn't confirm whether it went through. Check the PR on GitHub before publishing again; your drafts are kept.",
                        self.pr.number
                    ))),
                }
            }
            // Can't tell: deleting the pending review either works (it wasn't submitted) or
            // fails (it was, or GitHub is still unreachable).
            Err(_) => Err(Staged::submit_failed(error)),
        }
    }

    /// W5 after a failed step, so nothing is left visible; the error says how it ended.
    fn roll_back(&mut self, failure: StepFailure) -> PublishError {
        (self.progress)(PublishProgress::RollingBack);
        let what = format!(
            "Couldn't publish your review on #{}: {} failed ({}).",
            self.pr.number, failure.step, failure.error
        );
        let review_id = match &self.review_id {
            Some(id) => Some(id.clone()),
            // W1 failed: an attempt may still have landed. None existed before, so any pending
            // review now is ours.
            None => match self.github.pending_review(self.pr) {
                Ok(pending) => pending.map(|pending| pending.id),
                Err(error) => {
                    return PublishError::RollbackFailed {
                        message: format!(
                            "{what} Reviewer couldn't check whether a pending review was started ({error}). A pending review may be left on GitHub; it's invisible to others, and you can discard it on the PR's page. Your drafts are kept."
                        ),
                    };
                }
            },
        };
        let Some(review_id) = review_id else {
            return PublishError::Failed {
                message: format!(
                    "{what} Nothing was left on GitHub, and your drafts are kept: publish again when you're ready."
                ),
            };
        };
        let deleted = if failure.submitting {
            // Not pending any more could mean submitted here: only W5's own answer counts.
            retry_once(|| {
                self.github.delete_review(&DeleteReview {
                    review_id: review_id.clone(),
                })
            })
        } else {
            delete_pending(self.github, self.pr, &review_id)
        };
        match deleted {
            Ok(()) => PublishError::Failed {
                message: format!(
                    "{what} The half-made review was deleted, so nothing is left on GitHub, and your drafts are kept: publish again when you're ready."
                ),
            },
            // A submit whose answer was lost may have gone through, and then it can't be
            // deleted: say that it's unknown rather than that something is pending.
            Err(error) if failure.submitting => PublishError::Unconfirmed {
                message: format!(
                    "{what} Reviewer couldn't confirm whether it went through, nor remove it ({error}). Check #{} on GitHub before publishing again; your drafts are kept.",
                    self.pr.number
                ),
            },
            Err(error) => PublishError::RollbackFailed {
                message: format!(
                    "{what} Deleting the half-made review failed too ({error}), so a pending review may be left on GitHub; it's invisible to others. Your drafts are kept, and Reviewer removes it before your next publish."
                ),
            },
        }
    }
}

/// How the staged writes ended, short of success.
enum Staged {
    /// Roll back. (Boxed: a GitHub error can carry a JSON value, which makes it large.)
    Failed(Box<StepFailure>),
    /// W4's outcome is unknown and GitHub says the review isn't pending: don't touch it.
    Unconfirmed(String),
}

impl Staged {
    fn failed(step: &str, error: GitHubError) -> Self {
        Staged::Failed(Box::new(StepFailure {
            step: step.to_owned(),
            error,
            submitting: false,
        }))
    }

    fn submit_failed(error: GitHubError) -> Self {
        Staged::Failed(Box::new(StepFailure {
            step: "submitting the review".to_owned(),
            error,
            submitting: true,
        }))
    }
}

/// W5 for a pending review, retried once. When GitHub's answer is an error, R10 tells whether
/// the review is gone anyway (an answer lost after the delete went through).
pub(crate) fn delete_pending(
    github: &(dyn GitHub + Send + Sync),
    pr: &PrRef,
    review_id: &str,
) -> reviewer_github::Result<()> {
    let input = DeleteReview {
        review_id: review_id.to_owned(),
    };
    let error = match retry_once(|| github.delete_review(&input)) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    match github.pending_review(pr) {
        Ok(pending)
            if pending
                .as_ref()
                .is_none_or(|pending| pending.id != review_id) =>
        {
            Ok(())
        }
        _ => Err(error),
    }
}

/// A write, retried once when GitHub's failure is retryable (only for writes that are safe to
/// repeat, like W5).
fn retry_once<T>(write: impl Fn() -> reviewer_github::Result<T>) -> reviewer_github::Result<T> {
    match write() {
        Err(error) if error.is_retryable() => write(),
        other => other,
    }
}

/// A read before any write failed: offline, or a reason for the user.
fn refused(action: &str, error: &GitHubError) -> PublishError {
    if error.is_offline() {
        PublishError::Offline
    } else {
        PublishError::Core(crate::github::github_failure(action, error))
    }
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn moved_message(number: u64, moved_to: &MovedTo) -> String {
    let fetched = if moved_to.revision.is_some() {
        ""
    } else {
        " Sync to fetch it first."
    };
    if moved_to.head_moved {
        format!(
            "#{number} moved to `{}` since you drafted. Move to it first.{fetched}",
            moved_to.name
        )
    } else {
        // The base branch's tip moved in a way that changes the diff, or the PR was retargeted.
        format!(
            "The base of #{number} (`{}`) moved since you drafted: it's revision `{}` now. Move to it first.{fetched}",
            moved_to.base_ref_name, moved_to.name
        )
    }
}

fn needs_triage_message(count: usize, pinned: &str) -> String {
    let (drafts, they, their, them) = if count == 1 {
        ("1 draft needs".to_owned(), "it", "its", "it")
    } else {
        (format!("{count} drafts need"), "they", "their", "them")
    };
    format!(
        "{drafts} triage: {they} couldn't be carried over to revision `{pinned}` on {their} own. Confirm, move, dismiss or turn {them} into a PR comment first, then publish."
    )
}
