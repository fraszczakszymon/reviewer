//! The operation catalog (spec: "GitHub operation catalog"). Settings render this list, and only
//! typed client methods that implement one of these operations may reach GitHub.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum OperationId {
    R1, R2, R3, R4, R5, R6, R7, R8, R9, R10, R11,
    W1, W2, W3, W4, W5, W6, W7, W8,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Operation {
    pub id: OperationId,
    pub access: Access,
    pub name: &'static str,
    pub when: &'static str,
    pub api: &'static str,
    pub pat_permission: &'static str,
}

const fn op(
    id: OperationId,
    access: Access,
    name: &'static str,
    when: &'static str,
    api: &'static str,
    pat_permission: &'static str,
) -> Operation {
    Operation { id, access, name, when, api, pat_permission }
}

use Access::{Read, Write};
use OperationId::*;

pub const OPERATIONS: &[Operation] = &[
    op(R1, Read, "Current user login", "startup", "GraphQL viewer", "none"),
    op(R2, Read, "Resolve repository (node id, default branch, your permission level)", "registering a repository", "GraphQL repository", "Metadata: read"),
    op(R3, Read, "List open PRs (title, author, draft, base/head ref and OID, updatedAt, review requests)", "PR list refresh", "GraphQL repository.pullRequests, paginated", "Pull requests: read"),
    op(R4, Read, "Review-requested / involves-me search, including team requests", "PR list filters", "GraphQL search", "Pull requests: read"),
    op(R5, Read, "Poll followed PRs (head/base OID, base ref, state, counts)", "background sync", "GraphQL, one alias per PR", "Pull requests: read"),
    op(R6, Read, "PR details (body, labels, fork repository, url)", "on change", "GraphQL pullRequest", "Pull requests: read"),
    op(R7, Read, "Review threads (path, lines, side, line/file subject, resolved, outdated, comments with author and bot flag)", "on change", "GraphQL reviewThreads", "Pull requests: read"),
    op(R8, Read, "Reviews (author, state, body, commit)", "on change", "GraphQL reviews", "Pull requests: read"),
    op(R9, Read, "PR conversation comments", "on change", "GraphQL comments", "Pull requests: read, or Issues: read"),
    op(R10, Read, "Your existing pending review", "before publish", "GraphQL reviews(states: PENDING)", "Pull requests: read"),
    op(R11, Read, "CI status summary", "PR list and header", "GraphQL statusCheckRollup", "Checks: read, Commit statuses: read"),
    op(W1, Write, "Start a pending review at the pinned head", "publish", "addPullRequestReview(commitOID)", "Pull requests: write"),
    op(W2, Write, "Add a line, multi-line or file-level thread", "publish", "addPullRequestReviewThread(subjectType, pullRequestReviewId)", "Pull requests: write"),
    op(W3, Write, "Add a queued reply inside the review", "publish", "addPullRequestReviewThreadReply(pullRequestReviewId)", "Pull requests: write"),
    op(W4, Write, "Submit the review (Comment / Approve / Request changes, with body)", "publish", "submitPullRequestReview", "Pull requests: write"),
    op(W5, Write, "Delete a pending review", "rollback, or replacing an adopted review", "deletePullRequestReview", "Pull requests: write"),
    op(W6, Write, "Reply immediately", "Send now", "addPullRequestReviewThreadReply", "Pull requests: write"),
    op(W7, Write, "Resolve / unresolve a thread", "with a reply, or on its own", "resolveReviewThread / unresolveReviewThread", "Pull requests: write"),
    op(W8, Write, "Top-level PR comment", "conversation panel", "addComment", "Pull requests: write, or Issues: write"),
];
