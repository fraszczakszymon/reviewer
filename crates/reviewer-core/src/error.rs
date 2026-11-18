//! The core error type. Its `Display` text is written for the user: the UI shows it as is.

use serde::Serialize;

use crate::registry::RepositoryId;

pub type Result<T, E = CoreError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("There's no folder at {path}.")]
    FolderNotFound { path: String },

    #[error(
        "{path} isn't inside a git repository. Pick the folder of a local clone or one of its worktrees."
    )]
    NotAGitRepository { path: String },

    #[error("{}", no_github_remote_message(.path, .remotes))]
    NoGitHubRemote {
        path: String,
        /// `name url` of every remote that was found, none of them on github.com.
        remotes: Vec<String>,
    },

    #[error(
        "{full_name} is already registered from another clone ({existing_folder}). Register a worktree of that clone instead, or remove {full_name} first."
    )]
    RegisteredFromAnotherClone {
        full_name: String,
        existing_folder: String,
    },

    #[error("That repository isn't registered any more.")]
    RepositoryNotFound { id: RepositoryId },

    #[error(
        "Couldn't find `git` on your shell's PATH. Install it with `xcode-select --install` or Homebrew (`brew install git`), then restart Reviewer."
    )]
    GitNotFound,

    #[error("Couldn't run {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },

    #[error("`{command}` failed: {stderr}")]
    Git { command: String, stderr: String },

    #[error("Reviewer only supports UTF-8 paths, and this one isn't: {path}")]
    NonUtf8Path { path: String },

    #[error("Couldn't use Reviewer's data folder {path}: {source}")]
    DataDir {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error(
        "Reviewer's database was written by a newer version of the app (schema {found}; this version understands up to {supported}). Update Reviewer to open it."
    )]
    DatabaseTooNew { found: u32, supported: u32 },

    #[error("Reviewer's local database failed: {0}")]
    Storage(#[from] rusqlite::Error),

    /// GitHub (or the clone's remote) can't be reached. What's already on this machine still
    /// works; the message says what couldn't be done.
    #[error("{message}")]
    Offline { message: String },

    /// GitHub answered, but not with what was asked for (not logged in, no access, rate
    /// limited…), phrased for the user.
    #[error("{message}")]
    GitHub { message: String },

    #[error("PR #{number} isn't followed.")]
    NotFollowed {
        repository_id: RepositoryId,
        number: u64,
    },

    /// Fetching a PR from the clone's remote failed for a reason other than being offline.
    #[error("{message}")]
    FetchFailed { message: String },

    /// Reviewer's git work in the clone (refs, revisions, objects) failed.
    #[error("{message}")]
    GitStore { message: String },

    #[error("PR #{number} has no revision {revision}.")]
    RevisionNotFound { number: u64, revision: u32 },

    /// The Layers view's structure couldn't be built (a layer rule's glob is invalid, or
    /// the revision's files couldn't be read).
    #[error("Couldn't group this PR into layers: {message}")]
    Structure { message: String },

    /// Test-file globs that can't be saved (an invalid glob), phrased for the user.
    #[error("{message}")]
    InvalidTestGlobs { message: String },

    /// Someone who isn't assignable in the repository, phrased for the user.
    #[error("{message}")]
    InvalidAssignee { message: String },

    #[error("That draft doesn't exist any more (it was published or deleted).")]
    DraftNotFound { id: i64 },

    /// A draft that can't be saved as asked (no text, a suggestion on old lines, lines that
    /// aren't in the file…), phrased for the user.
    #[error("{message}")]
    InvalidDraft { message: String },

    /// A file can't be opened in an editor (a path outside the repository, a file that isn't at
    /// the pinned head, Reviewer's worktree in an unexpected state…), phrased for the user.
    #[error("{message}")]
    Editor { message: String },

    #[error("That outbox item doesn't exist any more (it was sent or deleted).")]
    OutboxItemNotFound { id: i64 },

    /// A reply, resolve action or comment that can't be queued or sent as asked (no text, a
    /// thread that isn't on the PR, one GitHub doesn't let you reply to…), phrased for the user.
    #[error("{message}")]
    InvalidOutboxItem { message: String },

    /// LLM settings or a pricing table that can't be saved, phrased for the user.
    #[error("{message}")]
    InvalidLlmSettings { message: String },

    /// A file that can't be attached to a comment (not an image or video, too big, not what its
    /// name says), phrased for the user.
    #[error("{message}")]
    InvalidAttachment { message: String },

    #[error("{path} isn't in the revision being reviewed.")]
    FileNotInRevision { path: String },

    /// The GitHub credentials can't write (a token without Pull requests: write), so publishing
    /// and "Send now" are refused. Drafts and queued items still save.
    #[error(
        "Reviewer is read-only with this GitHub token: it has no write permission. Your drafts and queued items stay saved; to publish or send, give the token Pull requests: write (or switch to the GitHub CLI) in Settings › GitHub access."
    )]
    ReadOnly,

    /// No Anthropic API key is set, so LLM features are off.
    #[error("Add an Anthropic API key in Settings › LLM to use LLM features.")]
    LlmNotConfigured,

    /// An LLM call failed (a rejected key, a rate limit, a refusal, output that doesn't match the
    /// schema…), phrased for the user. Usage the API still billed is recorded anyway.
    #[error("{message}")]
    Llm { message: String },

    /// An ordering or follow-up that can't be made or shown as asked (nothing to order, a run
    /// already in progress, a question about a stale ordering…), phrased for the user.
    #[error("{message}")]
    Ordering { message: String },
}

fn no_github_remote_message(path: &str, remotes: &[String]) -> String {
    if remotes.is_empty() {
        format!(
            "{path} has no remotes. Reviewer needs a remote on github.com to know which repository this is."
        )
    } else {
        format!(
            "None of the remotes of {path} point at github.com ({}). Reviewer only works with GitHub repositories.",
            remotes.join(", ")
        )
    }
}

impl CoreError {
    /// A stable, machine-readable kind the UI can branch on (the message is for people).
    pub fn code(&self) -> &'static str {
        match self {
            Self::FolderNotFound { .. } => "folder_not_found",
            Self::NotAGitRepository { .. } => "not_a_git_repository",
            Self::NoGitHubRemote { .. } => "no_github_remote",
            Self::RegisteredFromAnotherClone { .. } => "registered_from_another_clone",
            Self::RepositoryNotFound { .. } => "repository_not_found",
            Self::GitNotFound => "git_not_found",
            Self::Spawn { .. } => "spawn_failed",
            Self::Git { .. } => "git_failed",
            Self::NonUtf8Path { .. } => "non_utf8_path",
            Self::DataDir { .. } => "data_dir",
            Self::DatabaseTooNew { .. } => "database_too_new",
            Self::Storage(_) => "storage",
            Self::Offline { .. } => "offline",
            Self::GitHub { .. } => "github",
            Self::NotFollowed { .. } => "not_followed",
            Self::FetchFailed { .. } => "fetch_failed",
            Self::GitStore { .. } => "git_store",
            Self::RevisionNotFound { .. } => "revision_not_found",
            Self::Structure { .. } => "structure",
            Self::InvalidTestGlobs { .. } => "invalid_test_globs",
            Self::InvalidAssignee { .. } => "invalid_assignee",
            Self::DraftNotFound { .. } => "draft_not_found",
            Self::InvalidDraft { .. } => "invalid_draft",
            Self::Editor { .. } => "editor",
            Self::OutboxItemNotFound { .. } => "outbox_item_not_found",
            Self::InvalidOutboxItem { .. } => "invalid_outbox_item",
            Self::InvalidLlmSettings { .. } => "invalid_llm_settings",
            Self::InvalidAttachment { .. } => "invalid_attachment",
            Self::FileNotInRevision { .. } => "file_not_in_revision",
            Self::ReadOnly => "read_only",
            Self::LlmNotConfigured => "llm_not_configured",
            Self::Llm { .. } => "llm",
            Self::Ordering { .. } => "ordering",
        }
    }

    /// The message shown to the user.
    pub fn user_message(&self) -> ErrorMessage {
        ErrorMessage::new(self.code(), self.to_string())
    }
}

/// What a failed command returns to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorMessage {
    pub code: String,
    pub message: String,
}

impl ErrorMessage {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<CoreError> for ErrorMessage {
    fn from(error: CoreError) -> Self {
        error.user_message()
    }
}

impl From<&CoreError> for ErrorMessage {
    fn from(error: &CoreError) -> Self {
        error.user_message()
    }
}

impl std::fmt::Display for ErrorMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
