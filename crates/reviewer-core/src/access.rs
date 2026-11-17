//! How the app reaches GitHub (ticket 31): the `gh` CLI login, or a restricted fine-grained
//! personal access token kept in the macOS Keychain by the app shell.
//!
//! The core never sees the token. The shell builds the client (a [`reviewer_github::Client`] over
//! `GhTransport` or `PatTransport`) and swaps it in with [`Core::set_github`]; the chosen mode and
//! the read-only flag are stored in SQLite.
//!
//! **Read-only mode.** A token without write permission can still read everything. When the core
//! learns that (the user marks it, or a write came back `Forbidden` through a token), it stores
//! `read_only`; then publishing and "Send now" are refused with [`CoreError::ReadOnly`] before
//! anything is sent. Drafts and outbox items are still saved and queued.
//!
//! **Test connection** ([`Core::test_github_connection`]) runs every *read* operation (R1–R13)
//! and reports pass or fail for each, naming the permission a failed one needs. It never writes:
//! write permission can't be probed without writing, so it is learned on the first write.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use reviewer_github::catalog::{self, OPERATIONS, OperationId};
use reviewer_github::{
    AddPrComment, AddReviewReply, AddReviewThread, AssignableUser, Assignment, AttachmentLink,
    CiStatus, ConversationComment, CreatedComment, CreatedThread, DeleteReview,
    Error as GitHubError, GitHub, PendingReview, PrPoll, PrRef, PullRequestDetails,
    PullRequestSummary, Reactions, ReplyNow, RepoRef, RepositoryInfo, Review, ReviewThread,
    SearchFilter, SetAssigned, SetReaction, SetThreadResolved, StartReview, StartedReview,
    SubmitReview, SubmittedReview, ThreadResolution, UploadAttachment, UploadedAttachment, Viewer,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;
use crate::storage::Store;
use crate::{Core, SharedGitHub};

/// Which credentials the GitHub client uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    /// The user's `gh` login (the default).
    #[default]
    Gh,
    /// A fine-grained personal access token from the Keychain.
    Pat,
}

impl AccessMode {
    fn as_str(self) -> &'static str {
        match self {
            AccessMode::Gh => "gh",
            AccessMode::Pat => "pat",
        }
    }
}

/// The access settings as the UI sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubAccess {
    pub mode: AccessMode,
    /// The credentials can't write: publishing and "Send now" are refused.
    pub read_only: bool,
}

/// One row of "Test connection".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionCheck {
    /// `R1`…`R13`.
    pub operation: String,
    pub name: String,
    pub passed: bool,
    /// Why it failed, for the user.
    pub message: Option<String>,
    /// The token permission the failed operation needs, when the failure is a refusal.
    pub missing_permission: Option<String>,
}

/// The outcome of "Test connection".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub repository: String,
    pub number: u64,
    pub checks: Vec<ConnectionCheck>,
    pub all_passed: bool,
}

/// State shared by the slot and the core.
struct AccessState {
    store: Arc<Store>,
    pat: AtomicBool,
    read_only: AtomicBool,
}

impl AccessState {
    fn set_read_only(&self, read_only: bool) {
        self.read_only.store(read_only, Ordering::SeqCst);
        // A failure to remember it only costs one more refused write after a restart.
        let _ = self
            .store
            .with(|conn| put(conn, "read_only", if read_only { "1" } else { "0" }));
    }
}

/// The GitHub client the core uses, swappable at runtime. It is itself a [`GitHub`], so every
/// call site keeps calling `self.github.<operation>(…)`. Writes that come back `Forbidden` through
/// a token flip the read-only flag.
pub(crate) struct GitHubSlot {
    inner: RwLock<SharedGitHub>,
    state: Arc<AccessState>,
}

impl GitHubSlot {
    pub(crate) fn new(store: Arc<Store>, client: SharedGitHub) -> Result<Arc<Self>> {
        let (mode, read_only) = store.with(|conn| {
            Ok((
                get(conn, "mode")?.as_deref() == Some("pat"),
                get(conn, "read_only")?.as_deref() == Some("1"),
            ))
        })?;
        Ok(Arc::new(GitHubSlot {
            inner: RwLock::new(client),
            state: Arc::new(AccessState {
                store,
                pat: AtomicBool::new(mode),
                read_only: AtomicBool::new(read_only),
            }),
        }))
    }

    fn current(&self) -> SharedGitHub {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Flags a refused write as "this token can't write".
    fn note<T>(&self, result: Result<T, GitHubError>) -> Result<T, GitHubError> {
        if matches!(result, Err(GitHubError::Forbidden { .. }))
            && self.state.pat.load(Ordering::SeqCst)
        {
            self.state.set_read_only(true);
        }
        result
    }
}

type GhResult<T> = std::result::Result<T, GitHubError>;

impl GitHub for GitHubSlot {
    fn viewer(&self) -> GhResult<Viewer> {
        self.current().viewer()
    }
    fn repository(&self, repo: &RepoRef) -> GhResult<RepositoryInfo> {
        self.current().repository(repo)
    }
    fn open_pull_requests(&self, repo: &RepoRef) -> GhResult<Vec<PullRequestSummary>> {
        self.current().open_pull_requests(repo)
    }
    fn search_pull_requests(
        &self,
        repo: &RepoRef,
        filter: SearchFilter,
    ) -> GhResult<Vec<PullRequestSummary>> {
        self.current().search_pull_requests(repo, filter)
    }
    fn poll_pull_requests(&self, prs: &[PrRef]) -> GhResult<Vec<PrPoll>> {
        self.current().poll_pull_requests(prs)
    }
    fn pull_request_details(&self, pr: &PrRef) -> GhResult<PullRequestDetails> {
        self.current().pull_request_details(pr)
    }
    fn review_threads(&self, pr: &PrRef) -> GhResult<Vec<ReviewThread>> {
        self.current().review_threads(pr)
    }
    fn reviews(&self, pr: &PrRef) -> GhResult<Vec<Review>> {
        self.current().reviews(pr)
    }
    fn conversation_comments(&self, pr: &PrRef) -> GhResult<Vec<ConversationComment>> {
        self.current().conversation_comments(pr)
    }
    fn pending_review(&self, pr: &PrRef) -> GhResult<Option<PendingReview>> {
        self.current().pending_review(pr)
    }
    fn ci_status(&self, prs: &[PrRef]) -> GhResult<Vec<CiStatus>> {
        self.current().ci_status(prs)
    }

    fn assignable_users(&self, repo: &RepoRef) -> GhResult<Vec<AssignableUser>> {
        self.current().assignable_users(repo)
    }
    fn attachment_links(&self, subjects: &[String]) -> GhResult<Vec<AttachmentLink>> {
        self.current().attachment_links(subjects)
    }

    fn start_review(&self, input: &StartReview) -> GhResult<StartedReview> {
        self.note(self.current().start_review(input))
    }
    fn add_review_thread(&self, input: &AddReviewThread) -> GhResult<CreatedThread> {
        self.note(self.current().add_review_thread(input))
    }
    fn add_review_reply(&self, input: &AddReviewReply) -> GhResult<CreatedComment> {
        self.note(self.current().add_review_reply(input))
    }
    fn submit_review(&self, input: &SubmitReview) -> GhResult<SubmittedReview> {
        self.note(self.current().submit_review(input))
    }
    fn delete_review(&self, input: &DeleteReview) -> GhResult<()> {
        self.note(self.current().delete_review(input))
    }
    fn reply_now(&self, input: &ReplyNow) -> GhResult<CreatedComment> {
        self.note(self.current().reply_now(input))
    }
    fn set_thread_resolved(&self, input: &SetThreadResolved) -> GhResult<ThreadResolution> {
        self.note(self.current().set_thread_resolved(input))
    }
    fn add_pr_comment(&self, input: &AddPrComment) -> GhResult<CreatedComment> {
        self.note(self.current().add_pr_comment(input))
    }

    fn set_assigned(&self, input: &SetAssigned) -> GhResult<Assignment> {
        self.note(self.current().set_assigned(input))
    }
    fn set_reaction(&self, input: &SetReaction) -> GhResult<Reactions> {
        self.note(self.current().set_reaction(input))
    }
    // Not noted: the upload host refusing a token says nothing about writing to PRs.
    fn upload_attachment(
        &self,
        input: &UploadAttachment,
        bytes: &[u8],
    ) -> GhResult<UploadedAttachment> {
        self.current().upload_attachment(input, bytes)
    }
}

impl Core {
    /// The chosen access mode and whether the credentials are read-only.
    pub fn github_access(&self) -> GitHubAccess {
        GitHubAccess {
            mode: if self.slot.state.pat.load(Ordering::SeqCst) {
                AccessMode::Pat
            } else {
                AccessMode::Gh
            },
            read_only: self.slot.state.read_only.load(Ordering::SeqCst),
        }
    }

    /// Swaps the GitHub client (the app calls this at startup in token mode and when the user
    /// switches). Stores `mode`. Switching clears read-only mode: new credentials are
    /// presumed able to write until a write or the user says otherwise. Installing the audit
    /// observer ([`Core::audit_observer`]) on `client` is the caller's job.
    pub fn set_github(&self, client: SharedGitHub, mode: AccessMode) -> Result<()> {
        *self
            .slot
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = client;
        let previous = self
            .slot
            .state
            .pat
            .swap(mode == AccessMode::Pat, Ordering::SeqCst);
        self.store.with(|conn| put(conn, "mode", mode.as_str()))?;
        if previous != (mode == AccessMode::Pat) {
            self.slot.state.set_read_only(false);
        }
        Ok(())
    }

    /// Marks the credentials read-only (or writable again). The UI offers it after "Test
    /// connection", and a `Forbidden` write sets it on its own.
    pub fn set_github_read_only(&self, read_only: bool) {
        self.slot.state.set_read_only(read_only);
    }

    /// Refuses a write while the credentials are read-only. Called at the publisher and outbox
    /// entry points as a backstop for the UI, which disables those actions.
    pub(crate) fn ensure_writable(&self) -> Result<()> {
        if self.slot.state.read_only.load(Ordering::SeqCst) {
            Err(CoreError::ReadOnly)
        } else {
            Ok(())
        }
    }

    /// "Test connection": runs every read operation (R1–R13) against `repository_id` and one of
    /// its PRs, and reports pass or fail for each. Never runs a write.
    pub fn test_github_connection(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<ConnectionTest> {
        let repository = self.repository(repository_id)?;
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let pr = repo.pr(number);
        let github = &self.github;
        let mut checks = Vec::new();
        let mut run = |id: OperationId, outcome: GhResult<()>| checks.push(check(id, outcome));

        run(OperationId::R1, github.viewer().map(drop));
        run(OperationId::R2, github.repository(&repo).map(drop));
        run(OperationId::R3, github.open_pull_requests(&repo).map(drop));
        run(
            OperationId::R4,
            github
                .search_pull_requests(&repo, SearchFilter::InvolvesMe)
                .map(drop),
        );
        run(
            OperationId::R5,
            github
                .poll_pull_requests(std::slice::from_ref(&pr))
                .map(drop),
        );
        let details = github.pull_request_details(&pr);
        // R13 asks about the PR's own description, by the node id R6 reports.
        let pr_id = match &details {
            Ok(details) => Ok(details.summary.id.clone()),
            Err(error) => Err(error.clone()),
        };
        run(OperationId::R6, details.map(drop));
        run(OperationId::R7, github.review_threads(&pr).map(drop));
        run(OperationId::R8, github.reviews(&pr).map(drop));
        run(OperationId::R9, github.conversation_comments(&pr).map(drop));
        run(OperationId::R10, github.pending_review(&pr).map(drop));
        run(
            OperationId::R11,
            github.ci_status(std::slice::from_ref(&pr)).map(drop),
        );
        run(OperationId::R12, github.assignable_users(&repo).map(drop));
        run(
            OperationId::R13,
            pr_id.and_then(|id| github.attachment_links(&[id]).map(drop)),
        );

        Ok(ConnectionTest {
            repository: repository.full_name,
            number,
            all_passed: checks.iter().all(|c| c.passed),
            checks,
        })
    }
}

fn check(id: OperationId, outcome: GhResult<()>) -> ConnectionCheck {
    let operation = catalog::operation(id);
    debug_assert!(OPERATIONS.iter().any(|o| o.id == id));
    let (message, missing_permission) = match outcome {
        Ok(()) => (None, None),
        Err(GitHubError::Forbidden {
            accepted_permissions,
            ..
        }) => {
            let needs = accepted_permissions.unwrap_or_else(|| operation.pat_permission.to_owned());
            (
                Some(format!(
                    "GitHub refused this: the token is missing a permission ({needs})."
                )),
                Some(needs),
            )
        }
        Err(GitHubError::NotAuthenticated { .. }) => (
            Some("GitHub rejected the credentials (missing, expired or revoked).".to_owned()),
            None,
        ),
        Err(error) => (Some(error.to_string()), None),
    };
    ConnectionCheck {
        operation: format!("{id:?}"),
        name: operation.name.to_owned(),
        passed: message.is_none(),
        message,
        missing_permission,
    }
}

fn get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM github_access_settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

fn put(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO github_access_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}
