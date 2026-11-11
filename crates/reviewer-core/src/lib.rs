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
//!   [`environment`] (tool and storage status for Settings), [`diff`] (the diff viewer's view
//!   model, context and full-file reads).
//!
//! Integration seams:
//! - **GitHub client** — any [`reviewer_github::GitHub`] implementation goes into [`CoreConfig`]
//!   (the app uses the `gh` CLI client; tests use `FakeGitHub`). See [`github`].
//! - **Git layer** — `reviewer_git` takes over git work (fetching, diffs). It should receive the
//!   same [`ToolEnv`] so it resolves `git` on the user's shell PATH.

pub mod catalog;
pub mod diff;
pub mod environment;
pub mod error;
pub mod github;
pub mod registry;
mod storage;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviewer_github::{Client, GitHub};

pub use catalog::CatalogOperation;
pub use diff::{
    ContextRequest, DiffCommits, DiffFile, DiffFileStatus, DiffGap, DiffHunk, DiffLine,
    DiffLineKind, DiffView, FullFileRequest,
};
pub use environment::{Environment, ToolStatus};
pub use error::{CoreError, ErrorMessage, Result};
pub use github::GitHubStatus;
pub use registry::{Registration, RegistrationOutcome, Repository, RepositoryFolder, RepositoryId};
pub use reviewer_github::catalog::{Access, OperationId};
pub use tools::ToolEnv;

use storage::Store;

/// How to open a [`Core`]. The caller injects everything environment-specific, so the app passes
/// its Application Support directory and shell PATH while tests pass temp dirs.
#[derive(Clone)]
pub struct CoreConfig {
    data_dir: PathBuf,
    tools: ToolEnv,
    github: Option<SharedGitHub>,
}

/// The GitHub client the core uses: the `gh` CLI client in the app, `FakeGitHub` in tests.
pub type SharedGitHub = Arc<dyn GitHub + Send + Sync>;

impl std::fmt::Debug for CoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreConfig")
            .field("data_dir", &self.data_dir)
            .field("tools", &self.tools)
            .field("github", &self.github.as_ref().map(|_| "custom"))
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
        }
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
    store: Store,
    tools: ToolEnv,
    github: SharedGitHub,
}

impl Core {
    /// Opens (creating if needed) the local database and brings its schema up to date.
    pub fn open(config: CoreConfig) -> Result<Self> {
        let store = Store::open(&config.data_dir)?;
        let github = config
            .github
            .unwrap_or_else(|| Arc::new(Client::gh(config.tools.search_path())));
        Ok(Self {
            store,
            tools: config.tools,
            github,
        })
    }

    /// Where the SQLite database lives.
    pub fn database_path(&self) -> &Path {
        self.store.path()
    }
}
