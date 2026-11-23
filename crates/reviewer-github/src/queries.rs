//! GraphQL documents, one per catalog operation. Reads were validated against github.com
//! (public repositories); mutation inputs and payload fields were checked by schema
//! introspection only, since mutations are never run outside a sandbox.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::types::PrRef;

/// Aliases per R5 / R11 query. More PRs are split into several queries of this size.
pub const MAX_ALIASES: usize = 50;

macro_rules! actor {
    () => {
        "{ __typename login }"
    };
}

/// Avatars come at [`crate::AVATAR_SIZE`] pixels (`avatarUrl` is on the `Actor` interface and on
/// `User`, which is all `assignees` returns).
macro_rules! pr_summary_fragment {
    () => {
        "
fragment PrSummary on PullRequest {
  id number title url isDraft state
  author { __typename login avatarUrl(size: 64) ... on User { name } }
  baseRefName baseRefOid headRefName headRefOid isCrossRepository
  headRepositoryOwner { login }
  createdAt updatedAt additions deletions changedFiles mergeable
  reviewRequests(first: 25) {
    nodes {
      requestedReviewer {
        __typename
        ... on User { login }
        ... on Bot { login }
        ... on Mannequin { login }
        ... on Team { slug organization { login } }
      }
    }
  }
  assignees(first: 10) { nodes { login name avatarUrl(size: 64) } }
  reviewDecision
  latestOpinionatedReviews(first: 20) {
    nodes { state author { __typename login avatarUrl(size: 64) ... on User { name } } }
  }
}
"
    };
}

macro_rules! review_comment_fragment {
    () => {
        concat!(
            "
fragment ReviewCommentFields on PullRequestReviewComment {
  id author ",
            actor!(),
            "
  body createdAt updatedAt url state outdated isMinimized
  path line startLine originalLine originalStartLine diffHunk
  commit { oid } originalCommit { oid } replyTo { id } pullRequestReview { id }
  reactionGroups { content viewerHasReacted reactors { totalCount } }
}
"
        )
    };
}

pub const VIEWER: &str = "query Viewer { viewer { login } }";

pub const REPOSITORY: &str = "
query Repository($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    id databaseId nameWithOwner url isPrivate isFork viewerPermission
    defaultBranchRef { name }
  }
}";

/// Ordered by creation time so pages stay stable while PRs are updated mid-pagination.
pub const OPEN_PULL_REQUESTS: &str = concat!(
    "
query OpenPullRequests($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 50, after: $after, orderBy: {field: CREATED_AT, direction: DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes { ...PrSummary }
    }
  }
}",
    pr_summary_fragment!()
);

pub const SEARCH_PULL_REQUESTS: &str = concat!(
    "
query SearchPullRequests($query: String!, $after: String) {
  search(query: $query, type: ISSUE, first: 50, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { __typename ...PrSummary }
  }
}",
    pr_summary_fragment!()
);

pub const PULL_REQUEST_DETAILS: &str = concat!(
    "
query PullRequestDetails($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      ...PrSummary
      body mergedAt closedAt
      labels(first: 100) { nodes { name color } }
      headRepository { nameWithOwner url }
    }
  }
}",
    pr_summary_fragment!()
);

pub const REVIEW_THREADS: &str = concat!(
    "
query ReviewThreads($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 50, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id path subjectType line startLine originalLine originalStartLine diffSide startDiffSide
          isResolved isOutdated resolvedBy { login }
          viewerCanReply viewerCanResolve viewerCanUnresolve
          comments(first: 50) {
            pageInfo { hasNextPage endCursor }
            nodes { ...ReviewCommentFields }
          }
        }
      }
    }
  }
}",
    review_comment_fragment!()
);

/// Follow-up pages of one thread's comments.
pub const THREAD_COMMENTS: &str = concat!(
    "
query ThreadComments($id: ID!, $after: String) {
  node(id: $id) {
    ... on PullRequestReviewThread {
      comments(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { ...ReviewCommentFields }
      }
    }
  }
}",
    review_comment_fragment!()
);

pub const REVIEWS: &str = concat!(
    "
query Reviews($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviews(first: 50, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id author ",
    actor!(),
    "
          state body createdAt submittedAt updatedAt url isMinimized commit { oid }
          reactionGroups { content viewerHasReacted reactors { totalCount } }
        }
      }
    }
  }
}"
);

pub const CONVERSATION_COMMENTS: &str = concat!(
    "
query ConversationComments($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      comments(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id author ",
    actor!(),
    "
          body createdAt updatedAt url isMinimized
          reactionGroups { content viewerHasReacted reactors { totalCount } }
        }
      }
    }
  }
}"
);

/// GitHub only returns the viewer's own pending reviews; `viewerDidAuthor` double-checks.
pub const PENDING_REVIEWS: &str = "
query PendingReviews($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviews(states: [PENDING], first: 10) {
        nodes { id viewerDidAuthor body createdAt commit { oid } }
      }
    }
  }
}";

const POLL_FRAGMENT: &str = "
fragment PollFields on PullRequest {
  id state isDraft headRefName headRefOid baseRefName baseRefOid updatedAt mergedAt closedAt
  totalCommentsCount
  comments { totalCount }
  reviews { totalCount }
  reviewThreads { totalCount }
}";

const CI_FRAGMENT: &str = "
fragment CiFields on PullRequest {
  headRefOid
  statusCheckRollup {
    state
    contexts {
      checkRunCountsByState { state count }
      statusContextCountsByState { state count }
    }
  }
}";

/// R5: one alias (`pr<i>`) per PR.
pub fn poll(prs: &[PrRef]) -> (String, Value) {
    aliased("PollPullRequests", "PollFields", POLL_FRAGMENT, prs)
}

/// R11: one alias (`pr<i>`) per PR.
pub fn ci_status(prs: &[PrRef]) -> (String, Value) {
    aliased("CiStatus", "CiFields", CI_FRAGMENT, prs)
}

pub fn alias(i: usize) -> String {
    format!("pr{i}")
}

fn aliased(operation: &str, fragment: &str, fragment_doc: &str, prs: &[PrRef]) -> (String, Value) {
    let mut params = Vec::with_capacity(prs.len());
    let mut body = String::new();
    let mut vars = Map::new();
    for (i, pr) in prs.iter().enumerate() {
        params.push(format!("$o{i}: String!, $r{i}: String!, $n{i}: Int!"));
        let _ = writeln!(
            body,
            "  {}: repository(owner: $o{i}, name: $r{i}) {{ pullRequest(number: $n{i}) {{ ...{fragment} }} }}",
            alias(i)
        );
        vars.insert(format!("o{i}"), json!(pr.repo.owner));
        vars.insert(format!("r{i}"), json!(pr.repo.name));
        vars.insert(format!("n{i}"), json!(pr.number));
    }
    let query = format!(
        "query {operation}({}) {{\n{body}}}{fragment_doc}",
        params.join(", ")
    );
    (query, Value::Object(vars))
}

pub const START_REVIEW: &str = "
mutation StartReview($input: AddPullRequestReviewInput!) {
  addPullRequestReview(input: $input) { pullRequestReview { id state } }
}";

pub const ADD_REVIEW_THREAD: &str = "
mutation AddReviewThread($input: AddPullRequestReviewThreadInput!) {
  addPullRequestReviewThread(input: $input) {
    thread { id comments(first: 1) { nodes { id url } } }
  }
}";

/// W3 (with `pullRequestReviewId`) and W6 (without).
pub const ADD_REVIEW_THREAD_REPLY: &str = "
mutation AddReviewThreadReply($input: AddPullRequestReviewThreadReplyInput!) {
  addPullRequestReviewThreadReply(input: $input) { comment { id url } }
}";

pub const SUBMIT_REVIEW: &str = "
mutation SubmitReview($input: SubmitPullRequestReviewInput!) {
  submitPullRequestReview(input: $input) { pullRequestReview { id state url } }
}";

pub const DELETE_REVIEW: &str = "
mutation DeleteReview($input: DeletePullRequestReviewInput!) {
  deletePullRequestReview(input: $input) { pullRequestReview { id } }
}";

pub const RESOLVE_THREAD: &str = "
mutation ResolveThread($input: ResolveReviewThreadInput!) {
  resolveReviewThread(input: $input) { thread { id isResolved } }
}";

pub const UNRESOLVE_THREAD: &str = "
mutation UnresolveThread($input: UnresolveReviewThreadInput!) {
  unresolveReviewThread(input: $input) { thread { id isResolved } }
}";

pub const ASSIGNABLE_USERS: &str = "
query AssignableUsers($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    assignableUsers(first: 100, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes { id login name avatarUrl(size: 64) }
    }
  }
}";

/// Node ids per R13 query. More subjects are split into several queries of this size.
pub const MAX_NODES: usize = 50;

/// R13: the rendered bodies of comments, reviews, review comments and PRs, by node id. GitHub
/// rewrites each attachment in them to a signed link (see [`crate::attachments`]).
pub const ATTACHMENT_LINKS: &str = "
query AttachmentLinks($ids: [ID!]!) {
  nodes(ids: $ids) {
    __typename
    ... on IssueComment { id bodyHTML }
    ... on PullRequestReview { id bodyHTML }
    ... on PullRequestReviewComment { id bodyHTML }
    ... on PullRequest { id bodyHTML }
  }
}";

pub const ADD_ASSIGNEES: &str = "
mutation AddAssignees($input: AddAssigneesToAssignableInput!) {
  addAssigneesToAssignable(input: $input) {
    assignable { ... on PullRequest { id assignees(first: 10) { nodes { login name avatarUrl(size: 64) } } } }
  }
}";

pub const REMOVE_ASSIGNEES: &str = "
mutation RemoveAssignees($input: RemoveAssigneesFromAssignableInput!) {
  removeAssigneesFromAssignable(input: $input) {
    assignable { ... on PullRequest { id assignees(first: 10) { nodes { login name avatarUrl(size: 64) } } } }
  }
}";

pub const ADD_REACTION: &str = "
mutation AddReaction($input: AddReactionInput!) {
  addReaction(input: $input) {
    subject { id reactionGroups { content viewerHasReacted reactors { totalCount } } }
  }
}";

pub const REMOVE_REACTION: &str = "
mutation RemoveReaction($input: RemoveReactionInput!) {
  removeReaction(input: $input) {
    subject { id reactionGroups { content viewerHasReacted reactors { totalCount } } }
  }
}";

pub const ADD_COMMENT: &str = "
mutation AddComment($input: AddCommentInput!) {
  addComment(input: $input) { commentEdge { node { id url } } }
}";
