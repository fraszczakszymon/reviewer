//! Response shapes as GitHub sends them, and their conversion into the public types.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::types::*;

pub(crate) fn decode<T: DeserializeOwned>(context: &str, value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| Error::malformed(context, e))
}

#[derive(Deserialize)]
pub(crate) struct Actor {
    #[serde(rename = "__typename")]
    typename: Option<String>,
    login: String,
    /// Only where the query asks for it (the PR list).
    #[serde(rename = "avatarUrl")]
    avatar_url: Option<String>,
    /// A user's profile name; only where the query asks for it (a PR's author).
    #[serde(default)]
    name: Option<String>,
}

fn author(actor: Option<Actor>) -> Option<Author> {
    actor.map(|a| Author::from_actor(a.typename.as_deref(), &a.login))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssigneeWire {
    login: String,
    #[serde(default)]
    name: Option<String>,
    avatar_url: Option<String>,
}

impl From<AssigneeWire> for Assignee {
    fn from(a: AssigneeWire) -> Self {
        Assignee {
            login: a.login,
            name: profile_name(a.name.as_deref()),
            avatar_url: a.avatar_url,
        }
    }
}

/// A profile name worth showing: trimmed, and none when blank.
fn profile_name(name: Option<&str>) -> Option<String> {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// R12.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssignableUserWire {
    id: String,
    login: String,
    name: Option<String>,
    avatar_url: Option<String>,
}

impl From<AssignableUserWire> for AssignableUser {
    fn from(u: AssignableUserWire) -> Self {
        AssignableUser {
            id: u.id,
            login: u.login,
            name: u.name.filter(|n| !n.trim().is_empty()),
            avatar_url: u.avatar_url,
        }
    }
}

/// W9's `assignable`, a PR.
#[derive(Deserialize)]
pub(crate) struct AssignableWire {
    id: String,
    assignees: Option<Nodes<AssigneeWire>>,
}

impl From<AssignableWire> for Assignment {
    fn from(a: AssignableWire) -> Self {
        Assignment {
            pull_request_id: a.id,
            assignees: a
                .assignees
                .map(Nodes::into_vec)
                .unwrap_or_default()
                .into_iter()
                .map(Assignee::from)
                .collect(),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Oid {
    oid: String,
}

#[derive(Deserialize)]
pub(crate) struct Login {
    login: String,
}

#[derive(Deserialize)]
pub(crate) struct Id {
    id: String,
}

#[derive(Deserialize)]
pub(crate) struct Name {
    name: String,
}

#[derive(Deserialize)]
pub(crate) struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<Option<T>>,
}

impl<T> Nodes<T> {
    fn into_vec(self) -> Vec<T> {
        self.nodes.into_iter().flatten().collect()
    }
}

#[derive(Deserialize)]
pub(crate) struct Count {
    #[serde(rename = "totalCount")]
    total_count: u64,
}

// R1, R2 ----------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct ViewerData {
    pub viewer: Login,
}

impl From<ViewerData> for Viewer {
    fn from(d: ViewerData) -> Self {
        Viewer {
            login: d.viewer.login,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Repository {
    id: String,
    #[serde(default)]
    database_id: Option<u64>,
    name_with_owner: String,
    url: String,
    is_private: bool,
    is_fork: bool,
    viewer_permission: Option<Permission>,
    default_branch_ref: Option<Name>,
}

impl Repository {
    pub fn into_info(self) -> Result<RepositoryInfo> {
        let repo = RepoRef::parse(&self.name_with_owner).ok_or_else(|| {
            Error::malformed(
                "repository",
                format!("bad nameWithOwner {:?}", self.name_with_owner),
            )
        })?;
        Ok(RepositoryInfo {
            id: self.id,
            database_id: self.database_id,
            repo,
            default_branch: self.default_branch_ref.map(|r| r.name),
            viewer_permission: self.viewer_permission,
            is_private: self.is_private,
            is_fork: self.is_fork,
            url: self.url,
        })
    }
}

// R3, R4, R6 ------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrSummary {
    id: String,
    number: u64,
    title: String,
    url: String,
    is_draft: bool,
    state: PrState,
    author: Option<Actor>,
    base_ref_name: String,
    base_ref_oid: String,
    head_ref_name: String,
    head_ref_oid: String,
    is_cross_repository: bool,
    head_repository_owner: Option<Login>,
    created_at: String,
    updated_at: String,
    review_requests: Option<Nodes<ReviewRequest>>,
    assignees: Option<Nodes<AssigneeWire>>,
    review_decision: Option<String>,
    latest_opinionated_reviews: Option<Nodes<ReviewStateWire>>,
    // Missing from responses recorded before the list asked for them.
    #[serde(default)]
    additions: Option<u64>,
    #[serde(default)]
    deletions: Option<u64>,
    #[serde(default)]
    changed_files: Option<u64>,
    #[serde(default)]
    mergeable: Option<Mergeable>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewRequest {
    requested_reviewer: Option<RequestedReviewerWire>,
}

#[derive(Deserialize)]
pub(crate) struct RequestedReviewerWire {
    #[serde(rename = "__typename")]
    typename: String,
    login: Option<String>,
    slug: Option<String>,
    organization: Option<Login>,
}

impl RequestedReviewerWire {
    fn into_reviewer(self) -> Option<RequestedReviewer> {
        match (
            self.typename.as_str(),
            self.login,
            self.slug,
            self.organization,
        ) {
            ("Team", _, Some(slug), Some(org)) => Some(RequestedReviewer::Team {
                organization: org.login,
                slug,
            }),
            ("Bot", Some(login), _, _) => Some(RequestedReviewer::Bot { login }),
            (_, Some(login), _, _) => Some(RequestedReviewer::User { login }),
            _ => None,
        }
    }
}

impl From<PrSummary> for PullRequestSummary {
    fn from(p: PrSummary) -> Self {
        let author_avatar_url = p.author.as_ref().and_then(|a| a.avatar_url.clone());
        let author_name = profile_name(p.author.as_ref().and_then(|a| a.name.as_deref()));
        let reviews = p
            .latest_opinionated_reviews
            .map(Nodes::into_vec)
            .unwrap_or_default();
        let review_status = ReviewStatus::from_github(
            p.review_decision.as_deref(),
            reviews.iter().map(|review| review.state),
        );
        let review_required = p.review_decision.as_deref() == Some("REVIEW_REQUIRED");
        // A review by a deleted account counts for the status but names nobody.
        let latest_reviews = reviews
            .into_iter()
            .filter_map(|review| {
                let author = review.author?;
                Some(ReviewVerdict {
                    name: profile_name(author.name.as_deref()),
                    login: author.login,
                    avatar_url: author.avatar_url,
                    state: review.state,
                })
            })
            .collect();
        PullRequestSummary {
            id: p.id,
            number: p.number,
            title: p.title,
            url: p.url,
            author: author(p.author),
            author_avatar_url,
            author_name,
            is_draft: p.is_draft,
            state: p.state,
            base_ref_name: p.base_ref_name,
            base_ref_oid: p.base_ref_oid,
            head_ref_name: p.head_ref_name,
            head_ref_oid: p.head_ref_oid,
            is_cross_repository: p.is_cross_repository,
            head_repository_owner: p.head_repository_owner.map(|o| o.login),
            created_at: p.created_at,
            updated_at: p.updated_at,
            review_requests: p
                .review_requests
                .map(Nodes::into_vec)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| {
                    r.requested_reviewer
                        .and_then(RequestedReviewerWire::into_reviewer)
                })
                .collect(),
            assignees: p
                .assignees
                .map(Nodes::into_vec)
                .unwrap_or_default()
                .into_iter()
                .map(Assignee::from)
                .collect(),
            review_status,
            review_required,
            latest_reviews,
            additions: p.additions.unwrap_or_default(),
            deletions: p.deletions.unwrap_or_default(),
            changed_files: p.changed_files.unwrap_or_default(),
            mergeable: p.mergeable.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrDetails {
    #[serde(flatten)]
    summary: PrSummary,
    body: String,
    merged_at: Option<String>,
    closed_at: Option<String>,
    labels: Option<Nodes<LabelWire>>,
    head_repository: Option<HeadRepository>,
}

#[derive(Deserialize)]
pub(crate) struct ReviewStateWire {
    state: ReviewState,
    /// Asked for by the PR summary (R3, R4, R6); `None` for a deleted account.
    #[serde(default)]
    author: Option<Actor>,
}

#[derive(Deserialize)]
pub(crate) struct LabelWire {
    name: String,
    color: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeadRepository {
    name_with_owner: String,
    url: String,
}

impl From<PrDetails> for PullRequestDetails {
    fn from(d: PrDetails) -> Self {
        let summary: PullRequestSummary = d.summary.into();
        let review_status = summary.review_status;
        PullRequestDetails {
            summary,
            body: d.body,
            labels: d
                .labels
                .map(Nodes::into_vec)
                .unwrap_or_default()
                .into_iter()
                .map(|l| Label {
                    name: l.name,
                    color: l.color,
                })
                .collect(),
            head_repository: d
                .head_repository
                .as_ref()
                .and_then(|r| RepoRef::parse(&r.name_with_owner)),
            head_repository_url: d.head_repository.map(|r| r.url),
            merged_at: d.merged_at,
            closed_at: d.closed_at,
            review_status,
        }
    }
}

// R5 --------------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Poll {
    id: String,
    state: PrState,
    is_draft: bool,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
    base_ref_oid: String,
    updated_at: String,
    merged_at: Option<String>,
    closed_at: Option<String>,
    total_comments_count: Option<u64>,
    comments: Count,
    reviews: Option<Count>,
    review_threads: Count,
}

impl From<Poll> for PrSnapshot {
    fn from(p: Poll) -> Self {
        PrSnapshot {
            id: p.id,
            state: p.state,
            is_draft: p.is_draft,
            head_ref_name: p.head_ref_name,
            head_ref_oid: p.head_ref_oid,
            base_ref_name: p.base_ref_name,
            base_ref_oid: p.base_ref_oid,
            updated_at: p.updated_at,
            merged_at: p.merged_at,
            closed_at: p.closed_at,
            counts: ConversationCounts {
                total_comments: p.total_comments_count.unwrap_or(0),
                conversation_comments: p.comments.total_count,
                reviews: p.reviews.map(|c| c.total_count).unwrap_or(0),
                review_threads: p.review_threads.total_count,
            },
        }
    }
}

// R7, R10 ---------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageInfo {
    pub has_next_page: bool,
    pub end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Thread {
    pub id: String,
    path: String,
    subject_type: ThreadSubject,
    line: Option<u32>,
    start_line: Option<u32>,
    original_line: Option<u32>,
    original_start_line: Option<u32>,
    diff_side: DiffSide,
    start_diff_side: Option<DiffSide>,
    is_resolved: bool,
    is_outdated: bool,
    resolved_by: Option<Login>,
    viewer_can_reply: bool,
    viewer_can_resolve: bool,
    viewer_can_unresolve: bool,
    pub comments: CommentPage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommentPage {
    pub page_info: PageInfo,
    #[serde(default = "Vec::new")]
    pub nodes: Vec<Option<Comment>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Comment {
    id: String,
    author: Option<Actor>,
    body: String,
    created_at: String,
    updated_at: String,
    url: String,
    state: CommentState,
    outdated: bool,
    is_minimized: bool,
    path: String,
    line: Option<u32>,
    start_line: Option<u32>,
    original_line: Option<u32>,
    original_start_line: Option<u32>,
    diff_hunk: String,
    commit: Option<Oid>,
    original_commit: Option<Oid>,
    reply_to: Option<Id>,
    pull_request_review: Option<Id>,
    reaction_groups: Option<Vec<ReactionGroupWire>>,
}

impl From<Comment> for ReviewComment {
    fn from(c: Comment) -> Self {
        ReviewComment {
            id: c.id,
            author: author(c.author),
            body: c.body,
            created_at: c.created_at,
            updated_at: c.updated_at,
            url: c.url,
            state: c.state,
            review_id: c.pull_request_review.map(|r| r.id),
            reply_to_id: c.reply_to.map(|r| r.id),
            original_commit_oid: c.original_commit.map(|o| o.oid),
            commit_oid: c.commit.map(|o| o.oid),
            path: c.path,
            line: c.line,
            start_line: c.start_line,
            original_line: c.original_line,
            original_start_line: c.original_start_line,
            diff_hunk: c.diff_hunk,
            outdated: c.outdated,
            is_minimized: c.is_minimized,
            reactions: reactions(c.reaction_groups),
        }
    }
}

/// One of a subject's `reactionGroups` (GitHub lists every kind, most with nobody).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReactionGroupWire {
    content: ReactionContent,
    viewer_has_reacted: bool,
    reactors: Count,
}

/// The kinds someone left, in GitHub's order.
pub(crate) fn reactions(groups: Option<Vec<ReactionGroupWire>>) -> Vec<Reaction> {
    groups
        .unwrap_or_default()
        .into_iter()
        .filter(|group| group.reactors.total_count > 0 || group.viewer_has_reacted)
        .map(|group| Reaction {
            content: group.content,
            count: group.reactors.total_count,
            viewer_reacted: group.viewer_has_reacted,
        })
        .collect()
}

/// W10's answer: the subject and its reactions afterwards.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReactionSubjectWire {
    id: String,
    reaction_groups: Option<Vec<ReactionGroupWire>>,
}

impl From<ReactionSubjectWire> for Reactions {
    fn from(subject: ReactionSubjectWire) -> Self {
        Reactions {
            subject_id: subject.id,
            reactions: reactions(subject.reaction_groups),
        }
    }
}

impl Thread {
    /// Converts the thread, using `comments` (all pages) instead of the first page.
    pub fn into_thread(self, comments: Vec<ReviewComment>) -> ReviewThread {
        ReviewThread {
            id: self.id,
            path: self.path,
            subject: self.subject_type,
            line: self.line,
            start_line: self.start_line,
            original_line: self.original_line,
            original_start_line: self.original_start_line,
            diff_side: self.diff_side,
            start_diff_side: self.start_diff_side,
            is_resolved: self.is_resolved,
            is_outdated: self.is_outdated,
            resolved_by: self.resolved_by.map(|l| l.login),
            viewer_can_reply: self.viewer_can_reply,
            viewer_can_resolve: self.viewer_can_resolve,
            viewer_can_unresolve: self.viewer_can_unresolve,
            comments,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingReviewWire {
    pub id: String,
    pub viewer_did_author: bool,
    pub body: String,
    pub created_at: String,
    pub commit: Option<Oid>,
}

impl PendingReviewWire {
    pub fn into_pending(self, threads: Vec<ReviewThread>) -> PendingReview {
        PendingReview {
            id: self.id,
            body: self.body,
            commit_oid: self.commit.map(|c| c.oid),
            created_at: self.created_at,
            threads,
        }
    }
}

// R8, R9 ----------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewWire {
    id: String,
    author: Option<Actor>,
    state: ReviewState,
    body: String,
    created_at: String,
    submitted_at: Option<String>,
    updated_at: String,
    url: String,
    is_minimized: bool,
    commit: Option<Oid>,
    reaction_groups: Option<Vec<ReactionGroupWire>>,
}

impl From<ReviewWire> for Review {
    fn from(r: ReviewWire) -> Self {
        Review {
            id: r.id,
            author: author(r.author),
            state: r.state,
            body: r.body,
            created_at: r.created_at,
            submitted_at: r.submitted_at,
            updated_at: r.updated_at,
            commit_oid: r.commit.map(|c| c.oid),
            url: r.url,
            is_minimized: r.is_minimized,
            reactions: reactions(r.reaction_groups),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IssueCommentWire {
    id: String,
    author: Option<Actor>,
    body: String,
    created_at: String,
    updated_at: String,
    url: String,
    is_minimized: bool,
    reaction_groups: Option<Vec<ReactionGroupWire>>,
}

impl From<IssueCommentWire> for ConversationComment {
    fn from(c: IssueCommentWire) -> Self {
        ConversationComment {
            id: c.id,
            author: author(c.author),
            body: c.body,
            created_at: c.created_at,
            updated_at: c.updated_at,
            url: c.url,
            is_minimized: c.is_minimized,
            reactions: reactions(c.reaction_groups),
        }
    }
}

// R11 -------------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CiWire {
    head_ref_oid: String,
    status_check_rollup: Option<RollupWire>,
}

#[derive(Deserialize)]
pub(crate) struct RollupWire {
    state: String,
    contexts: ContextsWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContextsWire {
    #[serde(default)]
    check_run_counts_by_state: Option<Vec<StateCount>>,
    #[serde(default)]
    status_context_counts_by_state: Option<Vec<StateCount>>,
}

#[derive(Deserialize)]
pub(crate) struct StateCount {
    state: String,
    count: u64,
}

impl CiWire {
    pub fn into_status(self, pr: PrRef) -> CiStatus {
        let rollup = self.status_check_rollup.map(|r| {
            let mut counts = CiCounts::default();
            let all = r
                .contexts
                .check_run_counts_by_state
                .into_iter()
                .flatten()
                .chain(
                    r.contexts
                        .status_context_counts_by_state
                        .into_iter()
                        .flatten(),
                );
            for StateCount { state, count } in all {
                counts.total += count;
                match state.as_str() {
                    "SUCCESS" => counts.succeeded += count,
                    "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
                    | "STARTUP_FAILURE" => counts.failed += count,
                    "NEUTRAL" | "SKIPPED" | "STALE" | "COMPLETED" => counts.neutral += count,
                    _ => counts.pending += count,
                }
            }
            let state = match r.state.as_str() {
                "SUCCESS" => CiState::Success,
                "FAILURE" => CiState::Failure,
                "ERROR" => CiState::Error,
                "EXPECTED" => CiState::Expected,
                _ => CiState::Pending,
            };
            CiRollup { state, counts }
        });
        CiStatus {
            pr,
            head_oid: Some(self.head_ref_oid),
            rollup,
        }
    }
}

// R13 -------------------------------------------------------------------------------------------

/// A node R13 asked for. Both fields are missing for a node of a type the query doesn't name.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RenderedBody {
    pub id: Option<String>,
    #[serde(rename = "bodyHTML")]
    pub body_html: Option<String>,
}
