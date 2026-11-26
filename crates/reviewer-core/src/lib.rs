//! reviewer-core — the **core service API**.
//!
//! Everything the UI can do is a method on [`Core`]: plain, synchronous Rust that the Tauri shell
//! runs off the main thread and that tests drive in-process. Every method returns either a result
//! or a [`CoreError`], whose `Display` text is a message a user can read ([`ErrorMessage`] is the
//! serialisable form the UI receives).
//!
//! Layout, so later features slot in the same way:
//! - Shared infrastructure: `storage` (SQLite + versioned migrations), [`tools`] (spawning `git`
//!   and `gh` on an injected PATH), [`error`].
//! - One module per feature, each adding its own `impl Core` block and owning its tables' SQL:
//!   [`registry`] (repository registry), [`catalog`] (GitHub operation catalog),
//!   [`environment`] (tool and storage status for Settings), [`pull_requests`] (the PR list),
//!   [`follow`] (followed PRs, their refs and revisions), [`diff`] (the diff viewer's view
//!   model, context and full-file reads), [`find`] (⌘F across a PR: `git grep` on the head
//!   commit), [`commits`] (a revision's commits), [`sync`]
//!   (background sync, new revisions, ref cleanup), [`review_state`] (applied change blocks,
//!   matching across PRs, reopened blocks and progress), [`avatars`] (avatar images cached for
//!   offline use), [`attachments`] (images and videos in comments, cached for offline use),
//!   [`structure`] (the Layers view's layers and nodes, from
//!   `reviewer-structure`), [`drafts`] (local review comments and their anchors), [`editor`]
//!   (where to open a file in an editor: your worktree at the pinned head, or a managed one),
//!   [`threads`] (existing review threads placed on the pinned revision, and the new-replies
//!   badge), [`publisher`] (publishing drafts as one GitHub review), [`audit`] (the local log of
//!   every GitHub write), [`outbox`] (queued replies, resolve actions and top-level comments,
//!   sent with the review or right away), [`adopt`] (your pending review on github.com, imported
//!   as drafts and queued replies, and replaced when publishing), [`llm`] (LLM settings, pricing
//!   and the cost ledger), [`ordering`] (ordering runs, stale orderings and follow-up questions).
//!
//! Integration seams:
//! - **GitHub client** — any [`reviewer_github::GitHub`] implementation goes into [`CoreConfig`]
//!   (the app uses the `gh` CLI client; tests use `FakeGitHub`). See [`github`].
//! - **Git layer** — `reviewer_git` does the git work (fetching, diffs). It is spawned through
//!   [`ToolEnv::git`], so it resolves `git` on the user's shell PATH. A followed PR's clone and
//!   pinned revision come from `Core::open_git_repo` and [`Core::pinned_revision`].

pub mod access;
pub mod adopt;
pub mod assignees;
pub mod attachments;
pub mod audit;
pub mod avatars;
pub mod catalog;
pub mod commits;
pub mod conversation;
pub mod diff;
pub mod disk_usage;
pub mod drafts;
pub mod editor;
pub mod environment;
pub mod error;
pub mod find;
pub mod follow;
pub mod github;
pub mod llm;
pub mod ordering;
pub mod outbox;
pub mod publisher;
pub mod pull_requests;
pub mod reactions;
pub mod registry;
pub mod repo_settings;
pub mod review_data;
pub mod review_state;
mod storage;
pub mod structure;
pub mod symbols;
pub mod sync;
pub mod test_settings;
pub mod threads;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use reviewer_github::{Client, GitHub};

pub use access::{AccessMode, ConnectionCheck, ConnectionTest, GitHubAccess};
pub use adopt::{AdoptedReview, PendingReviewCheck};
pub use assignees::{Assignable, AssigneeChange};
pub use attachments::{
    AttachedFile, AttachmentFetchError, AttachmentFetcher, AttachmentKind, AttachmentStatus,
    AttachmentSweep, CachedAttachment, HttpAttachmentFetcher, LOCAL_LINK, MAX_UPLOAD_IMAGE_BYTES,
    MAX_UPLOAD_VIDEO_BYTES,
};
pub use audit::AuditEntry;
pub use avatars::{Avatar, AvatarFetcher, AvatarSource, FetchError, HttpAvatarFetcher};
pub use catalog::CatalogOperation;
pub use commits::RevisionCommit;
pub use conversation::{Conversation, ConversationItem, ItemKind};
pub use diff::{
    ContextRequest, DiffBlock, DiffBlockKind, DiffCommits, DiffFile, DiffFileStatus, DiffGap,
    DiffHunk, DiffLine, DiffLineKind, DiffOptions, DiffView, FullFileRequest,
};
pub use drafts::{
    CodeExcerpt, Draft, DraftId, DraftKind, DraftTarget, DraftTriage, DraftsReanchored,
    ExcerptLine, NewDraft, PullRequestDrafts, SuggestedPlace, TriageAction, TriageDraft,
    TriageOutcome, TriageSummary,
};
pub use editor::{EditorLocation, WorktreeKind};
pub use environment::{Environment, ToolStatus};
pub use error::{CoreError, ErrorMessage, Result};
pub use find::{FindRequest, FindResult, FoundFile, FoundLine};
pub use follow::{FollowedPr, MoveReport, PrLabel, PrState, RevisionInfo};
pub use github::GitHubStatus;
pub use llm::{
    LlmKeyRecord, LlmSettings, PrLlmCost, SharedLlm, UsageGroup, UsageReport, UsageRun, UsageTotals,
};
pub use ordering::{
    FollowUp, FollowUpCostEstimate, FollowUpTarget, LlmCall, OrderingCostEstimate, OrderingLayer,
    OrderingLayerKind, OrderingNode, OrderingRevision, PrOrdering,
};
pub use outbox::{
    NewOutboxItem, OutboxEdit, OutboxItem, OutboxItemId, OutboxKind, OutboxThread,
    PullRequestOutbox, ReactionSubject, ReactionSubjectKind, SentNow, ThreadAction,
};
pub use publisher::{
    MovedTo, PreviewComment, PreviewPlacement, PreviewResolution, PublishError, PublishFailure,
    PublishPreview, PublishProgress, PublishRequest, PublishedReview, ReviewEvent,
};
pub use pull_requests::{
    CiState, CiSummary, PrAssignee, PrAuthor, PrFilter, PrSize, PrStack, PrStackNode, PrVerdict,
    PullRequestList, PullRequestRow,
};
pub use reactions::Reaction;
pub use registry::{Registration, RegistrationOutcome, Repository, RepositoryFolder, RepositoryId};
pub use repo_settings::{NoiseFile, NoiseSettings, NoiseSource};
pub use review_data::ReviewData;
pub use review_state::{
    AppliedBlock, AppliedSource, AppliedState, BlockId, FileProgress, MatchScope, ReopenedBlock,
    ReviewProgress, ReviewState, SinceChange, SinceLine,
};
pub use reviewer_github::ReactionContent;
pub use reviewer_github::catalog::{Access, OperationId};
pub use sync::{
    FollowedPrId, NewerRevision, REFS_KEPT_DAYS, SyncProblem, SyncReport, SyncStatus, SyncedPr,
    UNFOLLOW_AFTER_HOURS,
};
pub use test_settings::TestSettings;
pub use tools::ToolEnv;

pub use structure::{PrStructure, ReadingDirection, Structure, StructureBlock};
pub use symbols::{
    CodeAt, FileMatch, FileSearch, SymbolFile, SymbolIndexStatus, SymbolMatch, SymbolSearch,
    TextMatch, TextSearch,
};
pub use threads::{
    MovedReason, OutdatedReason, PullRequestThreads, Thread, ThreadComment, ThreadFit,
    ThreadOrigin, ThreadPosition,
};

use storage::Store;

/// How to open a [`Core`]. The caller injects everything environment-specific, so the app passes
/// its Application Support directory and shell PATH while tests pass temp dirs.
#[derive(Clone)]
pub struct CoreConfig {
    data_dir: PathBuf,
    tools: ToolEnv,
    github: Option<SharedGitHub>,
    avatar_fetcher: Option<Arc<dyn AvatarFetcher>>,
    attachment_fetcher: Option<Arc<dyn AttachmentFetcher>>,
    llm: Option<SharedLlm>,
}

/// The GitHub client the core uses: the `gh` CLI client in the app, `FakeGitHub` in tests.
pub type SharedGitHub = Arc<dyn GitHub + Send + Sync>;

impl std::fmt::Debug for CoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreConfig")
            .field("data_dir", &self.data_dir)
            .field("tools", &self.tools)
            .field("github", &self.github.as_ref().map(|_| "custom"))
            .field(
                "avatar_fetcher",
                &self.avatar_fetcher.as_ref().map(|_| "custom"),
            )
            .field(
                "attachment_fetcher",
                &self.attachment_fetcher.as_ref().map(|_| "custom"),
            )
            .field("llm", &self.llm.as_ref().map(|_| "custom"))
            .finish()
    }
}

impl CoreConfig {
    /// `data_dir` holds the app's local state (the SQLite database). It is created if missing.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            tools: ToolEnv::inherited(),
            github: None,
            avatar_fetcher: None,
            attachment_fetcher: None,
            llm: None,
        }
    }

    /// The LLM provider. `None` (the default) means no Anthropic key is set. The app builds an
    /// `AnthropicProvider` from the Keychain key and swaps it with [`Core::set_llm_provider`]
    /// when the key changes; tests pass a `FakeProvider`.
    pub fn llm(mut self, llm: SharedLlm) -> Self {
        self.llm = Some(llm);
        self
    }

    /// What downloads avatar images. Defaults to [`HttpAvatarFetcher`]; tests pass a stub.
    pub fn avatar_fetcher(mut self, fetcher: Arc<dyn AvatarFetcher>) -> Self {
        self.avatar_fetcher = Some(fetcher);
        self
    }

    /// What downloads attachments (images and videos in comments). Defaults to
    /// [`HttpAttachmentFetcher`]; tests pass a stub.
    pub fn attachment_fetcher(mut self, fetcher: Arc<dyn AttachmentFetcher>) -> Self {
        self.attachment_fetcher = Some(fetcher);
        self
    }

    /// The GitHub client. Defaults to the `gh` CLI client on the same PATH as [`Self::tools`].
    pub fn github(mut self, github: SharedGitHub) -> Self {
        self.github = Some(github);
        self
    }

    /// The environment spawned `git`/`gh` processes get (PATH and extra variables).
    /// Defaults to the inherited process environment.
    pub fn tools(mut self, tools: ToolEnv) -> Self {
        self.tools = tools;
        self
    }
}

/// The core service. Cheap to share behind an `Arc`; every method takes `&self` and is safe to
/// call from several threads (storage access is serialised internally).
pub struct Core {
    /// Shared with the audit log's write observer, which records writes as they happen.
    store: Arc<Store>,
    tools: ToolEnv,
    /// The GitHub client: a slot that delegates to the current client (see [`access`]).
    github: SharedGitHub,
    /// The same slot, for swapping the client and the read-only flag.
    slot: Arc<access::GitHubSlot>,
    /// Serialises following and unfollowing, which write refs in clones as well as rows.
    follow_lock: Mutex<()>,
    /// Keeps syncs from overlapping (see [`sync`]).
    sync_lock: Mutex<()>,
    /// Recent revision diffs, shared by the diff viewer and review state.
    diffs: diff::DiffCache,
    /// Cached avatar images (see [`avatars`]).
    avatars: avatars::AvatarCache,
    /// Cached attachments of comments (see [`attachments`]).
    attachments: attachments::AttachmentCache,
    /// Recent PR structures for the Layers view (see [`structure`]).
    structures: structure::StructureCache,
    symbols: symbols::SymbolIndexCache,
    /// Keeps publishes and "Send now" from overlapping (see [`publisher`], [`outbox`]).
    publish_lock: Mutex<()>,
    /// The LLM provider, if a key is set (see [`llm`]).
    llm: std::sync::RwLock<Option<SharedLlm>>,
    /// PRs with an ordering run in flight (see [`ordering`]).
    ordering_runs: ordering::RunGuard,
    /// Who can be assigned, per repository, for this session (see [`assignees`]).
    assignables: assignees::AssignableCache,
}

impl Core {
    /// Opens (creating if needed) the local database and brings its schema up to date.
    pub fn open(config: CoreConfig) -> Result<Self> {
        let store = Arc::new(Store::open(&config.data_dir)?);
        // Every write the `gh` client makes is recorded in the audit log. An injected client
        // gets the observer from its owner (see `Core::audit_observer`).
        let github = config.github.unwrap_or_else(|| {
            let audit = Arc::new(audit::AuditRecorder {
                store: Arc::clone(&store),
            });
            Arc::new(Client::gh(config.tools.search_path()).with_write_observer(audit))
        });
        let avatar_fetcher = config
            .avatar_fetcher
            .unwrap_or_else(|| Arc::new(HttpAvatarFetcher::new()));
        let attachment_fetcher = config
            .attachment_fetcher
            .unwrap_or_else(|| Arc::new(HttpAttachmentFetcher::new()));
        let slot = access::GitHubSlot::new(Arc::clone(&store), github)?;
        Ok(Self {
            store,
            tools: config.tools,
            github: slot.clone(),
            slot,
            follow_lock: Mutex::new(()),
            sync_lock: Mutex::new(()),
            diffs: diff::DiffCache::default(),
            avatars: avatars::AvatarCache::new(&config.data_dir, avatar_fetcher),
            attachments: attachments::AttachmentCache::new(&config.data_dir, attachment_fetcher),
            structures: structure::StructureCache::default(),
            symbols: symbols::SymbolIndexCache::default(),
            publish_lock: Mutex::new(()),
            llm: std::sync::RwLock::new(config.llm),
            ordering_runs: ordering::RunGuard::default(),
            assignables: assignees::AssignableCache::default(),
        })
    }

    /// Where the SQLite database lives.
    pub fn database_path(&self) -> &Path {
        self.store.path()
    }
}
