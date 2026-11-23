//! The operation catalog (spec: "GitHub operation catalog"). Settings render this list, and only
//! typed client methods that implement one of these operations may reach GitHub.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
}

#[rustfmt::skip]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum OperationId {
    R1, R2, R3, R4, R5, R6, R7, R8, R9, R10, R11, R12, R13,
    W1, W2, W3, W4, W5, W6, W7, W8, W9, W10, W11,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Operation {
    pub id: OperationId,
    pub access: Access,
    pub name: &'static str,
    pub when: &'static str,
    pub api: &'static str,
    pub pat_permission: &'static str,
    /// The request's shape: inputs and the fields asked for, in short.
    pub request: &'static str,
}

const fn op(
    id: OperationId,
    access: Access,
    name: &'static str,
    when: &'static str,
    api: &'static str,
    pat_permission: &'static str,
    request: &'static str,
) -> Operation {
    Operation {
        id,
        access,
        name,
        when,
        api,
        pat_permission,
        request,
    }
}

use Access::{Read, Write};
use OperationId::*;

#[rustfmt::skip]
pub const OPERATIONS: &[Operation] = &[
    op(R1, Read, "Current user login", "startup", "GraphQL viewer", "none",
        "viewer { login }"),
    op(R2, Read, "Resolve repository (node id and numeric id, default branch, your permission level)", "registering a repository, and before uploading images and videos (W11)", "GraphQL repository", "Metadata: read",
        "repository(owner, name) { id databaseId nameWithOwner defaultBranchRef viewerPermission isPrivate isFork }"),
    op(R3, Read, "List open PRs (title, author and their name, draft, base/head ref and OID, updatedAt, size, mergeability, review requests, assignees and their names, each reviewer's latest approval or change request, avatar URLs)", "PR list refresh", "GraphQL repository.pullRequests, paginated", "Pull requests: read",
        "repository(owner, name) { pullRequests(states: OPEN, first: 50, after) { title author { login name avatarUrl(size: 64) } isDraft base/head ref and OID updatedAt additions deletions changedFiles mergeable reviewRequests assignees(first: 10) { login name avatarUrl(size: 64) } reviewDecision latestOpinionatedReviews(first: 20) { state author { login name avatarUrl(size: 64) } } } }"),
    op(R4, Read, "Review-requested / involves-me search, including team requests", "PR list filters", "GraphQL search", "Pull requests: read",
        "search(query: \"repo:owner/name is:pr is:open review-requested:@me | involves:@me | author:@me\", type: ISSUE, first: 50, after)"),
    op(R5, Read, "Poll followed PRs (head/base OID, base ref, state, counts)", "background sync", "GraphQL, one alias per PR", "Pull requests: read",
        "pr<i>: repository(owner, name) { pullRequest(number) { state head/base ref and OID updatedAt mergedAt closedAt comment, review and thread counts } }"),
    op(R6, Read, "PR details (body, labels, fork repository, url)", "on change", "GraphQL pullRequest", "Pull requests: read",
        "repository(owner, name) { pullRequest(number) { body labels headRepository url … } }"),
    op(R7, Read, "Review threads (path, lines, side, line/file subject, resolved, outdated, comments with author and bot flag)", "on change", "GraphQL reviewThreads", "Pull requests: read",
        "pullRequest(number) { reviewThreads(first: 50, after) { path subjectType line startLine originalLine diffSide isResolved isOutdated comments(first: 50, after) { author body createdAt originalCommit } } }"),
    op(R8, Read, "Reviews (author, state, body, commit)", "on change", "GraphQL reviews", "Pull requests: read",
        "pullRequest(number) { reviews(first: 50, after) { author state body submittedAt commit } }"),
    op(R9, Read, "PR conversation comments", "on change", "GraphQL comments", "Pull requests: read, or Issues: read",
        "pullRequest(number) { comments(first: 100, after) { author body createdAt } }"),
    op(R10, Read, "Your existing pending review", "before publish", "GraphQL reviews(states: PENDING)", "Pull requests: read",
        "pullRequest(number) { reviews(states: [PENDING]) { id body commit } } plus its threads via reviewThreads"),
    op(R11, Read, "CI status summary", "PR list and header", "GraphQL statusCheckRollup", "Checks: read, Commit statuses: read",
        "pr<i>: repository(owner, name) { pullRequest(number) { statusCheckRollup { state contexts { counts by state } } } }"),
    op(R12, Read, "People who can be assigned to the repository's PRs (login, name, avatar)", "assigning someone from the PR list", "GraphQL repository.assignableUsers, paginated", "Metadata: read",
        "repository(owner, name) { assignableUsers(first: 100, after) { nodes { id login name avatarUrl(size: 64) } pageInfo } }"),
    op(R13, Read, "Attachment links of comments (images and videos, as short-lived signed links); each file is then downloaded from its signed link, without credentials", "following a PR, and refreshing it, for comments whose attachments aren't on this Mac yet", "GraphQL nodes(ids) { bodyHTML }", "Pull requests: read, or Issues: read",
        "nodes(ids: [...]) { ... on IssueComment { id bodyHTML } ... on PullRequestReview { id bodyHTML } ... on PullRequestReviewComment { id bodyHTML } ... on PullRequest { id bodyHTML } }"),
    op(W1, Write, "Start a pending review at the pinned head", "publish", "addPullRequestReview(commitOID)", "Pull requests: write",
        "addPullRequestReview(input: { pullRequestId, commitOID })"),
    op(W2, Write, "Add a line, multi-line or file-level thread", "publish", "addPullRequestReviewThread(subjectType, pullRequestReviewId)", "Pull requests: write",
        "addPullRequestReviewThread(input: { pullRequestReviewId, path, body, subjectType, line, side, startLine, startSide })"),
    op(W3, Write, "Add a queued reply inside the review", "publish", "addPullRequestReviewThreadReply(pullRequestReviewId)", "Pull requests: write",
        "addPullRequestReviewThreadReply(input: { pullRequestReviewId, pullRequestReviewThreadId, body })"),
    op(W4, Write, "Submit the review (Comment / Approve / Request changes, with body)", "publish", "submitPullRequestReview", "Pull requests: write",
        "submitPullRequestReview(input: { pullRequestReviewId, event, body })"),
    op(W5, Write, "Delete a pending review", "rollback, or replacing an adopted review", "deletePullRequestReview", "Pull requests: write",
        "deletePullRequestReview(input: { pullRequestReviewId })"),
    op(W6, Write, "Reply immediately", "Send now", "addPullRequestReviewThreadReply", "Pull requests: write",
        "addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId, body })"),
    op(W7, Write, "Resolve / unresolve a thread", "with a reply, or on its own", "resolveReviewThread / unresolveReviewThread", "Pull requests: write",
        "resolveReviewThread(input: { threadId }) / unresolveReviewThread(input: { threadId })"),
    op(W8, Write, "Top-level PR comment", "conversation panel", "addComment", "Pull requests: write, or Issues: write",
        "addComment(input: { subjectId: <PR node id>, body })"),
    op(W9, Write, "Assign or unassign someone on a PR", "the PR list's assignee menu", "addAssigneesToAssignable / removeAssigneesFromAssignable", "Pull requests: write, or Issues: write",
        "addAssigneesToAssignable(input: { assignableId: <PR node id>, assigneeIds: [<user node id>] }) { assignable { ... on PullRequest { assignees(first: 10) { nodes { login name avatarUrl } } } } }"),
    op(W10, Write, "React to a comment, or take your reaction back", "the reactions under comments in Discussions and threads", "addReaction / removeReaction", "Pull requests: write, or Issues: write",
        "addReaction(input: { subjectId: <comment or review node id>, content }) { subject { reactionGroups { content viewerHasReacted reactors { totalCount } } } }"),
    op(W11, Write, "Upload an image or video pasted into a comment, kept on this Mac until then", "publishing (or Send now) a comment that shows one, before anything else is written", "POST uploads.github.com/user-attachments/assets: what github.com's own paste and `gh … --attach` use; not in GitHub's documented API", "Write access to the repository (GitHub may refuse personal access tokens here)",
        "POST https://uploads.github.com/user-attachments/assets?name=<file name>&content_type=<media type>&repository_id=<repository's numeric id>, body: the file's bytes → { url }"),
];

/// The catalog entry for `id`.
pub fn operation(id: OperationId) -> &'static Operation {
    // OPERATIONS lists every id once, in declaration order (checked by the tests below).
    &OPERATIONS[id as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_appears_once_in_order() {
        let ids: Vec<_> = OPERATIONS.iter().map(|o| o.id).collect();
        assert_eq!(
            ids,
            vec![
                R1, R2, R3, R4, R5, R6, R7, R8, R9, R10, R11, R12, R13, W1, W2, W3, W4, W5, W6, W7,
                W8, W9, W10, W11
            ]
        );
        for o in OPERATIONS {
            assert_eq!(operation(o.id).id, o.id);
            let expected = if format!("{:?}", o.id).starts_with('R') {
                Read
            } else {
                Write
            };
            assert_eq!(o.access, expected, "{:?}", o.id);
            assert!(!o.request.is_empty());
        }
    }
}
