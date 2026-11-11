//! Repository registry (spec: Modules › Repository registry).
//!
//! A **repository** is one `owner/repo`, however many local folders point at it. Registering a
//! folder resolves its common git directory and its GitHub remote, so every worktree of a clone
//! maps to the same repository.

mod local;
mod remote_url;
mod store;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RepositoryId(pub i64);

impl std::fmt::Display for RepositoryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub id: RepositoryId,
    pub owner: String,
    pub name: String,
    /// `owner/repo`.
    pub full_name: String,
    pub default_branch: String,
    /// The git remote that points at the repository on GitHub; PRs are fetched from it.
    pub remote_name: String,
    pub remote_url: String,
    /// The clone's common git directory (shared by all of its worktrees), canonicalized.
    pub common_git_dir: String,
    /// Local folders of this repository (the main clone and its worktrees), oldest first.
    pub folders: Vec<RepositoryFolder>,
    /// GitHub node id (catalog operation R2). `None` until resolved on GitHub.
    pub github_node_id: Option<String>,
    /// Your permission level on the repository (R2), such as `WRITE`. `None` until resolved.
    pub viewer_permission: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryFolder {
    /// Canonical path of the worktree's top-level folder.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub repository: Repository,
    pub outcome: RegistrationOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationOutcome {
    /// A new repository was registered.
    Added,
    /// The folder is another worktree of an already registered repository and was added to it.
    FolderAdded,
    /// The folder was already registered; nothing changed.
    AlreadyRegistered,
}

impl Core {
    /// Every registered repository, ordered by `owner/repo`.
    pub fn list_repositories(&self) -> Result<Vec<Repository>> {
        self.store.with(|conn| store::load_all(conn))
    }

    pub fn repository(&self, id: RepositoryId) -> Result<Repository> {
        self.store.with(|conn| store::load(conn, id))
    }

    /// Registers the repository that `folder` (a clone, one of its worktrees, or any folder inside
    /// them) belongs to. Another worktree of an already registered clone is recorded as an extra
    /// folder of that repository instead of creating a second one.
    pub fn register_repository(&self, folder: impl AsRef<Path>) -> Result<Registration> {
        // Resolve outside the storage lock: it spawns `git`.
        let local = local::resolve(&self.tools, folder.as_ref())?;

        // Integration point (catalog operation R2): resolve `local.github` on GitHub here, before
        // writing — node id, default branch (GitHub's answer replaces the local guess) and your
        // permission level — and store them with the repository.

        self.store.with(|conn| {
            let (id, outcome) = store::save(conn, &local)?;
            Ok(Registration {
                repository: store::load(conn, id)?,
                outcome,
            })
        })
    }

    /// Forgets a repository and its folders. The folders themselves are not touched.
    pub fn remove_repository(&self, id: RepositoryId) -> Result<()> {
        // Later tickets: also unfollow its PRs and delete their refs under `refs/reviewer/`.
        self.store.with(|conn| store::remove(conn, id))
    }
}
