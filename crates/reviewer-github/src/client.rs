//! `Client<T>`: the real [`GitHub`] implementation over any [`Transport`].

use std::collections::HashSet;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api::{GitHub, WriteObserver, WriteRequest};
use crate::attachments::{self, AttachmentLink};
use crate::catalog::{self, Access, OperationId};
use crate::error::{Error, GraphQlError, Result};
use crate::gh::GhTransport;
use crate::queries;
use crate::transport::{Transport, classify_graphql_errors};
use crate::types::*;
use crate::wire::{self, decode};

/// Upper bound on pages for one connection; protects against a cursor that never advances.
const MAX_PAGES: usize = 500;

pub struct Client<T: Transport> {
    transport: T,
    observer: Option<Arc<dyn WriteObserver>>,
}

impl Client<GhTransport> {
    /// A client over the `gh` CLI, found on `path` (or the inherited PATH when `None`).
    pub fn gh(path: Option<std::ffi::OsString>) -> Self {
        Client::new(path.map(GhTransport::with_path).unwrap_or_default())
    }
}

impl<T: Transport> Client<T> {
    pub fn new(transport: T) -> Self {
        Client {
            transport,
            observer: None,
        }
    }

    /// Installs the hook called after every write attempt (the audit log).
    pub fn with_write_observer(mut self, observer: Arc<dyn WriteObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    // -- plumbing --------------------------------------------------------------------------------

    /// Every request goes through here, tagged with the catalog operation it implements.
    fn request(
        &self,
        op: OperationId,
        access: Access,
        query: &str,
        variables: &Value,
    ) -> Result<Value> {
        debug_assert_eq!(
            catalog::operation(op).access,
            access,
            "{op:?} used with the wrong access"
        );
        self.transport.graphql(query, variables)
    }

    /// A read that must fully succeed: partial data with errors becomes a typed error.
    fn read(&self, op: OperationId, query: &str, variables: &Value) -> Result<Value> {
        match self.request(op, Access::Read, query, variables) {
            Err(Error::GraphQl { errors, data }) => Err(classify_graphql_errors(errors, data)),
            other => other,
        }
    }

    fn read_as<D: DeserializeOwned>(
        &self,
        op: OperationId,
        query: &str,
        variables: &Value,
        path: &[&str],
    ) -> Result<D> {
        let data = self.read(op, query, variables)?;
        decode(&format!("{op:?}"), take_path(data, path, op)?)
    }

    /// Follows `pageInfo` cursors of the connection at `path`, collecting its non-null nodes.
    fn paginate(
        &self,
        op: OperationId,
        query: &str,
        mut variables: Value,
        path: &[&str],
        first_cursor: Option<String>,
    ) -> Result<Vec<Value>> {
        let mut nodes = Vec::new();
        let mut after = first_cursor;
        let mut seen = HashSet::new();
        for _ in 0..MAX_PAGES {
            variables["after"] = json!(after);
            let data = self.read(op, query, &variables)?;
            let mut connection = take_path(data, path, op)?;
            if let Some(Value::Array(page)) = connection.get_mut("nodes").map(Value::take) {
                nodes.extend(page.into_iter().filter(|n| !n.is_null()));
            }
            let page_info = connection.get_mut("pageInfo").map(Value::take);
            let page_info: wire::PageInfo =
                decode(&format!("{op:?} pageInfo"), page_info.unwrap_or_default())?;
            if !page_info.has_next_page {
                return Ok(nodes);
            }
            let cursor = page_info.end_cursor.ok_or_else(|| {
                Error::malformed(&format!("{op:?}"), "hasNextPage without endCursor")
            })?;
            if !seen.insert(cursor.clone()) {
                return Err(Error::malformed(
                    &format!("{op:?}"),
                    "pagination cursor repeated",
                ));
            }
            after = Some(cursor);
        }
        Err(Error::malformed(
            &format!("{op:?}"),
            format!("more than {MAX_PAGES} pages"),
        ))
    }

    fn write<R>(
        &self,
        request: WriteRequest,
        query: &str,
        variables: Value,
        parse: impl FnOnce(Value) -> Result<R>,
        id_of: impl Fn(&R) -> &str,
    ) -> Result<R> {
        validate_write(&request)?;
        let op = request.operation();
        let result = match self.request(op, Access::Write, query, &variables) {
            // A mutation that returned errors did not do what was asked, even with partial data.
            Err(Error::GraphQl { errors, data }) => Err(classify_graphql_errors(errors, data)),
            other => other,
        }
        .and_then(parse);
        if let Some(observer) = &self.observer {
            observer.on_write(&request, result.as_ref().map(&id_of));
        }
        result
    }

    fn pr_vars(pr: &PrRef) -> Value {
        json!({ "owner": pr.repo.owner, "name": pr.repo.name, "number": pr.number })
    }

    fn pr_connection(
        &self,
        op: OperationId,
        query: &str,
        pr: &PrRef,
        field: &str,
    ) -> Result<Vec<Value>> {
        self.paginate(
            op,
            query,
            Self::pr_vars(pr),
            &["repository", "pullRequest", field],
            None,
        )
    }

    /// Runs an aliased per-PR query in chunks and hands each alias's `pullRequest` (or `None`
    /// when it did not resolve) to `each`.
    fn aliased<R>(
        &self,
        op: OperationId,
        prs: &[PrRef],
        build: fn(&[PrRef]) -> (String, Value),
        mut each: impl FnMut(&PrRef, Option<Value>) -> Result<R>,
    ) -> Result<Vec<R>> {
        let mut out = Vec::with_capacity(prs.len());
        for chunk in prs.chunks(queries::MAX_ALIASES) {
            let (query, vars) = build(chunk);
            let data = match self.request(op, Access::Read, &query, &vars) {
                Ok(data) => data,
                // Missing PRs come back as null aliases with NOT_FOUND / FORBIDDEN errors.
                Err(Error::GraphQl {
                    errors,
                    data: Some(data),
                }) if errors.iter().all(is_per_alias) => data,
                Err(Error::NotFound { .. }) => Value::Null,
                Err(e) => return Err(e),
            };
            for (i, pr) in chunk.iter().enumerate() {
                let node = data
                    .get(queries::alias(i))
                    .and_then(|repo| repo.get("pullRequest"))
                    .filter(|v| !v.is_null())
                    .cloned();
                out.push(each(pr, node)?);
            }
        }
        Ok(out)
    }

    /// Threads of a PR with all their comments. `op` is R7, or R10 when collecting a pending
    /// review's threads.
    fn threads(&self, op: OperationId, pr: &PrRef) -> Result<Vec<ReviewThread>> {
        let raw = self.pr_connection(op, queries::REVIEW_THREADS, pr, "reviewThreads")?;
        let mut threads = Vec::with_capacity(raw.len());
        for value in raw {
            let mut thread: wire::Thread = decode("review thread", value)?;
            let first_page = std::mem::take(&mut thread.comments.nodes);
            let mut comments: Vec<ReviewComment> =
                first_page.into_iter().flatten().map(Into::into).collect();
            if thread.comments.page_info.has_next_page {
                let more = self.paginate(
                    op,
                    queries::THREAD_COMMENTS,
                    json!({ "id": thread.id }),
                    &["node", "comments"],
                    thread.comments.page_info.end_cursor.clone(),
                )?;
                for c in more {
                    comments.push(decode::<wire::Comment>("review comment", c)?.into());
                }
            }
            threads.push(thread.into_thread(comments));
        }
        Ok(threads)
    }
}

fn is_per_alias(e: &GraphQlError) -> bool {
    (e.is_kind("NOT_FOUND") || e.is_kind("FORBIDDEN"))
        && e.path.first().is_some_and(|p| p.starts_with("pr"))
}

/// An R13 subject that no longer resolves (deleted, or hidden from the account): its node is null.
fn is_missing_node(e: &GraphQlError) -> bool {
    (e.is_kind("NOT_FOUND") || e.is_kind("FORBIDDEN"))
        && e.path.first().is_some_and(|p| p == "nodes")
}

/// Walks `path` into `data`; a null on the way means the object did not resolve.
fn take_path(mut data: Value, path: &[&str], op: OperationId) -> Result<Value> {
    for key in path {
        data = match data.get_mut(*key).map(Value::take) {
            Some(Value::Null) => {
                return Err(Error::NotFound {
                    message: format!("{op:?}: `{key}` did not resolve"),
                });
            }
            Some(v) => v,
            None => {
                return Err(Error::malformed(
                    &format!("{op:?}"),
                    format!("missing `{key}`"),
                ));
            }
        };
    }
    Ok(data)
}

fn decode_all<W: DeserializeOwned, O: From<W>>(
    context: &str,
    values: Vec<Value>,
) -> Result<Vec<O>> {
    values
        .into_iter()
        .map(|v| decode::<W>(context, v).map(O::from))
        .collect()
}

fn side(s: DiffSide) -> &'static str {
    match s {
        DiffSide::Left => "LEFT",
        DiffSide::Right => "RIGHT",
    }
}

fn str_at<'a>(value: &'a Value, pointer: &str, context: &str) -> Result<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::malformed(context, format!("missing {pointer}")))
}

fn created_comment(value: &Value, pointer: &str, context: &str) -> Result<CreatedComment> {
    let node = value
        .pointer(pointer)
        .ok_or_else(|| Error::malformed(context, format!("missing {pointer}")))?;
    Ok(CreatedComment {
        comment_id: str_at(node, "/id", context)?.to_owned(),
        url: node.get("url").and_then(Value::as_str).map(str::to_owned),
    })
}

/// Rejects writes GitHub would refuse for their shape alone, before anything is sent. Neither
/// the client nor the fake records or reports these as writes.
pub(crate) fn validate_write(request: &WriteRequest) -> Result<()> {
    fn need(value: &str, what: &str) -> Result<()> {
        if value.trim().is_empty() {
            Err(Error::InvalidInput(format!("{what} must not be empty")))
        } else {
            Ok(())
        }
    }
    match request {
        WriteRequest::StartReview(i) => {
            need(&i.pull_request_id, "pull request id")?;
            need(&i.commit_oid, "commit OID")
        }
        WriteRequest::AddReviewThread(i) => {
            need(&i.review_id, "review id")?;
            need(&i.path, "path")?;
            need(&i.body, "thread body")?;
            if let ThreadAnchor::Line { line, side, start } = &i.anchor {
                if *line == 0 {
                    return Err(Error::InvalidInput("line numbers start at 1".into()));
                }
                if let Some(start) = start
                    && (start.line == 0 || (start.side == *side && start.line > *line))
                {
                    return Err(Error::InvalidInput(format!(
                        "range start {} comes after line {line}",
                        start.line
                    )));
                }
            }
            Ok(())
        }
        WriteRequest::AddReviewReply(i) => {
            need(&i.review_id, "review id")?;
            need(&i.thread_id, "thread id")?;
            need(&i.body, "reply body")
        }
        WriteRequest::SubmitReview(i) => need(&i.review_id, "review id"),
        WriteRequest::DeleteReview(i) => need(&i.review_id, "review id"),
        WriteRequest::ReplyNow(i) => {
            need(&i.thread_id, "thread id")?;
            need(&i.body, "reply body")
        }
        WriteRequest::SetThreadResolved(i) => need(&i.thread_id, "thread id"),
        WriteRequest::AddPrComment(i) => {
            need(&i.pull_request_id, "pull request id")?;
            need(&i.body, "comment body")
        }
        WriteRequest::SetAssigned(i) => {
            need(&i.pull_request_id, "pull request id")?;
            need(&i.user_id, "user id")
        }
        WriteRequest::SetReaction(i) => need(&i.subject_id, "comment id"),
        WriteRequest::UploadAttachment(i) => {
            need(&i.name, "file name")?;
            need(&i.content_type, "media type")?;
            if i.repository_database_id == 0 {
                return Err(Error::InvalidInput("repository id must not be 0".into()));
            }
            if i.bytes == 0 {
                return Err(Error::InvalidInput("the file is empty".into()));
            }
            Ok(())
        }
    }
}

/// W11's path and query on the upload host.
fn upload_path(input: &UploadAttachment) -> Result<String> {
    let url = reqwest::Url::parse_with_params(
        "https://uploads.github.com/user-attachments/assets",
        &[
            ("name", input.name.as_str()),
            ("content_type", input.content_type.as_str()),
            ("repository_id", &input.repository_database_id.to_string()),
        ],
    )
    .map_err(|e| Error::InvalidInput(e.to_string()))?;
    Ok(format!(
        "{}?{}",
        url.path().trim_start_matches('/'),
        url.query().unwrap_or("")
    ))
}

impl<T: Transport> GitHub for Client<T> {
    fn viewer(&self) -> Result<Viewer> {
        let data = self.read(OperationId::R1, queries::VIEWER, &json!({}))?;
        Ok(decode::<wire::ViewerData>("viewer", data)?.into())
    }

    fn repository(&self, repo: &RepoRef) -> Result<RepositoryInfo> {
        let vars = json!({ "owner": repo.owner, "name": repo.name });
        let repository: wire::Repository =
            self.read_as(OperationId::R2, queries::REPOSITORY, &vars, &["repository"])?;
        repository.into_info()
    }

    fn open_pull_requests(&self, repo: &RepoRef) -> Result<Vec<PullRequestSummary>> {
        let vars = json!({ "owner": repo.owner, "name": repo.name });
        let raw = self.paginate(
            OperationId::R3,
            queries::OPEN_PULL_REQUESTS,
            vars,
            &["repository", "pullRequests"],
            None,
        )?;
        let mut prs: Vec<PullRequestSummary> =
            decode_all::<wire::PrSummary, _>("pull request", raw)?;
        let mut seen = HashSet::new();
        prs.retain(|p| seen.insert(p.number));
        Ok(prs)
    }

    fn search_pull_requests(
        &self,
        repo: &RepoRef,
        filter: SearchFilter,
    ) -> Result<Vec<PullRequestSummary>> {
        let query = format!("repo:{repo} is:pr is:open {}", filter.qualifier());
        let raw = self.paginate(
            OperationId::R4,
            queries::SEARCH_PULL_REQUESTS,
            json!({ "query": query }),
            &["search"],
            None,
        )?;
        let prs = raw
            .into_iter()
            .filter(|n| n.get("__typename").and_then(Value::as_str) == Some("PullRequest"));
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for value in prs {
            let pr: PullRequestSummary = decode::<wire::PrSummary>("search result", value)?.into();
            if seen.insert(pr.number) {
                out.push(pr);
            }
        }
        Ok(out)
    }

    fn poll_pull_requests(&self, prs: &[PrRef]) -> Result<Vec<PrPoll>> {
        self.aliased(OperationId::R5, prs, queries::poll, |pr, node| {
            let snapshot = node
                .map(|n| decode::<wire::Poll>("poll", n).map(PrSnapshot::from))
                .transpose()?;
            Ok(PrPoll {
                pr: pr.clone(),
                snapshot,
            })
        })
    }

    fn pull_request_details(&self, pr: &PrRef) -> Result<PullRequestDetails> {
        let details: wire::PrDetails = self.read_as(
            OperationId::R6,
            queries::PULL_REQUEST_DETAILS,
            &Self::pr_vars(pr),
            &["repository", "pullRequest"],
        )?;
        Ok(details.into())
    }

    fn review_threads(&self, pr: &PrRef) -> Result<Vec<ReviewThread>> {
        self.threads(OperationId::R7, pr)
    }

    fn reviews(&self, pr: &PrRef) -> Result<Vec<Review>> {
        let raw = self.pr_connection(OperationId::R8, queries::REVIEWS, pr, "reviews")?;
        decode_all::<wire::ReviewWire, _>("review", raw)
    }

    fn conversation_comments(&self, pr: &PrRef) -> Result<Vec<ConversationComment>> {
        let raw = self.pr_connection(
            OperationId::R9,
            queries::CONVERSATION_COMMENTS,
            pr,
            "comments",
        )?;
        decode_all::<wire::IssueCommentWire, _>("conversation comment", raw)
    }

    fn pending_review(&self, pr: &PrRef) -> Result<Option<PendingReview>> {
        let reviews: Value = self.read_as(
            OperationId::R10,
            queries::PENDING_REVIEWS,
            &Self::pr_vars(pr),
            &["repository", "pullRequest", "reviews", "nodes"],
        )?;
        let reviews: Vec<Option<wire::PendingReviewWire>> = decode("pending reviews", reviews)?;
        let Some(review) = reviews.into_iter().flatten().find(|r| r.viewer_did_author) else {
            return Ok(None);
        };
        let threads = self
            .threads(OperationId::R10, pr)?
            .into_iter()
            .filter(|t| {
                t.comments
                    .iter()
                    .any(|c| c.review_id.as_deref() == Some(review.id.as_str()))
            })
            .collect();
        Ok(Some(review.into_pending(threads)))
    }

    fn ci_status(&self, prs: &[PrRef]) -> Result<Vec<CiStatus>> {
        self.aliased(
            OperationId::R11,
            prs,
            queries::ci_status,
            |pr, node| match node {
                Some(n) => Ok(decode::<wire::CiWire>("ci status", n)?.into_status(pr.clone())),
                None => Ok(CiStatus {
                    pr: pr.clone(),
                    head_oid: None,
                    rollup: None,
                }),
            },
        )
    }

    fn start_review(&self, input: &StartReview) -> Result<StartedReview> {
        let vars = json!({ "input": { "pullRequestId": input.pull_request_id, "commitOID": input.commit_oid } });
        self.write(
            WriteRequest::StartReview(input.clone()),
            queries::START_REVIEW,
            vars,
            |data| {
                let id = str_at(&data, "/addPullRequestReview/pullRequestReview/id", "W1")?;
                Ok(StartedReview {
                    review_id: id.to_owned(),
                })
            },
            |r| &r.review_id,
        )
    }

    fn add_review_thread(&self, input: &AddReviewThread) -> Result<CreatedThread> {
        let mut fields = json!({
            "pullRequestReviewId": input.review_id,
            "path": input.path,
            "body": input.body,
        });
        match input.anchor.normalized() {
            ThreadAnchor::Line {
                line,
                side: s,
                start,
            } => {
                fields["subjectType"] = json!("LINE");
                fields["line"] = json!(line);
                fields["side"] = json!(side(s));
                if let Some(start) = start {
                    fields["startLine"] = json!(start.line);
                    fields["startSide"] = json!(side(start.side));
                }
            }
            ThreadAnchor::File => fields["subjectType"] = json!("FILE"),
        }
        self.write(
            WriteRequest::AddReviewThread(input.clone()),
            queries::ADD_REVIEW_THREAD,
            json!({ "input": fields }),
            |data| {
                let thread = data
                    .pointer("/addPullRequestReviewThread/thread")
                    .filter(|t| !t.is_null());
                let thread = thread.ok_or_else(|| Error::malformed("W2", "no thread returned"))?;
                Ok(CreatedThread {
                    thread_id: str_at(thread, "/id", "W2")?.to_owned(),
                    comment_id: str_at(thread, "/comments/nodes/0/id", "W2")?.to_owned(),
                })
            },
            |t| &t.thread_id,
        )
    }

    fn add_review_reply(&self, input: &AddReviewReply) -> Result<CreatedComment> {
        let vars = json!({ "input": {
            "pullRequestReviewId": input.review_id,
            "pullRequestReviewThreadId": input.thread_id,
            "body": input.body,
        }});
        self.write(
            WriteRequest::AddReviewReply(input.clone()),
            queries::ADD_REVIEW_THREAD_REPLY,
            vars,
            |data| created_comment(&data, "/addPullRequestReviewThreadReply/comment", "W3"),
            |c| &c.comment_id,
        )
    }

    fn submit_review(&self, input: &SubmitReview) -> Result<SubmittedReview> {
        let event = match input.event {
            ReviewEvent::Comment => "COMMENT",
            ReviewEvent::Approve => "APPROVE",
            ReviewEvent::RequestChanges => "REQUEST_CHANGES",
        };
        let vars = json!({ "input": { "pullRequestReviewId": input.review_id, "event": event, "body": input.body } });
        self.write(
            WriteRequest::SubmitReview(input.clone()),
            queries::SUBMIT_REVIEW,
            vars,
            |data| {
                let review = data
                    .pointer("/submitPullRequestReview/pullRequestReview")
                    .cloned()
                    .ok_or_else(|| Error::malformed("W4", "no review returned"))?;
                Ok(SubmittedReview {
                    review_id: str_at(&review, "/id", "W4")?.to_owned(),
                    state: decode("W4 state", review["state"].clone())?,
                    url: review.get("url").and_then(Value::as_str).map(str::to_owned),
                })
            },
            |r| &r.review_id,
        )
    }

    fn delete_review(&self, input: &DeleteReview) -> Result<()> {
        let vars = json!({ "input": { "pullRequestReviewId": input.review_id } });
        let id = input.review_id.clone();
        self.write(
            WriteRequest::DeleteReview(input.clone()),
            queries::DELETE_REVIEW,
            vars,
            |data| {
                str_at(&data, "/deletePullRequestReview/pullRequestReview/id", "W5")?;
                Ok(id)
            },
            |id| id.as_str(),
        )
        .map(drop)
    }

    fn reply_now(&self, input: &ReplyNow) -> Result<CreatedComment> {
        let vars = json!({ "input": { "pullRequestReviewThreadId": input.thread_id, "body": input.body } });
        self.write(
            WriteRequest::ReplyNow(input.clone()),
            queries::ADD_REVIEW_THREAD_REPLY,
            vars,
            |data| created_comment(&data, "/addPullRequestReviewThreadReply/comment", "W6"),
            |c| &c.comment_id,
        )
    }

    fn set_thread_resolved(&self, input: &SetThreadResolved) -> Result<ThreadResolution> {
        let (query, field) = if input.resolved {
            (queries::RESOLVE_THREAD, "resolveReviewThread")
        } else {
            (queries::UNRESOLVE_THREAD, "unresolveReviewThread")
        };
        self.write(
            WriteRequest::SetThreadResolved(input.clone()),
            query,
            json!({ "input": { "threadId": input.thread_id } }),
            |data| {
                let thread = data
                    .pointer(&format!("/{field}/thread"))
                    .ok_or_else(|| Error::malformed("W7", "no thread"))?;
                Ok(ThreadResolution {
                    thread_id: str_at(thread, "/id", "W7")?.to_owned(),
                    is_resolved: thread
                        .get("isResolved")
                        .and_then(Value::as_bool)
                        .unwrap_or(input.resolved),
                })
            },
            |r| &r.thread_id,
        )
    }

    fn assignable_users(&self, repo: &RepoRef) -> Result<Vec<AssignableUser>> {
        let vars = json!({ "owner": repo.owner, "name": repo.name });
        let raw = self.paginate(
            OperationId::R12,
            queries::ASSIGNABLE_USERS,
            vars,
            &["repository", "assignableUsers"],
            None,
        )?;
        decode_all::<wire::AssignableUserWire, _>("assignable user", raw)
    }

    fn attachment_links(&self, subjects: &[String]) -> Result<Vec<AttachmentLink>> {
        let op = OperationId::R13;
        let mut links: Vec<AttachmentLink> = Vec::new();
        for chunk in subjects.chunks(queries::MAX_NODES) {
            let vars = json!({ "ids": chunk });
            let data = match self.request(op, Access::Read, queries::ATTACHMENT_LINKS, &vars) {
                Ok(data) => data,
                Err(Error::GraphQl {
                    errors,
                    data: Some(data),
                }) if errors.iter().all(is_missing_node) => data,
                Err(Error::GraphQl { errors, data }) => {
                    return Err(classify_graphql_errors(errors, data));
                }
                Err(e) => return Err(e),
            };
            let nodes: Vec<Option<wire::RenderedBody>> =
                decode("R13", take_path(data, &["nodes"], op)?)?;
            // Nodes of other types come back without the fields asked for.
            for node in nodes.into_iter().flatten() {
                let (Some(id), Some(html)) = (node.id, node.body_html) else {
                    continue;
                };
                for link in attachments::links_in_html(&id, &html) {
                    if !links.iter().any(|known| known.key == link.key) {
                        links.push(link);
                    }
                }
            }
        }
        Ok(links)
    }

    fn set_assigned(&self, input: &SetAssigned) -> Result<Assignment> {
        let (query, field) = if input.assigned {
            (queries::ADD_ASSIGNEES, "addAssigneesToAssignable")
        } else {
            (queries::REMOVE_ASSIGNEES, "removeAssigneesFromAssignable")
        };
        let vars = json!({
            "input": { "assignableId": input.pull_request_id, "assigneeIds": [input.user_id] }
        });
        self.write(
            WriteRequest::SetAssigned(input.clone()),
            query,
            vars,
            |data| {
                let assignable = data
                    .pointer(&format!("/{field}/assignable"))
                    .cloned()
                    .ok_or_else(|| Error::malformed("W9", "no assignable"))?;
                Ok(wire::decode::<wire::AssignableWire>("W9", assignable)?.into())
            },
            |a: &Assignment| &a.pull_request_id,
        )
    }

    fn set_reaction(&self, input: &SetReaction) -> Result<Reactions> {
        let (query, field) = if input.reacted {
            (queries::ADD_REACTION, "addReaction")
        } else {
            (queries::REMOVE_REACTION, "removeReaction")
        };
        let vars = json!({ "input": { "subjectId": input.subject_id, "content": input.content } });
        self.write(
            WriteRequest::SetReaction(input.clone()),
            query,
            vars,
            |data| {
                let subject = data
                    .pointer(&format!("/{field}/subject"))
                    .cloned()
                    .ok_or_else(|| Error::malformed("W10", "no subject"))?;
                Ok(wire::decode::<wire::ReactionSubjectWire>("W10", subject)?.into())
            },
            |r: &Reactions| &r.subject_id,
        )
    }

    fn add_pr_comment(&self, input: &AddPrComment) -> Result<CreatedComment> {
        let vars = json!({ "input": { "subjectId": input.pull_request_id, "body": input.body } });
        self.write(
            WriteRequest::AddPrComment(input.clone()),
            queries::ADD_COMMENT,
            vars,
            |data| created_comment(&data, "/addComment/commentEdge/node", "W8"),
            |c| &c.comment_id,
        )
    }

    fn upload_attachment(
        &self,
        input: &UploadAttachment,
        bytes: &[u8],
    ) -> Result<UploadedAttachment> {
        let request = WriteRequest::UploadAttachment(input.clone());
        validate_write(&request)?;
        if bytes.len() as u64 != input.bytes {
            return Err(Error::InvalidInput(format!(
                "{} bytes described, {} given",
                input.bytes,
                bytes.len()
            )));
        }
        let result = upload_path(input)
            .and_then(|path| self.transport.upload(&path, bytes))
            .and_then(|body| {
                let url = body
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|url| url.starts_with("https://"))
                    .ok_or_else(|| Error::malformed("W11", "no asset url"))?;
                Ok(UploadedAttachment {
                    url: url.to_owned(),
                })
            });
        if let Some(observer) = &self.observer {
            observer.on_write(&request, result.as_ref().map(|u| u.url.as_str()));
        }
        result
    }
}
