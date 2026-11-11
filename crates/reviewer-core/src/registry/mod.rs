//! Repository registry (spec: Modules › Repository registry).
//!
//! A **repository** is one `owner/repo`, however many local folders point at it. Registering a
//! folder resolves its common git directory and its GitHub remote, so every worktree of a clone
//! maps to the same repository.

mod local;
mod remote_url;
mod store;

pub(crate) use store::store_github_details;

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
    /// Local folders of this repository: the main clone first, then its worktrees. Read live from
    /// `git worktree list` on every load, so new and removed worktrees show up on their own.
    /// Empty when the clone can't be read (for example, it was moved or deleted).
    pub folders: Vec<RepositoryFolder>,
    /// GitHub node id (catalog operation R2). `None` until resolved on GitHub.
    pub github_node_id: Option<String>,
    /// Your permission level on the repository (R2), such as `WRITE`. `None` until resolved.
    pub viewer_permission: Option<String>,
    /// Open PRs on GitHub as of the most recently loaded PR list (any filter; R3). `None` until a
    /// PR list was loaded.
    pub open_pull_request_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryFolder {
    /// The worktree's top-level folder.
    pub path: String,
    /// Checked-out branch; `None` on a detached HEAD.
    pub branch: Option<String>,
    /// The main clone, as opposed to a linked worktree.
    pub is_main: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub repository: Repository,
    pub outcome: RegistrationOutcome,
    /// Set when the repository was registered but GitHub couldn't be checked (offline, `gh` not
    /// ready, or no access). The repository works locally; details are filled in later.
    pub github_warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationOutcome {
    /// A new repository was registered.
    Added,
    /// The folder belongs to an already registered repository (the clone or any of its
    /// worktrees); nothing changed.
    AlreadyRegistered,
}

impl Core {
    /// Every registered repository, ordered by `owner/repo`.
    pub fn list_repositories(&self) -> Result<Vec<Repository>> {
        let repositories = self.store.with(|conn| store::load_all(conn))?;
        Ok(repositories
            .into_iter()
            .map(|r| self.with_folders(r))
            .collect())
    }

    pub fn repository(&self, id: RepositoryId) -> Result<Repository> {
        let repository = self.store.with(|conn| store::load(conn, id))?;
        Ok(self.with_folders(repository))
    }

    /// Fills in the folders from git, outside the storage lock (it spawns `git`).
    fn with_folders(&self, mut repository: Repository) -> Repository {
        repository.folders = local::worktrees(&self.tools, &repository.common_git_dir)
            .unwrap_or_default()
            .into_iter()
            // Reviewer's own worktrees (see `crate::editor`) aren't the user's folders.
            .filter(|worktree| !self.is_managed_worktree(Path::new(&worktree.path)))
            .map(|worktree| RepositoryFolder {
                path: worktree.path,
                branch: worktree.branch,
                is_main: worktree.is_main,
            })
            .collect();
        repository
    }

    /// Registers the repository that `folder` (a clone, one of its worktrees, or any folder inside
    /// them) belongs to. All of the clone's worktrees come with it; picking another worktree of an
    /// already registered clone resolves to the existing repository.
    pub fn register_repository(&self, folder: impl AsRef<Path>) -> Result<Registration> {
        // Resolve outside the storage lock: it spawns `git`.
        let local = local::resolve(&self.tools, folder.as_ref())?;

        // Saved from local data first: registering never depends on GitHub being reachable.
        let (mut repository, outcome) = self.store.with(|conn| {
            let (id, outcome) = store::save(conn, &local)?;
            Ok((store::load(conn, id)?, outcome))
        })?;

        // R2: node id, your permission and GitHub's default branch, unless already known.
        let mut github_warning = None;
        if repository.github_node_id.is_none() {
            match self.resolve_on_github(&repository) {
                Ok(()) => repository = self.store.with(|conn| store::load(conn, repository.id))?,
                Err(warning) => github_warning = Some(warning),
            }
        }

        Ok(Registration {
            repository: self.with_folders(repository),
            outcome,
            github_warning,
        })
    }

    /// Forgets a repository. Its folders, branches and worktrees are not touched; its followed
    /// PRs are unfollowed (their refs under `refs/reviewer/` deleted, their data with the row) and
    /// Reviewer's managed worktrees of it are removed.
    pub fn remove_repository(&self, id: RepositoryId) -> Result<()> {
        if let Ok(repository) = self.repository(id) {
            self.forget_followed_pull_requests(&repository);
            self.remove_managed_worktrees(&repository);
        }
        self.store.with(|conn| store::remove(conn, id))
    }
}
