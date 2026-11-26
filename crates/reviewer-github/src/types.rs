//! Typed inputs and outputs of the catalog operations. Timestamps are GitHub's RFC 3339 UTC
//! strings (`2026-01-02T03:04:05Z`), which sort correctly as text. Ids are GraphQL node ids.

use std::fmt;

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------------------------
// References

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        RepoRef {
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// Parses `owner/name`.
    pub fn parse(name_with_owner: &str) -> Option<Self> {
        let (owner, name) = name_with_owner.split_once('/')?;
        (!owner.is_empty() && !name.is_empty() && !name.contains('/'))
            .then(|| RepoRef::new(owner, name))
    }

    pub fn pr(&self, number: u64) -> PrRef {
        PrRef {
            repo: self.clone(),
            number,
        }
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrRef {
    pub repo: RepoRef,
    pub number: u64,
}

impl PrRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>, number: u64) -> Self {
        PrRef {
            repo: RepoRef::new(owner, name),
            number,
        }
    }
}

impl fmt::Display for PrRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo, self.number)
    }
}

// ---------------------------------------------------------------------------------------------
// Shared

/// A comment or PR author. `None` where GitHub reports a deleted account ("ghost").
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Author {
    pub login: String,
    /// `__typename == "Bot"`, or a login ending in `[bot]` (as REST and some payloads spell it).
    pub is_bot: bool,
}

impl Author {
    pub fn user(login: impl Into<String>) -> Self {
        Author {
            login: login.into(),
            is_bot: false,
        }
    }

    pub fn bot(login: impl Into<String>) -> Self {
        Author {
            login: login.into(),
            is_bot: true,
        }
    }

    pub(crate) fn from_actor(typename: Option<&str>, login: &str) -> Self {
        Author {
            login: login.to_owned(),
            is_bot: typename == Some("Bot") || login.ends_with("[bot]"),
        }
    }
}

impl From<&str> for Author {
    fn from(login: &str) -> Self {
        Author::from_actor(None, login)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiffSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

// ---------------------------------------------------------------------------------------------
// R1, R2

/// R1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewer {
    pub login: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Permission {
    Admin,
    Maintain,
    Write,
    Moderate,
    Triage,
    Read,
    #[serde(other)]
    Unknown,
}

impl Permission {
    /// Whether this level may submit reviews that count (anyone who can read may comment).
    pub fn can_write(self) -> bool {
        matches!(
            self,
            Permission::Admin | Permission::Maintain | Permission::Write
        )
    }
}

/// R2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryInfo {
    pub id: String,
    /// The numeric id REST and uploads use (`None` when GitHub didn't say).
    pub database_id: Option<u64>,
    /// The canonical `owner/name` (GitHub follows renames).
    pub repo: RepoRef,
    /// `None` for an empty repository.
    pub default_branch: Option<String>,
    pub viewer_permission: Option<Permission>,
    pub is_private: bool,
    pub is_fork: bool,
    pub url: String,
}

// ---------------------------------------------------------------------------------------------
// R3, R4

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RequestedReviewer {
    User { login: String },
    Bot { login: String },
    Team { organization: String, slug: String },
}

/// The pixel size of the avatars the PR list asks for (`avatarUrl(size: 64)`): sharp at the
/// 16–24 point sizes the UI draws them at, on Retina screens.
pub const AVATAR_SIZE: u32 = 64;

/// Someone assigned to a PR (R3). Assignees are always users.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Assignee {
    pub login: String,
    /// Their profile name, when they have one.
    #[serde(default)]
    pub name: Option<String>,
    /// Their [`AVATAR_SIZE`]-pixel avatar on GitHub's avatar CDN.
    pub avatar_url: Option<String>,
}

/// A reviewer's latest approval or change request on a PR (`latestOpinionatedReviews`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReviewVerdict {
    pub login: String,
    /// Their profile name (users only, when they have one).
    pub name: Option<String>,
    /// Their [`AVATAR_SIZE`]-pixel avatar.
    pub avatar_url: Option<String>,
    /// [`ReviewState::Approved`] or [`ReviewState::ChangesRequested`].
    pub state: ReviewState,
}

/// Whether a PR's branch merges into its base without conflicts, as GitHub last worked it out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    /// Not worked out yet (GitHub computes it in the background after a push).
    #[default]
    Unknown,
}

/// One row of the PR list (R3, R4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    pub id: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: Option<Author>,
    /// The author's [`AVATAR_SIZE`]-pixel avatar.
    pub author_avatar_url: Option<String>,
    /// The author's full name, when their GitHub profile has one (users only, not bots).
    #[serde(default)]
    pub author_name: Option<String>,
    pub is_draft: bool,
    pub state: PrState,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    /// True when the head branch lives in a fork.
    pub is_cross_repository: bool,
    pub head_repository_owner: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Up to the first 25 pending review requests.
    pub review_requests: Vec<RequestedReviewer>,
    /// Up to the first 10 assignees (GitHub allows at most 10).
    pub assignees: Vec<Assignee>,
    /// Where it stands with its reviewers.
    #[serde(default)]
    pub review_status: ReviewStatus,
    /// GitHub still requires a review before it can be merged (`reviewDecision` REVIEW_REQUIRED:
    /// another approval, a code owner's, or one after the latest push), approved or not.
    #[serde(default)]
    pub review_required: bool,
    /// Each reviewer's latest approval or change request, in GitHub's order (up to 20).
    #[serde(default)]
    pub latest_reviews: Vec<ReviewVerdict>,
    /// Lines added and deleted, and files changed, in the PR's diff.
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub changed_files: u64,
    #[serde(default)]
    pub mergeable: Mergeable,
}

/// R4 filters. The search always adds `repo:<owner>/<name> is:pr is:open`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchFilter {
    /// `review-requested:@me`: direct requests and requests to any team the viewer is on.
    /// (`user-review-requested:@me` would drop the team requests.)
    ReviewRequested,
    /// `involves:@me`: author, assignee, mentioned or commenter.
    InvolvesMe,
    /// `author:@me`.
    Mine,
}

impl SearchFilter {
    pub fn qualifier(self) -> &'static str {
        match self {
            SearchFilter::ReviewRequested => "review-requested:@me",
            SearchFilter::InvolvesMe => "involves:@me",
            SearchFilter::Mine => "author:@me",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R5

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationCounts {
    /// GitHub's `totalCommentsCount`: conversation comments plus review comments.
    pub total_comments: u64,
    pub conversation_comments: u64,
    pub reviews: u64,
    pub review_threads: u64,
}

/// The cheap per-PR state the background poll compares against the stored one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSnapshot {
    pub id: String,
    pub state: PrState,
    pub is_draft: bool,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    pub updated_at: String,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub counts: ConversationCounts,
}

/// R5 result for one requested PR, in request order. `snapshot` is `None` when the PR (or its
/// repository) no longer resolves or isn't visible to the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrPoll {
    pub pr: PrRef,
    pub snapshot: Option<PrSnapshot>,
}

// ---------------------------------------------------------------------------------------------
// R6

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    pub color: String,
}

/// Where a PR stands with its reviewers (in every PR summary: R2, R3, R6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewStatus {
    /// No approval yet.
    #[default]
    Waiting,
    ChangesRequested,
    Approved,
}

impl ReviewStatus {
    /// GitHub's `reviewDecision` when it is APPROVED or CHANGES_REQUESTED. Otherwise (null when
    /// the base branch requires no reviews, REVIEW_REQUIRED when its protection wants more than
    /// it has: another approval, a code owner's, or one after the latest push) the latest
    /// approval or change request of each reviewer (`latestOpinionatedReviews`): any change
    /// request wins, then any approval (story 221: approved by a reviewer reads as approved;
    /// what GitHub still requires is [`PullRequestSummary::review_required`]).
    pub fn from_github(
        decision: Option<&str>,
        latest: impl IntoIterator<Item = ReviewState>,
    ) -> Self {
        match decision {
            Some("APPROVED") => ReviewStatus::Approved,
            Some("CHANGES_REQUESTED") => ReviewStatus::ChangesRequested,
            _ => {
                let mut status = ReviewStatus::Waiting;
                for state in latest {
                    match state {
                        ReviewState::ChangesRequested => return ReviewStatus::ChangesRequested,
                        ReviewState::Approved => status = ReviewStatus::Approved,
                        _ => {}
                    }
                }
                status
            }
        }
    }
}

/// R6.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestDetails {
    pub summary: PullRequestSummary,
    pub body: String,
    pub labels: Vec<Label>,
    /// `owner/name` of the head repository: the fork for cross-repository PRs. `None` when the
    /// fork was deleted.
    pub head_repository: Option<RepoRef>,
    pub head_repository_url: Option<String>,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    #[serde(default)]
    pub review_status: ReviewStatus,
}

// ---------------------------------------------------------------------------------------------
// R7, R10

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ThreadSubject {
    Line,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CommentState {
    /// Part of a pending review; only its author can see it.
    Pending,
    Submitted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    pub author: Option<Author>,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    pub url: String,
    pub state: CommentState,
    /// The review this comment belongs to (pending or submitted).
    pub review_id: Option<String>,
    /// The comment this one replies to; `None` for a thread's first comment.
    pub reply_to_id: Option<String>,
    /// The commit the comment was written against.
    pub original_commit_oid: Option<String>,
    /// The commit GitHub currently positions it on.
    pub commit_oid: Option<String>,
    pub path: String,
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    pub original_line: Option<u32>,
    pub original_start_line: Option<u32>,
    pub diff_hunk: String,
    pub outdated: bool,
    pub is_minimized: bool,
    /// Reactions people left (none read: empty).
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// R7. `id` is the thread node id used by replies (W3, W6) and resolves (W7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    pub subject: ThreadSubject,
    /// Line on the current head; `None` when outdated or file-level.
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    /// Line on the commit the thread was written against.
    pub original_line: Option<u32>,
    pub original_start_line: Option<u32>,
    pub diff_side: DiffSide,
    pub start_diff_side: Option<DiffSide>,
    pub is_resolved: bool,
    pub is_outdated: bool,
    pub resolved_by: Option<String>,
    pub viewer_can_reply: bool,
    pub viewer_can_resolve: bool,
    pub viewer_can_unresolve: bool,
    /// Every comment, oldest first (nested pagination already followed).
    pub comments: Vec<ReviewComment>,
}

impl ReviewThread {
    /// The commit the thread was written against (its first comment's original commit).
    pub fn original_commit_oid(&self) -> Option<&str> {
        self.comments
            .first()
            .and_then(|c| c.original_commit_oid.as_deref())
    }
}

/// R10: the viewer's pending review on a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingReview {
    pub id: String,
    pub body: String,
    /// The commit the review was started at.
    pub commit_oid: Option<String>,
    pub created_at: String,
    /// Every thread that holds at least one comment of this review, with all its comments.
    /// Comments of this review have `review_id == Some(id)` and `state == Pending`.
    pub threads: Vec<ReviewThread>,
}

impl PendingReview {
    fn owns(&self, c: &ReviewComment) -> bool {
        c.review_id.as_deref() == Some(self.id.as_str())
    }

    /// Threads this review starts (their first comment belongs to it): future drafts.
    pub fn new_threads(&self) -> impl Iterator<Item = &ReviewThread> {
        self.threads
            .iter()
            .filter(|t| t.comments.first().is_some_and(|c| self.owns(c)))
    }

    /// `(thread, comment)` pairs for replies this review adds to existing threads.
    pub fn replies(&self) -> impl Iterator<Item = (&ReviewThread, &ReviewComment)> {
        self.threads.iter().flat_map(move |t| {
            t.comments
                .iter()
                .enumerate()
                .filter(move |(i, c)| *i > 0 && self.owns(c))
                .map(move |(_, c)| (t, c))
        })
    }
}

// ---------------------------------------------------------------------------------------------
// R8, R9

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewState {
    Pending,
    Commented,
    Approved,
    ChangesRequested,
    Dismissed,
}

/// R8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub author: Option<Author>,
    pub state: ReviewState,
    pub body: String,
    pub created_at: String,
    pub submitted_at: Option<String>,
    pub updated_at: String,
    pub commit_oid: Option<String>,
    pub url: String,
    pub is_minimized: bool,
    /// Reactions people left (none read: empty).
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// R9: a top-level PR conversation comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationComment {
    pub id: String,
    pub author: Option<Author>,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    pub url: String,
    pub is_minimized: bool,
    /// Reactions people left (none read: empty).
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

// ---------------------------------------------------------------------------------------------
// R11

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CiState {
    Success,
    Failure,
    Error,
    Pending,
    Expected,
}

/// Check runs and commit statuses on the head commit, bucketed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiCounts {
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub pending: u64,
    /// Neutral, skipped, stale or cancelled-as-neutral outcomes.
    pub neutral: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiRollup {
    pub state: CiState,
    pub counts: CiCounts,
}

/// R11 result for one requested PR, in request order. `rollup` is `None` when the head commit
/// has no checks or statuses (or the PR no longer resolves; then `head_oid` is `None` too).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiStatus {
    pub pr: PrRef,
    pub head_oid: Option<String>,
    pub rollup: Option<CiRollup>,
}

// ---------------------------------------------------------------------------------------------
// Writes

/// W1: start a pending review at `commit_oid` (the pinned head).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartReview {
    pub pull_request_id: String,
    pub commit_oid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedReview {
    pub review_id: String,
}

/// Where a new thread is anchored. Line numbers are on the side's file version (RIGHT: head,
/// LEFT: merge-base), as GitHub expects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThreadAnchor {
    /// Single line (`start == None`) or a range from `start` to `line`.
    Line {
        line: u32,
        side: DiffSide,
        start: Option<LineStart>,
    },
    /// File-level thread (`subjectType: FILE`).
    File,
}

impl ThreadAnchor {
    /// Drops a range start that equals the end line on the same side (GitHub itself reports
    /// such ranges for repositioned single-line threads); the result is a single-line anchor.
    pub fn normalized(&self) -> ThreadAnchor {
        match self {
            ThreadAnchor::Line {
                line,
                side,
                start: Some(s),
            } if s.line == *line && s.side == *side => ThreadAnchor::Line {
                line: *line,
                side: *side,
                start: None,
            },
            other => other.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineStart {
    pub line: u32,
    pub side: DiffSide,
}

/// W2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddReviewThread {
    pub review_id: String,
    pub path: String,
    pub body: String,
    pub anchor: ThreadAnchor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedThread {
    pub thread_id: String,
    pub comment_id: String,
}

/// W3: a reply queued inside the pending review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddReviewReply {
    pub review_id: String,
    pub thread_id: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedComment {
    pub comment_id: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

/// W4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitReview {
    pub review_id: String,
    pub event: ReviewEvent,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmittedReview {
    pub review_id: String,
    pub state: ReviewState,
    pub url: Option<String>,
}

/// W5: delete a pending review (rollback, or replacing an adopted one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteReview {
    pub review_id: String,
}

/// W6: reply immediately, outside any review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyNow {
    pub thread_id: String,
    pub body: String,
}

/// W7.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetThreadResolved {
    pub thread_id: String,
    pub resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadResolution {
    pub thread_id: String,
    pub is_resolved: bool,
}

/// W8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddPrComment {
    pub pull_request_id: String,
    pub body: String,
}

/// Someone who can be assigned to a repository's PRs (R12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignableUser {
    /// Their node id, which W9 assigns by.
    pub id: String,
    pub login: String,
    /// Their profile name, when they set one.
    pub name: Option<String>,
    /// Their [`AVATAR_SIZE`]-pixel avatar.
    pub avatar_url: Option<String>,
}

/// GitHub's reactions (the emoji under a comment).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReactionContent {
    ThumbsUp,
    ThumbsDown,
    Laugh,
    Hooray,
    Confused,
    Heart,
    Rocket,
    Eyes,
}

/// One kind of reaction on a comment: how many people left it, and whether you're one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub content: ReactionContent,
    pub count: u64,
    pub viewer_reacted: bool,
}

/// W10: react to a comment (a review comment, a review, or a conversation comment), or take the
/// reaction back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetReaction {
    /// The comment's (or review's) node id.
    pub subject_id: String,
    pub content: ReactionContent,
    /// Add the reaction (`false`: remove yours).
    pub reacted: bool,
}

/// What W10 left: the comment's reactions afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reactions {
    pub subject_id: String,
    pub reactions: Vec<Reaction>,
}

/// W9: assign one person to a PR, or unassign them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAssigned {
    pub pull_request_id: String,
    /// The person's node id ([`AssignableUser::id`]).
    pub user_id: String,
    /// Their login, for the audit log; not sent to GitHub.
    pub login: String,
    pub assigned: bool,
}

/// What W9 left: the PR's assignees afterwards (up to 10, GitHub's limit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub pull_request_id: String,
    pub assignees: Vec<Assignee>,
}

/// W11: an image or video to upload, so a comment can show it (GitHub's own paste and drop do
/// the same). The file's bytes travel next to it, not in it: this is what the audit log keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadAttachment {
    /// The repository's numeric id ([`RepositoryInfo::database_id`]): the upload belongs to it,
    /// so on a private repository only people who can see the repository can open it.
    pub repository_database_id: u64,
    /// The file's name (`screenshot.png`).
    pub name: String,
    /// Its media type (`image/png`).
    pub content_type: String,
    /// Its size in bytes.
    pub bytes: u64,
}

/// What W11 made: the link to put in the comment's markdown
/// (`https://github.com/user-attachments/assets/<uuid>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadedAttachment {
    pub url: String,
}
