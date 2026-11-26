//! `FakeGitHub`: an in-memory GitHub at the typed-operation level, for behaviour tests in other
//! crates. It holds PR state, enforces the rules GitHub enforces on the review flow, records
//! every call in order and can be told to fail.
//!
//! ```
//! use reviewer_github::fake::{FakeGitHub, NewPullRequest};
//! use reviewer_github::{GitHub, RepoRef, StartReview, OperationId};
//!
//! let gh = FakeGitHub::new("me");
//! let repo = RepoRef::new("acme", "widgets");
//! gh.add_repository(&repo, "main");
//! let pr = gh.add_pull_request(&repo, NewPullRequest::new(7, "main", "feature").author("alice"));
//! let review = gh
//!     .start_review(&StartReview { pull_request_id: gh.pull_request_id(&pr), commit_oid: gh.head_oid(&pr) })
//!     .unwrap();
//! assert_eq!(gh.write_operations(), vec![OperationId::W1]);
//! assert!(gh.pending_review_of(&pr).is_some_and(|r| r.id == review.review_id));
//! ```
//!
//! Behaviour worth knowing:
//! - Each user has at most one pending review per PR; a second W1 fails like GitHub does.
//! - Pending reviews and their comments are visible only to the viewer.
//! - Every review comment belongs to a review: threads and replies scripted for other users,
//!   and W6 replies, each create a submitted `COMMENTED` review with an empty body, as GitHub does.
//! - Attachments (R13): [`FakeGitHub::add_attachment`] uploads an image or video. R13 then hands
//!   out a signed link to it, with a fresh `jwt` on every read, for any subject whose body links
//!   it (`https://github.com/user-attachments/assets/<uuid>`); [`FakeGitHub::attachment_file`]
//!   serves such a link's bytes, as `private-user-images.githubusercontent.com` would. W11
//!   uploads one the same way (images and videos only, to a repository you can write to; any
//!   other answers "not found", as GitHub does), keyed `00000000-0000-4000-8000-<number>`.
//! - Scripting helpers (`push`, `add_thread`, `merge`, …) act as "someone else" and are not
//!   recorded as writes or reads, and injected failures don't apply to them. They panic on
//!   unknown repositories, PRs or threads, since that is a mistake in the test's setup.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::api::{GitHub, WriteObserver, WriteRequest};
use crate::attachments::{ATTACHMENT_HOST, AttachmentKind, AttachmentLink, attachment_keys};
use crate::catalog::OperationId;
use crate::client::validate_write;
use crate::error::{Error, Result};
use crate::types::*;

/// A write the fake received, with what it answered.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedWrite {
    pub request: WriteRequest,
    /// The node id created or changed, or the error returned.
    pub result: Result<String>,
}

impl RecordedWrite {
    pub fn operation(&self) -> OperationId {
        self.request.operation()
    }
    pub fn succeeded(&self) -> bool {
        self.result.is_ok()
    }
}

/// A read the fake served (or failed). `target` is `owner/name`, `owner/name#N`, a
/// comma-separated list of those for the aliased reads, or empty for R1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRead {
    pub operation: OperationId,
    pub target: String,
}

/// A PR to seed. Object ids default to deterministic fake hex derived from the branch names;
/// tests backed by real fixture repositories should pass the real ones.
#[derive(Debug, Clone)]
pub struct NewPullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub author: Author,
    /// The author's profile name (none by default).
    pub author_name: Option<String>,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub is_draft: bool,
    /// Owner of the fork the head branch lives in, for cross-repository PRs.
    pub fork_owner: Option<String>,
    /// Logins of the assignees; their avatars are [`avatar_url`]s.
    pub assignees: Vec<String>,
}

/// The avatar URL the fake reports for a login (the author's and assignees'): on GitHub's avatar
/// host, at [`AVATAR_SIZE`] pixels, and obviously synthetic.
pub fn avatar_url(login: &str) -> String {
    format!("https://avatars.githubusercontent.com/fake/{login}?s={AVATAR_SIZE}")
}

fn assignee(login: &str) -> Assignee {
    Assignee {
        login: login.to_owned(),
        name: None,
        avatar_url: Some(avatar_url(login)),
    }
}

impl NewPullRequest {
    pub fn new(number: u64, base_ref_name: &str, head_ref_name: &str) -> Self {
        NewPullRequest {
            number,
            title: format!("PR #{number}"),
            body: String::new(),
            author: Author::user("author"),
            author_name: None,
            base_ref_name: base_ref_name.to_owned(),
            base_ref_oid: fake_oid(&format!("base:{base_ref_name}")),
            head_ref_name: head_ref_name.to_owned(),
            head_ref_oid: fake_oid(&format!("head:{head_ref_name}")),
            is_draft: false,
            fork_owner: None,
            assignees: Vec::new(),
        }
    }
    pub fn assignee(mut self, login: &str) -> Self {
        self.assignees.push(login.to_owned());
        self
    }
    pub fn title(mut self, title: &str) -> Self {
        self.title = title.to_owned();
        self
    }
    pub fn body(mut self, body: &str) -> Self {
        self.body = body.to_owned();
        self
    }
    pub fn author(mut self, author: impl Into<Author>) -> Self {
        self.author = author.into();
        self
    }
    pub fn author_name(mut self, name: &str) -> Self {
        self.author_name = Some(name.to_owned());
        self
    }
    pub fn base_oid(mut self, oid: &str) -> Self {
        self.base_ref_oid = oid.to_owned();
        self
    }
    pub fn head_oid(mut self, oid: &str) -> Self {
        self.head_ref_oid = oid.to_owned();
        self
    }
    pub fn draft(mut self) -> Self {
        self.is_draft = true;
        self
    }
    pub fn from_fork(mut self, owner: &str) -> Self {
        self.fork_owner = Some(owner.to_owned());
        self
    }
}

/// A thread to seed with [`FakeGitHub::add_thread`].
#[derive(Debug, Clone)]
pub struct NewThread {
    pub author: Author,
    pub path: String,
    pub anchor: ThreadAnchor,
    pub body: String,
    /// Commit the thread is written on; defaults to the PR's current head.
    pub commit_oid: Option<String>,
    /// Put the first comment in this review (e.g. a pending review started on the website)
    /// instead of a new submitted one.
    pub review_id: Option<String>,
}

impl NewThread {
    pub fn line(path: &str, line: u32, body: &str) -> Self {
        NewThread {
            author: Author::user("reviewer"),
            path: path.to_owned(),
            anchor: ThreadAnchor::Line {
                line,
                side: DiffSide::Right,
                start: None,
            },
            body: body.to_owned(),
            commit_oid: None,
            review_id: None,
        }
    }
    pub fn file(path: &str, body: &str) -> Self {
        NewThread {
            anchor: ThreadAnchor::File,
            ..NewThread::line(path, 1, body)
        }
    }
    /// Turns a line thread into a range starting at `start` (same side).
    pub fn from_line(mut self, start: u32) -> Self {
        if let ThreadAnchor::Line { side, start: s, .. } = &mut self.anchor {
            *s = Some(LineStart {
                line: start,
                side: *side,
            });
        }
        self
    }
    pub fn left(mut self) -> Self {
        if let ThreadAnchor::Line { side, start, .. } = &mut self.anchor {
            *side = DiffSide::Left;
            if let Some(s) = start {
                s.side = DiffSide::Left;
            }
        }
        self
    }
    pub fn by(mut self, author: impl Into<Author>) -> Self {
        self.author = author.into();
        self
    }
    pub fn at_commit(mut self, oid: &str) -> Self {
        self.commit_oid = Some(oid.to_owned());
        self
    }
    pub fn in_review(mut self, review_id: &str) -> Self {
        self.review_id = Some(review_id.to_owned());
        self
    }
}

#[derive(Clone, Default)]
pub struct FakeGitHub {
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    viewer: String,
    viewer_teams: Vec<(String, String)>,
    repos: Vec<Repo>,
    next_id: u64,
    clock: u64,
    writes: Vec<RecordedWrite>,
    reads: Vec<RecordedRead>,
    write_attempts: usize,
    failures: Vec<Failure>,
    offline: bool,
    observer: Option<Arc<dyn WriteObserver>>,
    /// Uploaded attachments by key (the uuid, lower-cased).
    attachments: HashMap<String, Attachment>,
}

/// An image or video uploaded to GitHub (R13).
struct Attachment {
    /// The number in the signed link's file name (`<number>-<uuid>.<extension>`).
    number: u64,
    extension: String,
    kind: AttachmentKind,
    bytes: Vec<u8>,
}

struct Repo {
    info: RepositoryInfo,
    prs: Vec<Pr>,
    /// Who can be assigned to its PRs (R12, W9).
    assignable: Vec<AssignableUser>,
}

struct Pr {
    summary: PullRequestSummary,
    body: String,
    labels: Vec<Label>,
    fork: Option<RepoRef>,
    merged_at: Option<String>,
    closed_at: Option<String>,
    /// Every head the PR has had, oldest first.
    heads: Vec<String>,
    threads: Vec<ReviewThread>,
    reviews: Vec<Review>,
    comments: Vec<ConversationComment>,
    ci: Option<CiRollup>,
}

struct Failure {
    trigger: Trigger,
    error: Error,
    /// The write takes effect, but the caller sees `error` (a lost response).
    applied: bool,
    /// `None`: fail every time.
    remaining: Option<usize>,
}

#[derive(PartialEq)]
enum Trigger {
    /// The nth write attempt overall (1-based, counting since the fake was created).
    WriteAttempt(usize),
    Operation(OperationId),
}

/// A PR's summary as GitHub sends it now: with its review status and each reviewer's verdict.
fn summary_of(p: &Pr) -> PullRequestSummary {
    let latest = latest_opinionated(&p.reviews);
    PullRequestSummary {
        // As GitHub without required reviews (`reviewDecision` null).
        review_status: ReviewStatus::from_github(None, latest.iter().map(|(_, state)| *state)),
        review_required: false,
        latest_reviews: latest
            .into_iter()
            .filter_map(|(author, state)| {
                let login = author?.login.clone();
                Some(ReviewVerdict {
                    avatar_url: Some(avatar_url(&login)),
                    login,
                    name: None,
                    state,
                })
            })
            .collect(),
        ..p.summary.clone()
    }
}

/// Each reviewer's latest approval or change request (`latestOpinionatedReviews`), in the order
/// those were given.
fn latest_opinionated(reviews: &[Review]) -> Vec<(Option<&Author>, ReviewState)> {
    let mut latest: Vec<(Option<&Author>, ReviewState)> = Vec::new();
    for review in reviews {
        if !matches!(
            review.state,
            ReviewState::Approved | ReviewState::ChangesRequested
        ) {
            continue;
        }
        let author = review.author.as_ref();
        let login = |a: Option<&Author>| a.map(|a| a.login.clone());
        latest.retain(|(other, _)| login(*other) != login(author));
        latest.push((author, review.state));
    }
    latest
}

/// Adds one reaction of `content` (yours with `viewer`) to a subject's, or (`add` false) takes one
/// back; kinds nobody's left disappear.
fn react(reactions: &mut Vec<Reaction>, content: ReactionContent, add: bool, viewer: bool) {
    let at = reactions.iter().position(|r| r.content == content);
    match (at, add) {
        (Some(at), true) => {
            let reaction = &mut reactions[at];
            if !(viewer && reaction.viewer_reacted) {
                reaction.count += 1;
                reaction.viewer_reacted |= viewer;
            }
        }
        (None, true) => reactions.push(Reaction {
            content,
            count: 1,
            viewer_reacted: viewer,
        }),
        (Some(at), false) => {
            let reaction = &mut reactions[at];
            if !viewer || reaction.viewer_reacted {
                reaction.count = reaction.count.saturating_sub(1);
                if viewer {
                    reaction.viewer_reacted = false;
                }
            }
            if reaction.count == 0 {
                reactions.remove(at);
            }
        }
        (None, false) => {}
    }
}

/// A reaction's subject inside `State`: a review, a thread comment or a conversation comment.
#[derive(Clone, Copy)]
enum SubjectAt {
    Review(At, usize),
    ThreadComment(At, usize, usize),
    Comment(At, usize),
}

/// Where a PR lives inside `State`.
#[derive(Clone, Copy)]
struct At {
    repo: usize,
    pr: usize,
}

fn fake_oid(seed: &str) -> String {
    // FNV-1a, widened to 40 hex digits. Deterministic and obviously synthetic.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in seed.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}{:016x}{:08x}", h.rotate_left(17), (h >> 32) as u32)
}

fn not_found(what: &str) -> Error {
    Error::NotFound {
        message: format!("Could not resolve to a node with the global id of '{what}'."),
    }
}

impl State {
    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}_fake{}", self.next_id)
    }

    /// Fake time: one minute per event from 2026-01-01T00:00:00Z.
    fn now(&mut self) -> String {
        self.clock += 1;
        let minutes = self.clock;
        let day = minutes / 1440;
        format!(
            "2026-{:02}-{:02}T{:02}:{:02}:00Z",
            1 + day / 28,
            1 + day % 28,
            (minutes % 1440) / 60,
            minutes % 60
        )
    }

    fn find_repo(&self, repo: &RepoRef) -> Result<usize> {
        self.repos
            .iter()
            .position(|r| {
                r.info.repo.owner.eq_ignore_ascii_case(&repo.owner)
                    && r.info.repo.name.eq_ignore_ascii_case(&repo.name)
            })
            .ok_or_else(|| Error::NotFound {
                message: format!("Could not resolve to a Repository with the name '{repo}'."),
            })
    }

    fn find_pr(&self, pr: &PrRef) -> Result<At> {
        let repo = self.find_repo(&pr.repo)?;
        let idx = self.repos[repo]
            .prs
            .iter()
            .position(|p| p.summary.number == pr.number)
            .ok_or_else(|| Error::NotFound {
                message: format!(
                    "Could not resolve to a PullRequest with the number of {}.",
                    pr.number
                ),
            })?;
        Ok(At { repo, pr: idx })
    }

    /// The review, thread comment or conversation comment with node id `id`.
    fn find_subject(&self, id: &str) -> Result<SubjectAt> {
        for (r, repo) in self.repos.iter().enumerate() {
            for (p, pr) in repo.prs.iter().enumerate() {
                let at = At { repo: r, pr: p };
                if let Some(i) = pr.reviews.iter().position(|x| x.id == id) {
                    return Ok(SubjectAt::Review(at, i));
                }
                if let Some(i) = pr.comments.iter().position(|x| x.id == id) {
                    return Ok(SubjectAt::Comment(at, i));
                }
                for (t, thread) in pr.threads.iter().enumerate() {
                    if let Some(i) = thread.comments.iter().position(|x| x.id == id) {
                        return Ok(SubjectAt::ThreadComment(at, t, i));
                    }
                }
            }
        }
        Err(not_found(id))
    }

    /// The markdown body of a PR, review, thread comment or conversation comment, by node id.
    fn body_of(&self, id: &str) -> Option<&str> {
        if let Ok(at) = self.find_pr_by_id(id) {
            return Some(&self.pr(at).body);
        }
        Some(match self.find_subject(id).ok()? {
            SubjectAt::Review(at, i) => &self.pr(at).reviews[i].body,
            SubjectAt::Comment(at, i) => &self.pr(at).comments[i].body,
            SubjectAt::ThreadComment(at, t, i) => &self.pr(at).threads[t].comments[i].body,
        })
    }

    fn subject_reactions(&mut self, at: SubjectAt) -> &mut Vec<Reaction> {
        match at {
            SubjectAt::Review(at, i) => &mut self.pr_mut(at).reviews[i].reactions,
            SubjectAt::Comment(at, i) => &mut self.pr_mut(at).comments[i].reactions,
            SubjectAt::ThreadComment(at, t, i) => {
                &mut self.pr_mut(at).threads[t].comments[i].reactions
            }
        }
    }

    fn find_pr_by_id(&self, id: &str) -> Result<At> {
        for (r, repo) in self.repos.iter().enumerate() {
            if let Some(p) = repo.prs.iter().position(|p| p.summary.id == id) {
                return Ok(At { repo: r, pr: p });
            }
        }
        Err(not_found(id))
    }

    fn find_review(&self, review_id: &str) -> Result<(At, usize)> {
        for (r, repo) in self.repos.iter().enumerate() {
            for (p, pr) in repo.prs.iter().enumerate() {
                if let Some(i) = pr.reviews.iter().position(|rv| rv.id == review_id) {
                    return Ok((At { repo: r, pr: p }, i));
                }
            }
        }
        Err(not_found(review_id))
    }

    fn find_thread(&self, thread_id: &str) -> Result<(At, usize)> {
        for (r, repo) in self.repos.iter().enumerate() {
            for (p, pr) in repo.prs.iter().enumerate() {
                if let Some(i) = pr.threads.iter().position(|t| t.id == thread_id) {
                    return Ok((At { repo: r, pr: p }, i));
                }
            }
        }
        Err(not_found(thread_id))
    }

    fn pr(&self, at: At) -> &Pr {
        &self.repos[at.repo].prs[at.pr]
    }

    fn pr_mut(&mut self, at: At) -> &mut Pr {
        &mut self.repos[at.repo].prs[at.pr]
    }

    fn pr_ref(&self, at: At) -> PrRef {
        self.repos[at.repo].info.repo.pr(self.pr(at).summary.number)
    }

    fn touch(&mut self, at: At) -> String {
        let now = self.now();
        self.pr_mut(at).summary.updated_at = now.clone();
        now
    }

    fn is_viewer(&self, author: &Option<Author>) -> bool {
        author.as_ref().is_some_and(|a| a.login == self.viewer)
    }

    /// The viewer's pending review on a PR, by index.
    fn viewer_pending(&self, at: At) -> Option<usize> {
        self.pr(at)
            .reviews
            .iter()
            .position(|r| r.state == ReviewState::Pending && self.is_viewer(&r.author))
    }

    /// Whether the viewer may see a comment: anything submitted, plus their own pending ones.
    fn visible(&self, pr: &Pr, c: &ReviewComment) -> bool {
        c.state == CommentState::Submitted
            || pr
                .reviews
                .iter()
                .any(|r| Some(&r.id) == c.review_id.as_ref() && self.is_viewer(&r.author))
    }

    fn visible_threads(&self, at: At) -> Vec<ReviewThread> {
        let pr = self.pr(at);
        pr.threads
            .iter()
            .filter_map(|t| {
                let comments: Vec<_> = t
                    .comments
                    .iter()
                    .filter(|c| self.visible(pr, c))
                    .cloned()
                    .collect();
                (!comments.is_empty()).then(|| ReviewThread {
                    comments,
                    ..t.clone()
                })
            })
            .collect()
    }

    fn visible_reviews(&self, at: At) -> Vec<Review> {
        self.pr(at)
            .reviews
            .iter()
            .filter(|r| r.state != ReviewState::Pending || self.is_viewer(&r.author))
            .cloned()
            .collect()
    }

    fn snapshot(&self, at: At) -> PrSnapshot {
        let pr = self.pr(at);
        let s = &pr.summary;
        let review_comments: usize = pr
            .threads
            .iter()
            .map(|t| {
                t.comments
                    .iter()
                    .filter(|c| c.state == CommentState::Submitted)
                    .count()
            })
            .sum();
        PrSnapshot {
            id: s.id.clone(),
            state: s.state,
            is_draft: s.is_draft,
            head_ref_name: s.head_ref_name.clone(),
            head_ref_oid: s.head_ref_oid.clone(),
            base_ref_name: s.base_ref_name.clone(),
            base_ref_oid: s.base_ref_oid.clone(),
            updated_at: s.updated_at.clone(),
            merged_at: pr.merged_at.clone(),
            closed_at: pr.closed_at.clone(),
            counts: ConversationCounts {
                total_comments: (pr.comments.len() + review_comments) as u64,
                conversation_comments: pr.comments.len() as u64,
                reviews: self.visible_reviews(at).len() as u64,
                review_threads: self.visible_threads(at).len() as u64,
            },
        }
    }

    fn review_url(&self, at: At, review_id: &str) -> String {
        format!(
            "{}#pullrequestreview-{}",
            self.pr(at).summary.url,
            review_id
        )
    }

    fn new_review(
        &mut self,
        at: At,
        author: Author,
        state: ReviewState,
        body: &str,
        commit: Option<String>,
    ) -> String {
        let id = self.id("PRR");
        let now = self.now();
        let url = self.review_url(at, &id);
        let submitted = (state != ReviewState::Pending).then(|| now.clone());
        let commit_oid = commit.or_else(|| Some(self.pr(at).summary.head_ref_oid.clone()));
        self.pr_mut(at).reviews.push(Review {
            id: id.clone(),
            author: Some(author),
            state,
            body: body.to_owned(),
            created_at: now.clone(),
            submitted_at: submitted,
            updated_at: now,
            commit_oid,
            url,
            is_minimized: false,
            reactions: Vec::new(),
        });
        id
    }

    /// Adds a comment to a thread on behalf of `review_id`'s author.
    fn push_comment(
        &mut self,
        at: At,
        thread: usize,
        review_id: &str,
        body: &str,
    ) -> Result<String> {
        let (_, ri) = self.find_review(review_id)?;
        let review = self.pr(at).reviews[ri].clone();
        let id = self.id("PRRC");
        let now = self.now();
        let url = format!("{}#discussion_r{}", self.pr(at).summary.url, id);
        let t = &self.pr(at).threads[thread];
        let first = t.comments.first();
        let comment = ReviewComment {
            id: id.clone(),
            author: review.author.clone(),
            body: body.to_owned(),
            created_at: now.clone(),
            updated_at: now,
            url,
            state: if review.state == ReviewState::Pending {
                CommentState::Pending
            } else {
                CommentState::Submitted
            },
            review_id: Some(review.id.clone()),
            reply_to_id: first.map(|c| c.id.clone()),
            original_commit_oid: review.commit_oid.clone(),
            commit_oid: review.commit_oid.clone(),
            path: t.path.clone(),
            line: t.line,
            start_line: t.start_line,
            original_line: t.original_line,
            original_start_line: t.original_start_line,
            diff_hunk: first.map(|c| c.diff_hunk.clone()).unwrap_or_default(),
            outdated: t.is_outdated,
            is_minimized: false,
            reactions: Vec::new(),
        };
        self.pr_mut(at).threads[thread].comments.push(comment);
        Ok(id)
    }

    fn create_thread(
        &mut self,
        at: At,
        review_id: &str,
        path: &str,
        anchor: &ThreadAnchor,
        body: &str,
    ) -> Result<CreatedThread> {
        let id = self.id("PRRT");
        let (subject, line, side, start) = match anchor.normalized() {
            ThreadAnchor::Line { line, side, start } => {
                (ThreadSubject::Line, Some(line), side, start)
            }
            ThreadAnchor::File => (ThreadSubject::File, None, DiffSide::Right, None),
        };
        self.pr_mut(at).threads.push(ReviewThread {
            id: id.clone(),
            path: path.to_owned(),
            subject,
            line,
            start_line: start.map(|s| s.line),
            original_line: line,
            original_start_line: start.map(|s| s.line),
            diff_side: side,
            start_diff_side: start.map(|s| s.side),
            is_resolved: false,
            is_outdated: false,
            resolved_by: None,
            viewer_can_reply: true,
            viewer_can_resolve: true,
            viewer_can_unresolve: true,
            comments: Vec::new(),
        });
        let index = self.pr(at).threads.len() - 1;
        let hunk = match line {
            Some(l) => format!("@@ -{l},1 +{l},1 @@\n {path}:{l}"),
            None => String::new(),
        };
        let comment_id = self.push_comment(at, index, review_id, body)?;
        if let Some(c) = self.pr_mut(at).threads[index].comments.first_mut() {
            c.diff_hunk = hunk;
        }
        Ok(CreatedThread {
            thread_id: id,
            comment_id,
        })
    }

    /// The viewer's pending review `review_id`, or the error GitHub gives for using another one.
    fn viewer_pending_review(&self, review_id: &str) -> Result<(At, usize)> {
        let (at, ri) = self.find_review(review_id)?;
        let review = &self.pr(at).reviews[ri];
        if !self.is_viewer(&review.author) {
            return Err(not_found(review_id));
        }
        if review.state != ReviewState::Pending {
            return Err(Error::unprocessable("Review has already been submitted."));
        }
        Ok((at, ri))
    }

    fn take_failure(&mut self, attempt: Option<usize>, op: OperationId) -> Option<(Error, bool)> {
        let i = self.failures.iter().position(|f| match f.trigger {
            Trigger::WriteAttempt(n) => attempt == Some(n),
            Trigger::Operation(o) => o == op,
        })?;
        let f = &mut self.failures[i];
        let out = (f.error.clone(), f.applied);
        match &mut f.remaining {
            Some(1) => {
                self.failures.remove(i);
            }
            Some(n) => *n -= 1,
            None => {}
        }
        Some(out)
    }
}

impl FakeGitHub {
    /// A fake GitHub where `viewer_login` is the logged-in user.
    pub fn new(viewer_login: &str) -> Self {
        let fake = FakeGitHub::default();
        fake.lock().viewer = viewer_login.to_owned();
        fake
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panicking test thread must not wedge every other assertion.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Installs the write hook, as `Client::with_write_observer` does.
    pub fn set_write_observer(&self, observer: Arc<dyn WriteObserver>) {
        self.lock().observer = Some(observer);
    }

    // -- seeding ---------------------------------------------------------------------------------

    pub fn viewer_login(&self) -> String {
        self.lock().viewer.clone()
    }

    /// Teams the viewer belongs to, as `(organization, slug)`, for team review requests (R4).
    pub fn set_viewer_teams(&self, teams: &[(&str, &str)]) {
        self.lock().viewer_teams = teams
            .iter()
            .map(|(o, s)| (o.to_string(), s.to_string()))
            .collect();
    }

    pub fn add_repository(&self, repo: &RepoRef, default_branch: &str) -> RepositoryInfo {
        let mut st = self.lock();
        let info = RepositoryInfo {
            id: st.id("R"),
            database_id: Some(4_000 + st.repos.len() as u64),
            repo: repo.clone(),
            default_branch: Some(default_branch.to_owned()),
            viewer_permission: Some(Permission::Write),
            is_private: true,
            is_fork: false,
            url: format!("https://github.com/{repo}"),
        };
        st.repos.push(Repo {
            info: info.clone(),
            prs: Vec::new(),
            assignable: Vec::new(),
        });
        info
    }

    pub fn set_permission(&self, repo: &RepoRef, permission: Option<Permission>) {
        let mut st = self.lock();
        if let Ok(i) = st.find_repo(repo) {
            st.repos[i].info.viewer_permission = permission;
        }
    }

    /// Adds an open PR. Panics if the repository wasn't added (a test setup mistake).
    pub fn add_pull_request(&self, repo: &RepoRef, new: NewPullRequest) -> PrRef {
        let mut st = self.lock();
        let r = st.find_repo(repo).expect("add_repository first");
        let id = st.id("PR");
        let now = st.now();
        let fork = new.fork_owner.as_ref().map(|o| RepoRef::new(o, &repo.name));
        let summary = PullRequestSummary {
            id,
            number: new.number,
            title: new.title,
            url: format!("https://github.com/{repo}/pull/{}", new.number),
            author_avatar_url: Some(avatar_url(&new.author.login)),
            author_name: new.author_name,
            author: Some(new.author),
            is_draft: new.is_draft,
            state: PrState::Open,
            base_ref_name: new.base_ref_name,
            base_ref_oid: new.base_ref_oid,
            head_ref_name: new.head_ref_name,
            head_ref_oid: new.head_ref_oid.clone(),
            is_cross_repository: fork.is_some(),
            head_repository_owner: Some(
                fork.as_ref()
                    .map(|f| f.owner.clone())
                    .unwrap_or_else(|| repo.owner.clone()),
            ),
            created_at: now.clone(),
            updated_at: now,
            review_requests: Vec::new(),
            assignees: new.assignees.iter().map(|login| assignee(login)).collect(),
            // Worked out from its reviews when read (`summary_of`).
            review_status: ReviewStatus::Waiting,
            review_required: false,
            latest_reviews: Vec::new(),
            additions: 0,
            deletions: 0,
            changed_files: 0,
            mergeable: Mergeable::Unknown,
        };
        st.repos[r].prs.push(Pr {
            summary,
            body: new.body,
            labels: Vec::new(),
            fork,
            merged_at: None,
            closed_at: None,
            heads: vec![new.head_ref_oid],
            threads: Vec::new(),
            reviews: Vec::new(),
            comments: Vec::new(),
            ci: None,
        });
        repo.pr(new.number)
    }

    fn with_pr<R>(&self, pr: &PrRef, f: impl FnOnce(&mut State, At) -> R) -> R {
        let mut st = self.lock();
        let at = st
            .find_pr(pr)
            .unwrap_or_else(|e| panic!("unknown PR {pr}: {e}"));
        f(&mut st, at)
    }

    pub fn pull_request_id(&self, pr: &PrRef) -> String {
        self.with_pr(pr, |st, at| st.pr(at).summary.id.clone())
    }

    pub fn head_oid(&self, pr: &PrRef) -> String {
        self.with_pr(pr, |st, at| st.pr(at).summary.head_ref_oid.clone())
    }

    // -- scripting: what other people and GitHub do ----------------------------------------------

    /// The author pushes (or force-pushes) a new head.
    pub fn push(&self, pr: &PrRef, head_oid: &str) {
        self.with_pr(pr, |st, at| {
            let p = st.pr_mut(at);
            p.summary.head_ref_oid = head_oid.to_owned();
            p.heads.push(head_oid.to_owned());
            st.touch(at);
        })
    }

    /// The base branch moves (e.g. something else was merged into it).
    pub fn move_base(&self, pr: &PrRef, base_oid: &str) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).summary.base_ref_oid = base_oid.to_owned();
            st.touch(at);
        })
    }

    /// The PR is retargeted onto another base branch.
    pub fn retarget(&self, pr: &PrRef, base_ref_name: &str, base_oid: &str) {
        self.with_pr(pr, |st, at| {
            let s = &mut st.pr_mut(at).summary;
            s.base_ref_name = base_ref_name.to_owned();
            s.base_ref_oid = base_oid.to_owned();
            st.touch(at);
        })
    }

    pub fn merge(&self, pr: &PrRef) {
        self.with_pr(pr, |st, at| {
            let now = st.touch(at);
            let p = st.pr_mut(at);
            p.summary.state = PrState::Merged;
            p.merged_at = Some(now.clone());
            p.closed_at = Some(now);
        })
    }

    pub fn close(&self, pr: &PrRef) {
        self.with_pr(pr, |st, at| {
            let now = st.touch(at);
            let p = st.pr_mut(at);
            p.summary.state = PrState::Closed;
            p.closed_at = Some(now);
        })
    }

    pub fn reopen(&self, pr: &PrRef) {
        self.with_pr(pr, |st, at| {
            st.touch(at);
            let p = st.pr_mut(at);
            p.summary.state = PrState::Open;
            p.closed_at = None;
        })
    }

    pub fn set_draft(&self, pr: &PrRef, draft: bool) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).summary.is_draft = draft;
            st.touch(at);
        })
    }

    pub fn set_body(&self, pr: &PrRef, body: &str) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).body = body.to_owned();
            st.touch(at);
        })
    }

    pub fn add_label(&self, pr: &PrRef, name: &str, color: &str) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).labels.push(Label {
                name: name.to_owned(),
                color: color.to_owned(),
            });
            st.touch(at);
        })
    }

    pub fn request_review(&self, pr: &PrRef, reviewer: RequestedReviewer) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).summary.review_requests.push(reviewer);
            st.touch(at);
        })
    }

    /// GitHub's size of the PR's diff (the fake reports zeros until this is called).
    pub fn set_size(&self, pr: &PrRef, additions: u64, deletions: u64, changed_files: u64) {
        self.with_pr(pr, |st, at| {
            let summary = &mut st.pr_mut(at).summary;
            summary.additions = additions;
            summary.deletions = deletions;
            summary.changed_files = changed_files;
        })
    }

    /// Whether the PR merges without conflicts, as GitHub works it out (`Unknown` until set).
    pub fn set_mergeable(&self, pr: &PrRef, mergeable: Mergeable) {
        self.with_pr(pr, |st, at| st.pr_mut(at).summary.mergeable = mergeable)
    }

    /// Replaces the PR's assignees (an empty list unassigns everyone).
    pub fn set_assignees(&self, pr: &PrRef, logins: &[&str]) {
        self.with_pr(pr, |st, at| {
            st.pr_mut(at).summary.assignees = logins.iter().map(|login| assignee(login)).collect();
            st.touch(at);
        })
    }

    pub fn set_ci(&self, pr: &PrRef, rollup: Option<CiRollup>) {
        self.with_pr(pr, |st, at| st.pr_mut(at).ci = rollup)
    }

    /// Someone starts a thread. Unless `in_review` is set, it comes with its own submitted
    /// `COMMENTED` review, as on GitHub.
    pub fn add_thread(&self, pr: &PrRef, new: NewThread) -> CreatedThread {
        self.with_pr(pr, |st, at| {
            let review_id = match &new.review_id {
                Some(id) => id.clone(),
                None => st.new_review(
                    at,
                    new.author.clone(),
                    ReviewState::Commented,
                    "",
                    new.commit_oid.clone(),
                ),
            };
            st.touch(at);
            st.create_thread(at, &review_id, &new.path, &new.anchor, &new.body)
                .expect("valid seeded thread")
        })
    }

    /// Someone replies to a thread (outside any pending review).
    pub fn add_reply(&self, thread_id: &str, author: impl Into<Author>, body: &str) -> String {
        let mut st = self.lock();
        let (at, ti) = st.find_thread(thread_id).expect("unknown thread");
        let review = st.new_review(at, author.into(), ReviewState::Commented, "", None);
        st.touch(at);
        st.push_comment(at, ti, &review, body).expect("valid reply")
    }

    /// A pending reply inside an existing (pending) review, as made on the website.
    pub fn add_reply_in_review(&self, review_id: &str, thread_id: &str, body: &str) -> String {
        let mut st = self.lock();
        let (at, ti) = st.find_thread(thread_id).expect("unknown thread");
        st.push_comment(at, ti, review_id, body)
            .expect("valid reply")
    }

    /// Someone resolves or unresolves a thread.
    pub fn resolve_thread_as(&self, thread_id: &str, login: &str, resolved: bool) {
        let mut st = self.lock();
        let (at, ti) = st.find_thread(thread_id).expect("unknown thread");
        let t = &mut st.pr_mut(at).threads[ti];
        t.is_resolved = resolved;
        t.resolved_by = resolved.then(|| login.to_owned());
        st.touch(at);
    }

    /// GitHub marks a thread outdated after a push changes its lines; the fake can't diff, so
    /// tests say so. An outdated thread loses its current `line`/`start_line`.
    pub fn set_outdated(&self, thread_id: &str, outdated: bool) {
        let mut st = self.lock();
        let (at, ti) = st.find_thread(thread_id).expect("unknown thread");
        let t = &mut st.pr_mut(at).threads[ti];
        t.is_outdated = outdated;
        if outdated {
            t.line = None;
            t.start_line = None;
        } else {
            t.line = t.original_line;
            t.start_line = t.original_start_line;
        }
        for c in &mut t.comments {
            c.outdated = outdated;
            c.line = t.line;
            c.start_line = t.start_line;
        }
    }

    /// Someone else reacts to a review, thread comment or conversation comment (by node id).
    pub fn add_reaction(&self, subject_id: &str, content: ReactionContent) {
        let mut st = self.lock();
        let at = st
            .find_subject(subject_id)
            .expect("no such comment or review");
        react(st.subject_reactions(at), content, true, false);
    }

    /// Someone submits a review (e.g. a bot's walkthrough). Returns its id.
    pub fn add_review(
        &self,
        pr: &PrRef,
        author: impl Into<Author>,
        state: ReviewState,
        body: &str,
    ) -> String {
        self.with_pr(pr, |st, at| {
            let id = st.new_review(at, author.into(), state, body, None);
            st.touch(at);
            id
        })
    }

    /// The viewer starts a pending review on GitHub's website (for adoption tests). Add its
    /// comments with `NewThread::in_review` and [`FakeGitHub::add_reply_in_review`].
    pub fn start_pending_review_on_web(&self, pr: &PrRef, commit_oid: &str, body: &str) -> String {
        self.with_pr(pr, |st, at| {
            let viewer = Author::user(st.viewer.clone());
            assert!(
                st.viewer_pending(at).is_none(),
                "the viewer already has a pending review on {pr}"
            );
            st.new_review(
                at,
                viewer,
                ReviewState::Pending,
                body,
                Some(commit_oid.to_owned()),
            )
        })
    }

    pub fn add_conversation_comment(
        &self,
        pr: &PrRef,
        author: impl Into<Author>,
        body: &str,
    ) -> String {
        self.with_pr(pr, |st, at| {
            let id = st.id("IC");
            let now = st.touch(at);
            let url = format!("{}#issuecomment-{id}", st.pr(at).summary.url);
            st.pr_mut(at).comments.push(ConversationComment {
                id: id.clone(),
                author: Some(author.into()),
                body: body.to_owned(),
                created_at: now.clone(),
                updated_at: now,
                url,
                is_minimized: false,
                reactions: Vec::new(),
            });
            id
        })
    }

    /// Someone uploads an image or video (`extension`: `png`, `mp4`, …) as `uuid`; link it from a
    /// body as `https://github.com/user-attachments/assets/<uuid>`. Panics on an extension that
    /// isn't an image or video (a test setup mistake).
    pub fn add_attachment(&self, uuid: &str, extension: &str, bytes: &[u8]) {
        let kind = AttachmentKind::of_extension(extension).expect("an image or video extension");
        let mut st = self.lock();
        let number = 700_000 + st.attachments.len() as u64;
        st.attachments.insert(
            uuid.to_ascii_lowercase(),
            Attachment {
                number,
                extension: extension.to_ascii_lowercase(),
                kind,
                bytes: bytes.to_vec(),
            },
        );
    }

    /// The bytes behind a signed link R13 handed out, as its host serves them (`None` for any
    /// other URL). Not an API call: not recorded, and served offline too (the caller decides).
    pub fn attachment_file(&self, url: &str) -> Option<Vec<u8>> {
        let st = self.lock();
        let path = url.strip_prefix(&format!("https://{ATTACHMENT_HOST}/"))?;
        let file = path.split('?').next()?.rsplit('/').next()?;
        let (stem, _) = file.rsplit_once('.')?;
        let (_, key) = stem.split_once('-')?;
        st.attachments.get(key).map(|a| a.bytes.clone())
    }

    // -- failure injection -----------------------------------------------------------------------

    /// The `n`th write from now (1 = the next one) fails with `error` and changes nothing.
    pub fn fail_nth_write(&self, n: usize, error: Error) {
        self.push_failure(n, error, false);
    }

    /// The `n`th write from now takes effect on GitHub, but the caller gets `error` (as when the
    /// response is lost).
    pub fn fail_nth_write_after_applying(&self, n: usize, error: Error) {
        self.push_failure(n, error, true);
    }

    fn push_failure(&self, n: usize, error: Error, applied: bool) {
        assert!(n >= 1, "writes are counted from 1");
        let mut st = self.lock();
        let attempt = st.write_attempts + n;
        st.failures.push(Failure {
            trigger: Trigger::WriteAttempt(attempt),
            error,
            applied,
            remaining: Some(1),
        });
    }

    /// The next call of `op` (read or write) fails with `error`.
    pub fn fail_next(&self, op: OperationId, error: Error) {
        self.lock().failures.push(Failure {
            trigger: Trigger::Operation(op),
            error,
            applied: false,
            remaining: Some(1),
        });
    }

    /// Every call of `op` fails with `error` until [`FakeGitHub::clear_failures`].
    pub fn fail_always(&self, op: OperationId, error: Error) {
        self.lock().failures.push(Failure {
            trigger: Trigger::Operation(op),
            error,
            applied: false,
            remaining: None,
        });
    }

    pub fn clear_failures(&self) {
        self.lock().failures.clear();
    }

    /// While offline, every call fails with [`Error::Offline`] (and is still recorded).
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }

    // -- assertions ------------------------------------------------------------------------------

    /// Every write attempt in order, including failed ones.
    pub fn writes(&self) -> Vec<RecordedWrite> {
        self.lock().writes.clone()
    }

    pub fn write_operations(&self) -> Vec<OperationId> {
        self.lock()
            .writes
            .iter()
            .map(RecordedWrite::operation)
            .collect()
    }

    /// The writes that succeeded, in order.
    pub fn successful_writes(&self) -> Vec<WriteRequest> {
        self.lock()
            .writes
            .iter()
            .filter(|w| w.succeeded())
            .map(|w| w.request.clone())
            .collect()
    }

    pub fn reads(&self) -> Vec<RecordedRead> {
        self.lock().reads.clone()
    }

    pub fn read_operations(&self) -> Vec<OperationId> {
        self.lock().reads.iter().map(|r| r.operation).collect()
    }

    /// Forgets recorded reads and writes (not state, not failures).
    pub fn clear_log(&self) {
        let mut st = self.lock();
        st.writes.clear();
        st.reads.clear();
    }

    /// Makes `login` assignable to the repository's PRs (R12, W9). Returns them as R12 lists
    /// them; their avatar is [`avatar_url`].
    pub fn add_assignable_user(
        &self,
        repo: &RepoRef,
        login: &str,
        name: Option<&str>,
    ) -> AssignableUser {
        let mut st = self.lock();
        let r = st.find_repo(repo).expect("unknown repository");
        let user = AssignableUser {
            id: format!("U_fake_{login}"),
            login: login.to_owned(),
            name: name.map(str::to_owned),
            avatar_url: Some(avatar_url(login)),
        };
        st.repos[r].assignable.push(user.clone());
        user
    }

    // -- state inspection (not recorded) ---------------------------------------------------------

    /// Threads as the viewer sees them.
    pub fn threads_on(&self, pr: &PrRef) -> Vec<ReviewThread> {
        self.with_pr(pr, |st, at| st.visible_threads(at))
    }

    pub fn thread(&self, thread_id: &str) -> Option<ReviewThread> {
        let st = self.lock();
        let (at, ti) = st.find_thread(thread_id).ok()?;
        Some(st.pr(at).threads[ti].clone())
    }

    /// Reviews as the viewer sees them (submitted ones plus the viewer's pending one).
    pub fn reviews_on(&self, pr: &PrRef) -> Vec<Review> {
        self.with_pr(pr, |st, at| st.visible_reviews(at))
    }

    pub fn pending_review_of(&self, pr: &PrRef) -> Option<Review> {
        self.with_pr(pr, |st, at| {
            st.viewer_pending(at).map(|i| st.pr(at).reviews[i].clone())
        })
    }

    pub fn conversation_on(&self, pr: &PrRef) -> Vec<ConversationComment> {
        self.with_pr(pr, |st, at| st.pr(at).comments.clone())
    }

    pub fn snapshot_of(&self, pr: &PrRef) -> PrSnapshot {
        self.with_pr(pr, |st, at| st.snapshot(at))
    }

    // -- plumbing --------------------------------------------------------------------------------

    fn read<R>(
        &self,
        op: OperationId,
        target: String,
        f: impl FnOnce(&State) -> Result<R>,
    ) -> Result<R> {
        let mut st = self.lock();
        st.reads.push(RecordedRead {
            operation: op,
            target,
        });
        if st.offline {
            return Err(offline());
        }
        if let Some((error, _)) = st.take_failure(None, op) {
            return Err(error);
        }
        f(&st)
    }

    fn write<R>(
        &self,
        request: WriteRequest,
        apply: impl FnOnce(&mut State) -> Result<R>,
        id_of: impl Fn(&R) -> String,
    ) -> Result<R> {
        validate_write(&request)?;
        let op = request.operation();
        let mut st = self.lock();
        let result = if st.offline {
            Err(offline())
        } else {
            st.write_attempts += 1;
            let attempt = st.write_attempts;
            match st.take_failure(Some(attempt), op) {
                Some((error, false)) => Err(error),
                Some((error, true)) => apply(&mut st).and(Err(error)),
                None => apply(&mut st),
            }
        };
        let id = result.as_ref().map(&id_of).map_err(Clone::clone);
        st.writes.push(RecordedWrite {
            request: request.clone(),
            result: id.clone(),
        });
        let observer = st.observer.clone();
        drop(st);
        if let Some(observer) = observer {
            observer.on_write(&request, id.as_deref());
        }
        result
    }
}

fn offline() -> Error {
    Error::Offline {
        message: "error connecting to api.github.com (fake offline)".into(),
    }
}

fn targets(prs: &[PrRef]) -> String {
    prs.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl GitHub for FakeGitHub {
    fn viewer(&self) -> Result<Viewer> {
        self.read(OperationId::R1, String::new(), |st| {
            Ok(Viewer {
                login: st.viewer.clone(),
            })
        })
    }

    fn repository(&self, repo: &RepoRef) -> Result<RepositoryInfo> {
        self.read(OperationId::R2, repo.to_string(), |st| {
            Ok(st.repos[st.find_repo(repo)?].info.clone())
        })
    }

    fn open_pull_requests(&self, repo: &RepoRef) -> Result<Vec<PullRequestSummary>> {
        self.read(OperationId::R3, repo.to_string(), |st| {
            let r = st.find_repo(repo)?;
            let mut prs: Vec<_> = st.repos[r]
                .prs
                .iter()
                .filter(|p| p.summary.state == PrState::Open)
                .map(summary_of)
                .collect();
            prs.sort_by_key(|p| std::cmp::Reverse(p.number));
            Ok(prs)
        })
    }

    fn search_pull_requests(
        &self,
        repo: &RepoRef,
        filter: SearchFilter,
    ) -> Result<Vec<PullRequestSummary>> {
        self.read(OperationId::R4, repo.to_string(), |st| {
            let r = st.find_repo(repo)?;
            let me = st.viewer.as_str();
            let requested = |p: &Pr| {
                p.summary.review_requests.iter().any(|rr| match rr {
                    RequestedReviewer::User { login } => login == me,
                    RequestedReviewer::Team { organization, slug } => st
                        .viewer_teams
                        .iter()
                        .any(|(o, s)| o == organization && s == slug),
                    RequestedReviewer::Bot { .. } => false,
                })
            };
            let authored = |p: &Pr| st.is_viewer(&p.summary.author);
            let took_part = |p: &Pr| {
                p.comments.iter().any(|c| st.is_viewer(&c.author))
                    || p.reviews
                        .iter()
                        .any(|rv| rv.state != ReviewState::Pending && st.is_viewer(&rv.author))
            };
            let mut prs: Vec<_> = st.repos[r]
                .prs
                .iter()
                .filter(|p| p.summary.state == PrState::Open)
                .filter(|p| match filter {
                    SearchFilter::ReviewRequested => requested(p),
                    SearchFilter::Mine => authored(p),
                    SearchFilter::InvolvesMe => authored(p) || requested(p) || took_part(p),
                })
                .map(summary_of)
                .collect();
            prs.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            Ok(prs)
        })
    }

    fn poll_pull_requests(&self, prs: &[PrRef]) -> Result<Vec<PrPoll>> {
        self.read(OperationId::R5, targets(prs), |st| {
            Ok(prs
                .iter()
                .map(|pr| PrPoll {
                    pr: pr.clone(),
                    snapshot: st.find_pr(pr).ok().map(|at| st.snapshot(at)),
                })
                .collect())
        })
    }

    fn pull_request_details(&self, pr: &PrRef) -> Result<PullRequestDetails> {
        self.read(OperationId::R6, pr.to_string(), |st| {
            let at = st.find_pr(pr)?;
            let p = st.pr(at);
            let head_repository = Some(p.fork.clone().unwrap_or_else(|| pr.repo.clone()));
            let summary = summary_of(p);
            Ok(PullRequestDetails {
                review_status: summary.review_status,
                summary,
                body: p.body.clone(),
                labels: p.labels.clone(),
                head_repository_url: head_repository
                    .as_ref()
                    .map(|r| format!("https://github.com/{r}")),
                head_repository,
                merged_at: p.merged_at.clone(),
                closed_at: p.closed_at.clone(),
            })
        })
    }

    fn review_threads(&self, pr: &PrRef) -> Result<Vec<ReviewThread>> {
        self.read(OperationId::R7, pr.to_string(), |st| {
            Ok(st.visible_threads(st.find_pr(pr)?))
        })
    }

    fn reviews(&self, pr: &PrRef) -> Result<Vec<Review>> {
        self.read(OperationId::R8, pr.to_string(), |st| {
            Ok(st.visible_reviews(st.find_pr(pr)?))
        })
    }

    fn conversation_comments(&self, pr: &PrRef) -> Result<Vec<ConversationComment>> {
        self.read(OperationId::R9, pr.to_string(), |st| {
            Ok(st.pr(st.find_pr(pr)?).comments.clone())
        })
    }

    fn pending_review(&self, pr: &PrRef) -> Result<Option<PendingReview>> {
        self.read(OperationId::R10, pr.to_string(), |st| {
            let at = st.find_pr(pr)?;
            let Some(ri) = st.viewer_pending(at) else {
                return Ok(None);
            };
            let review = &st.pr(at).reviews[ri];
            let threads = st
                .visible_threads(at)
                .into_iter()
                .filter(|t| {
                    t.comments
                        .iter()
                        .any(|c| c.review_id.as_ref() == Some(&review.id))
                })
                .collect();
            Ok(Some(PendingReview {
                id: review.id.clone(),
                body: review.body.clone(),
                commit_oid: review.commit_oid.clone(),
                created_at: review.created_at.clone(),
                threads,
            }))
        })
    }

    fn ci_status(&self, prs: &[PrRef]) -> Result<Vec<CiStatus>> {
        self.read(OperationId::R11, targets(prs), |st| {
            Ok(prs
                .iter()
                .map(|pr| match st.find_pr(pr) {
                    Ok(at) => CiStatus {
                        pr: pr.clone(),
                        head_oid: Some(st.pr(at).summary.head_ref_oid.clone()),
                        rollup: st.pr(at).ci.clone(),
                    },
                    Err(_) => CiStatus {
                        pr: pr.clone(),
                        head_oid: None,
                        rollup: None,
                    },
                })
                .collect())
        })
    }

    fn start_review(&self, input: &StartReview) -> Result<StartedReview> {
        self.write(
            WriteRequest::StartReview(input.clone()),
            |st| {
                let at = st.find_pr_by_id(&input.pull_request_id)?;
                if st.viewer_pending(at).is_some() {
                    return Err(Error::unprocessable(
                        "User can only have one pending review per pull request",
                    ));
                }
                if !st.pr(at).heads.contains(&input.commit_oid) {
                    return Err(Error::unprocessable(format!(
                        "commitOID {} is not part of {}",
                        input.commit_oid,
                        st.pr_ref(at)
                    )));
                }
                let viewer = Author::user(st.viewer.clone());
                let id = st.new_review(
                    at,
                    viewer,
                    ReviewState::Pending,
                    "",
                    Some(input.commit_oid.clone()),
                );
                Ok(StartedReview { review_id: id })
            },
            |r| r.review_id.clone(),
        )
    }

    fn add_review_thread(&self, input: &AddReviewThread) -> Result<CreatedThread> {
        self.write(
            WriteRequest::AddReviewThread(input.clone()),
            |st| {
                let (at, _) = st.viewer_pending_review(&input.review_id)?;
                st.touch(at);
                st.create_thread(
                    at,
                    &input.review_id,
                    &input.path,
                    &input.anchor,
                    &input.body,
                )
            },
            |t| t.thread_id.clone(),
        )
    }

    fn add_review_reply(&self, input: &AddReviewReply) -> Result<CreatedComment> {
        self.write(
            WriteRequest::AddReviewReply(input.clone()),
            |st| {
                let (review_at, _) = st.viewer_pending_review(&input.review_id)?;
                let (at, ti) = st.find_thread(&input.thread_id)?;
                if (review_at.repo, review_at.pr) != (at.repo, at.pr) {
                    return Err(Error::unprocessable(
                        "The review and the thread belong to different pull requests",
                    ));
                }
                st.touch(at);
                let id = st.push_comment(at, ti, &input.review_id, &input.body)?;
                let url = st.pr(at).threads[ti].comments.last().map(|c| c.url.clone());
                Ok(CreatedComment {
                    comment_id: id,
                    url,
                })
            },
            |c| c.comment_id.clone(),
        )
    }

    fn submit_review(&self, input: &SubmitReview) -> Result<SubmittedReview> {
        self.write(
            WriteRequest::SubmitReview(input.clone()),
            |st| {
                let (at, ri) = st.viewer_pending_review(&input.review_id)?;
                let own_pr = st.is_viewer(&st.pr(at).summary.author);
                match input.event {
                    ReviewEvent::Approve if own_pr => {
                        return Err(Error::unprocessable(
                            "Can not approve your own pull request",
                        ));
                    }
                    ReviewEvent::RequestChanges if own_pr => {
                        return Err(Error::unprocessable(
                            "Can not request changes on your own pull request",
                        ));
                    }
                    _ => {}
                }
                let has_comments = st
                    .pr(at)
                    .threads
                    .iter()
                    .flat_map(|t| &t.comments)
                    .any(|c| c.review_id.as_ref() == Some(&input.review_id));
                if input.event != ReviewEvent::Approve
                    && input.body.trim().is_empty()
                    && !has_comments
                {
                    return Err(Error::unprocessable(
                        "Review body is required for an empty review",
                    ));
                }
                let now = st.touch(at);
                let state = match input.event {
                    ReviewEvent::Comment => ReviewState::Commented,
                    ReviewEvent::Approve => ReviewState::Approved,
                    ReviewEvent::RequestChanges => ReviewState::ChangesRequested,
                };
                let p = st.pr_mut(at);
                let review = &mut p.reviews[ri];
                review.state = state;
                review.body = input.body.clone();
                review.submitted_at = Some(now.clone());
                review.updated_at = now;
                let url = review.url.clone();
                for c in p.threads.iter_mut().flat_map(|t| t.comments.iter_mut()) {
                    if c.review_id.as_ref() == Some(&input.review_id) {
                        c.state = CommentState::Submitted;
                    }
                }
                Ok(SubmittedReview {
                    review_id: input.review_id.clone(),
                    state,
                    url: Some(url),
                })
            },
            |r| r.review_id.clone(),
        )
    }

    fn delete_review(&self, input: &DeleteReview) -> Result<()> {
        self.write(
            WriteRequest::DeleteReview(input.clone()),
            |st| {
                let (at, ri) = st.find_review(&input.review_id)?;
                let review = &st.pr(at).reviews[ri];
                if !st.is_viewer(&review.author) {
                    return Err(not_found(&input.review_id));
                }
                if review.state != ReviewState::Pending {
                    return Err(Error::unprocessable("Can not delete a submitted review"));
                }
                let p = st.pr_mut(at);
                p.reviews.remove(ri);
                for t in &mut p.threads {
                    t.comments
                        .retain(|c| c.review_id.as_ref() != Some(&input.review_id));
                }
                p.threads.retain(|t| !t.comments.is_empty());
                Ok(())
            },
            |_| input.review_id.clone(),
        )
    }

    fn reply_now(&self, input: &ReplyNow) -> Result<CreatedComment> {
        self.write(
            WriteRequest::ReplyNow(input.clone()),
            |st| {
                let (at, ti) = st.find_thread(&input.thread_id)?;
                let viewer = Author::user(st.viewer.clone());
                let review = st.new_review(at, viewer, ReviewState::Commented, "", None);
                st.touch(at);
                let id = st.push_comment(at, ti, &review, &input.body)?;
                let url = st.pr(at).threads[ti].comments.last().map(|c| c.url.clone());
                Ok(CreatedComment {
                    comment_id: id,
                    url,
                })
            },
            |c| c.comment_id.clone(),
        )
    }

    fn set_thread_resolved(&self, input: &SetThreadResolved) -> Result<ThreadResolution> {
        self.write(
            WriteRequest::SetThreadResolved(input.clone()),
            |st| {
                let (at, ti) = st.find_thread(&input.thread_id)?;
                let viewer = st.viewer.clone();
                let t = &mut st.pr_mut(at).threads[ti];
                t.is_resolved = input.resolved;
                t.resolved_by = input.resolved.then_some(viewer);
                st.touch(at);
                Ok(ThreadResolution {
                    thread_id: input.thread_id.clone(),
                    is_resolved: input.resolved,
                })
            },
            |r| r.thread_id.clone(),
        )
    }

    fn assignable_users(&self, repo: &RepoRef) -> Result<Vec<AssignableUser>> {
        self.read(OperationId::R12, repo.to_string(), |st| {
            let r = st.find_repo(repo)?;
            let mut users = st.repos[r].assignable.clone();
            users.sort_by(|a, b| a.login.cmp(&b.login));
            Ok(users)
        })
    }

    fn attachment_links(&self, subjects: &[String]) -> Result<Vec<AttachmentLink>> {
        self.read(OperationId::R13, subjects.join(","), |st| {
            // A fresh signature on every read, as GitHub's links expire within minutes.
            let jwt = st.reads.len();
            let mut links: Vec<AttachmentLink> = Vec::new();
            for subject in subjects {
                let Some(body) = st.body_of(subject) else {
                    continue;
                };
                for key in attachment_keys(body) {
                    let Some(a) = st.attachments.get(&key) else {
                        continue;
                    };
                    if links.iter().any(|link| link.key == key) {
                        continue;
                    }
                    links.push(AttachmentLink {
                        subject: subject.clone(),
                        url: format!(
                            "https://{ATTACHMENT_HOST}/1000001/{}-{key}.{}?jwt=fake.{jwt}",
                            a.number, a.extension
                        ),
                        key,
                        kind: a.kind,
                        extension: a.extension.clone(),
                    });
                }
            }
            Ok(links)
        })
    }

    fn set_assigned(&self, input: &SetAssigned) -> Result<Assignment> {
        self.write(
            WriteRequest::SetAssigned(input.clone()),
            |st| {
                let at = st.find_pr_by_id(&input.pull_request_id)?;
                let user = st.repos[at.repo]
                    .assignable
                    .iter()
                    .find(|u| u.id == input.user_id)
                    .cloned()
                    .ok_or_else(|| not_found(&input.user_id))?;
                let login = user.login.clone();
                let assignees = &mut st.pr_mut(at).summary.assignees;
                let present = assignees.iter().any(|a| a.login == login);
                if input.assigned && !present {
                    if assignees.len() >= 10 {
                        return Err(Error::Http {
                            status: 422,
                            message: "A pull request can have at most 10 assignees.".into(),
                        });
                    }
                    assignees.push(Assignee {
                        login: user.login,
                        name: user.name,
                        avatar_url: user.avatar_url,
                    });
                } else if !input.assigned && present {
                    assignees.retain(|a| a.login != login);
                }
                st.touch(at);
                Ok(Assignment {
                    pull_request_id: input.pull_request_id.clone(),
                    assignees: st.pr(at).summary.assignees.clone(),
                })
            },
            |a| a.pull_request_id.clone(),
        )
    }

    fn set_reaction(&self, input: &SetReaction) -> Result<Reactions> {
        self.write(
            WriteRequest::SetReaction(input.clone()),
            |st| {
                let at = st.find_subject(&input.subject_id)?;
                let reactions = st.subject_reactions(at);
                react(reactions, input.content, input.reacted, true);
                Ok(Reactions {
                    subject_id: input.subject_id.clone(),
                    reactions: reactions.clone(),
                })
            },
            |r| r.subject_id.clone(),
        )
    }

    fn upload_attachment(
        &self,
        input: &UploadAttachment,
        bytes: &[u8],
    ) -> Result<UploadedAttachment> {
        self.write(
            WriteRequest::UploadAttachment(input.clone()),
            |st| {
                // Like GitHub, a repository you can't write to answers "not found".
                let writable = st.repos.iter().any(|r| {
                    r.info.database_id == Some(input.repository_database_id)
                        && matches!(
                            r.info.viewer_permission,
                            Some(Permission::Admin | Permission::Maintain | Permission::Write)
                        )
                });
                if !writable {
                    return Err(Error::NotFound {
                        message: "Not Found".into(),
                    });
                }
                let extension = input
                    .name
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_ascii_lowercase())
                    .unwrap_or_default();
                let kind = AttachmentKind::of_extension(&extension).ok_or_else(|| Error::Http {
                    status: 422,
                    message: "We don't support that file type.".into(),
                })?;
                let number = 700_000 + st.attachments.len() as u64;
                let key = format!("00000000-0000-4000-8000-{number:012x}");
                st.attachments.insert(
                    key.clone(),
                    Attachment {
                        number,
                        extension,
                        kind,
                        bytes: bytes.to_vec(),
                    },
                );
                Ok(UploadedAttachment {
                    url: format!("https://github.com/user-attachments/assets/{key}"),
                })
            },
            |u| u.url.clone(),
        )
    }

    fn add_pr_comment(&self, input: &AddPrComment) -> Result<CreatedComment> {
        self.write(
            WriteRequest::AddPrComment(input.clone()),
            |st| {
                let at = st.find_pr_by_id(&input.pull_request_id)?;
                let id = st.id("IC");
                let now = st.touch(at);
                let url = format!("{}#issuecomment-{id}", st.pr(at).summary.url);
                let author = Some(Author::user(st.viewer.clone()));
                st.pr_mut(at).comments.push(ConversationComment {
                    id: id.clone(),
                    author,
                    body: input.body.clone(),
                    created_at: now.clone(),
                    updated_at: now,
                    url: url.clone(),
                    is_minimized: false,
                    reactions: Vec::new(),
                });
                Ok(CreatedComment {
                    comment_id: id,
                    url: Some(url),
                })
            },
            |c| c.comment_id.clone(),
        )
    }
}
