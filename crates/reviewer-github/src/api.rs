//! The typed GitHub API: one method per catalog operation. Implemented by [`crate::Client`]
//! (real GitHub through a [`crate::Transport`]) and [`crate::fake::FakeGitHub`] (tests).

use serde::{Deserialize, Serialize};

use crate::attachments::AttachmentLink;
use crate::catalog::OperationId;
use crate::error::{Error, Result};
use crate::types::*;

/// Every method is one catalog operation; the doc comment names it. Methods take `&self` so
/// one instance can be shared across threads (`Client<GhTransport>` and `FakeGitHub` are both
/// `Send + Sync`).
pub trait GitHub {
    /// R1: the logged-in account.
    fn viewer(&self) -> Result<Viewer>;
    /// R2: node id, default branch and the viewer's permission.
    fn repository(&self, repo: &RepoRef) -> Result<RepositoryInfo>;
    /// R3: every open PR (paginated).
    fn open_pull_requests(&self, repo: &RepoRef) -> Result<Vec<PullRequestSummary>>;
    /// R4: open PRs matching a viewer-relative filter (paginated).
    fn search_pull_requests(
        &self,
        repo: &RepoRef,
        filter: SearchFilter,
    ) -> Result<Vec<PullRequestSummary>>;
    /// R5: one aliased query for all `prs`; results come back in request order.
    fn poll_pull_requests(&self, prs: &[PrRef]) -> Result<Vec<PrPoll>>;
    /// R6.
    fn pull_request_details(&self, pr: &PrRef) -> Result<PullRequestDetails>;
    /// R7: all threads with all comments (both levels paginated).
    fn review_threads(&self, pr: &PrRef) -> Result<Vec<ReviewThread>>;
    /// R8 (paginated).
    fn reviews(&self, pr: &PrRef) -> Result<Vec<Review>>;
    /// R9 (paginated).
    fn conversation_comments(&self, pr: &PrRef) -> Result<Vec<ConversationComment>>;
    /// R10: the viewer's pending review, with the threads it touches.
    fn pending_review(&self, pr: &PrRef) -> Result<Option<PendingReview>>;
    /// R11: one aliased query for all `prs`; results come back in request order.
    fn ci_status(&self, prs: &[PrRef]) -> Result<Vec<CiStatus>>;
    /// R12: everyone who can be assigned to the repository's PRs (paginated).
    fn assignable_users(&self, repo: &RepoRef) -> Result<Vec<AssignableUser>>;
    /// R13: signed links (valid a few minutes) to the images and videos in the bodies of
    /// `subjects`: node ids of conversation comments, reviews, review comments or PRs. Each key
    /// once; subjects that no longer resolve are skipped. Asks in chunks of
    /// [`crate::queries::MAX_NODES`].
    fn attachment_links(&self, subjects: &[String]) -> Result<Vec<AttachmentLink>>;

    /// W1.
    fn start_review(&self, input: &StartReview) -> Result<StartedReview>;
    /// W2.
    fn add_review_thread(&self, input: &AddReviewThread) -> Result<CreatedThread>;
    /// W3.
    fn add_review_reply(&self, input: &AddReviewReply) -> Result<CreatedComment>;
    /// W4.
    fn submit_review(&self, input: &SubmitReview) -> Result<SubmittedReview>;
    /// W5.
    fn delete_review(&self, input: &DeleteReview) -> Result<()>;
    /// W6.
    fn reply_now(&self, input: &ReplyNow) -> Result<CreatedComment>;
    /// W7.
    fn set_thread_resolved(&self, input: &SetThreadResolved) -> Result<ThreadResolution>;
    /// W8.
    fn add_pr_comment(&self, input: &AddPrComment) -> Result<CreatedComment>;
    /// W9.
    fn set_assigned(&self, input: &SetAssigned) -> Result<Assignment>;
    /// W10.
    fn set_reaction(&self, input: &SetReaction) -> Result<Reactions>;
    /// W11: uploads `bytes` (`input` describes them) and returns the link a comment shows it by.
    fn upload_attachment(
        &self,
        input: &UploadAttachment,
        bytes: &[u8],
    ) -> Result<UploadedAttachment>;
}

/// A write, as passed to the [`WriteObserver`] and recorded by the fake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriteRequest {
    StartReview(StartReview),
    AddReviewThread(AddReviewThread),
    AddReviewReply(AddReviewReply),
    SubmitReview(SubmitReview),
    DeleteReview(DeleteReview),
    ReplyNow(ReplyNow),
    SetThreadResolved(SetThreadResolved),
    AddPrComment(AddPrComment),
    SetAssigned(SetAssigned),
    SetReaction(SetReaction),
    UploadAttachment(UploadAttachment),
}

impl WriteRequest {
    pub fn operation(&self) -> OperationId {
        match self {
            WriteRequest::StartReview(_) => OperationId::W1,
            WriteRequest::AddReviewThread(_) => OperationId::W2,
            WriteRequest::AddReviewReply(_) => OperationId::W3,
            WriteRequest::SubmitReview(_) => OperationId::W4,
            WriteRequest::DeleteReview(_) => OperationId::W5,
            WriteRequest::ReplyNow(_) => OperationId::W6,
            WriteRequest::SetThreadResolved(_) => OperationId::W7,
            WriteRequest::AddPrComment(_) => OperationId::W8,
            WriteRequest::SetAssigned(_) => OperationId::W9,
            WriteRequest::SetReaction(_) => OperationId::W10,
            WriteRequest::UploadAttachment(_) => OperationId::W11,
        }
    }
}

/// What a write produced: the node id it created or changed (review, thread, comment or PR).
pub type WriteOutcome<'a> = std::result::Result<&'a str, &'a Error>;

/// Called once per write attempt, after GitHub answered (or failed). `reviewer-core` installs
/// one to keep the audit log.
pub trait WriteObserver: Send + Sync {
    fn on_write(&self, request: &WriteRequest, outcome: WriteOutcome<'_>);
}

impl<F> WriteObserver for F
where
    F: Fn(&WriteRequest, WriteOutcome<'_>) + Send + Sync,
{
    fn on_write(&self, request: &WriteRequest, outcome: WriteOutcome<'_>) {
        self(request, outcome)
    }
}
