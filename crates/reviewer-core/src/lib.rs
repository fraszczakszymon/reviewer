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
//!   [`environment`] (tool and storage status for Settings).
//!
//! Integration seams (wired in later):
//! - **GitHub client** — a `reviewer_github` client goes into [`CoreConfig`] and is held by [`Core`].
//!   R1 (viewer login) belongs in a startup/status method next to [`Core::environment`]; R2
//!   (node id, default branch, permission) belongs in [`Core::register_repository`], between local
//!   resolution and persisting (see the comment there). The `repositories` table already has
//!   nullable `github_node_id` and `viewer_permission` columns for it.
//! - **Git layer** — `reviewer_git` takes over git work (fetching, diffs). It should receive the
//!   same [`ToolEnv`] so it resolves `git` on the user's shell PATH.

pub mod catalog;
pub mod environment;
pub mod error;
pub mod registry;
mod storage;
pub mod tools;

use std::path::{Path, PathBuf};

pub use catalog::CatalogOperation;
pub use environment::{Environment, ToolStatus};
pub use error::{CoreError, ErrorMessage, Result};
pub use registry::{Registration, RegistrationOutcome, Repository, RepositoryFolder, RepositoryId};
pub use reviewer_github::catalog::{Access, OperationId};
pub use tools::ToolEnv;

use storage::Store;

/// How to open a [`Core`]. The caller injects everything environment-specific, so the app passes
/// its Application Support directory and shell PATH while tests pass temp dirs.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    data_dir: PathBuf,
    tools: ToolEnv,
}

impl CoreConfig {
    /// `data_dir` holds the app's local state (the SQLite database). It is created if missing.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            tools: ToolEnv::inherited(),
        }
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
}

impl Core {
    /// Opens (creating if needed) the local database and brings its schema up to date.
    pub fn open(config: CoreConfig) -> Result<Self> {
        let store = Store::open(&config.data_dir)?;
        Ok(Self {
            store,
            tools: config.tools,
        })
    }

    /// Where the SQLite database lives.
    pub fn database_path(&self) -> &Path {
        self.store.path()
    }
}
