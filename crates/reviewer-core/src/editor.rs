//! Where to open a followed PR's code in an editor (spec: user stories 88–91; Implementation
//! Decisions › Editor launcher; ticket 13).
//!
//! [`Core::editor_location`] picks the folder an editor opens for a file of a followed PR, so
//! line numbers always match the pinned revision:
//!
//! - **Your worktree first:** the clone or one of its worktrees whose HEAD is exactly the pinned
//!   head (never one of Reviewer's own).
//! - **A managed worktree otherwise:** a detached worktree at the pinned head, created on demand
//!   at `<data dir>/worktrees/<owner>/<repo>/pr-<N>`. Nothing about it is stored: its path is
//!   derived from the PR, and its state (whether it exists, its HEAD) is read from git.
//!
//! The managed worktree follows the review: a revision move checks out the new pinned head in it
//! (hooked into `Core::pinned_revision_moved`), unfollowing removes it, and removing the
//! repository removes all of its managed worktrees. Reviewer never touches the user's own
//! worktrees: `reviewer_git` refuses to move or remove anything but a detached worktree, and only
//! paths inside Reviewer's own folder are ever handed to it. Hooks don't run for these checkouts.
//! Edits made inside a managed worktree are discarded when it moves.

use std::path::{Component, Path, PathBuf};

use reviewer_git::{Oid, Repo, Worktree};
use serde::Serialize;

use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::git_store_failure;
use crate::registry::{Repository, RepositoryId};

/// The folder in the data directory that holds managed worktrees.
const WORKTREES_DIR: &str = "worktrees";

/// Whose folder an editor opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeKind {
    /// The user's clone or one of its worktrees, at exactly the pinned head.
    Yours,
    /// A detached worktree Reviewer manages at the pinned head.
    Managed,
}

/// What to open in the editor: a folder at the pinned head, and the file inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorLocation {
    pub kind: WorktreeKind,
    /// The worktree's top-level folder (absolute): the editor's workspace.
    pub folder: String,
    /// The file's absolute path inside `folder`.
    pub file: String,
    /// The line to open at (1-based); `None` opens the file at its top.
    pub line: Option<u32>,
    /// The pinned head `folder` is at.
    pub head_oid: String,
}

impl Core {
    /// Where to open `path` (a file of the PR, relative to the repository root) of a followed
    /// PR's pinned revision, at `line`: your worktree whose HEAD is exactly the pinned head if
    /// there is one, otherwise the PR's managed worktree, created (or brought to the pinned head)
    /// on demand. See the module docs. Works offline.
    pub fn editor_location(
        &self,
        repository_id: RepositoryId,
        number: u64,
        path: &str,
        line: Option<u32>,
    ) -> Result<EditorLocation> {
        let relative = relative_path(path)?;
        // Creating or moving the managed worktree never interleaves with a revision move,
        // unfollowing (which removes it) or sync.
        let _guard = self.follow_guard();
        let head = self.pinned_revision(repository_id, number)?.head;
        let repository = self.repository(repository_id)?;
        let repo = self.open_git_repo_of(&repository)?;
        if !repo
            .has_commit(&head)
            .map_err(|error| git_store_failure(&repository, error))?
        {
            return Err(CoreError::Editor {
                message: format!(
                    "The pinned commit `{}` of PR #{number} isn't in the clone of {} any more, so there's nothing to open.",
                    head.short(),
                    repository.full_name
                ),
            });
        }
        let worktrees = repo
            .worktrees()
            .map_err(|error| git_store_failure(&repository, error))?;
        let root = self.managed_worktrees_root();
        let yours = worktrees.iter().find(|worktree| {
            worktree.is_usable()
                && worktree.head.as_ref() == Some(&head)
                && !normalize(&worktree.path).starts_with(&root)
        });
        let (kind, folder) = match yours {
            Some(worktree) => (WorktreeKind::Yours, normalize(&worktree.path)),
            None => (
                WorktreeKind::Managed,
                self.ensure_managed_worktree(&repository, &repo, &worktrees, number, &head)?,
            ),
        };

        let file = folder.join(&relative);
        if std::fs::symlink_metadata(&file).is_err() {
            return Err(CoreError::Editor {
                message: format!(
                    "{path} isn't in {} at `{}`.",
                    folder.display(),
                    head.short()
                ),
            });
        }
        Ok(EditorLocation {
            kind,
            folder: utf8(&folder)?,
            file: utf8(&file)?,
            line: line.filter(|line| *line > 0),
            head_oid: head.as_str().to_owned(),
        })
    }

    /// The PR's managed worktree at `head`: reused (and moved there if it fell behind), created,
    /// or re-created when its folder or git's record of it is gone.
    fn ensure_managed_worktree(
        &self,
        repository: &Repository,
        repo: &Repo,
        worktrees: &[Worktree],
        number: u64,
        head: &Oid,
    ) -> Result<PathBuf> {
        let path = self.managed_worktree_path(repository, number);
        let wanted = normalize(&path);
        let failure = |error| git_store_failure(repository, error);
        match worktrees
            .iter()
            .find(|worktree| normalize(&worktree.path) == wanted)
        {
            Some(worktree) if !worktree.detached || worktree.branch.is_some() || worktree.bare => {
                return Err(CoreError::Editor {
                    message: format!(
                        "Reviewer's worktree for PR #{number} at {} has a branch checked out, so Reviewer leaves it alone. Remove it (`git worktree remove`) and try again.",
                        wanted.display()
                    ),
                });
            }
            Some(worktree) if worktree.is_usable() => {
                if worktree.head.as_ref() != Some(head) {
                    repo.move_managed_worktree(&path, head).map_err(failure)?;
                }
                return Ok(wanted);
            }
            // Listed, but its folder is gone: clear git's record before adding it again.
            Some(_) => repo.remove_managed_worktree(&path).map_err(failure)?,
            None => {}
        }
        // A leftover that isn't a worktree of this clone (its clone was removed or moved, say):
        // the folder is Reviewer's own, so it goes.
        if path.exists() {
            std::fs::remove_dir_all(&path).map_err(|source| CoreError::DataDir {
                path: path.display().to_string(),
                source,
            })?;
        }
        repo.add_managed_worktree(&path, head).map_err(failure)?;
        Ok(normalize(&path))
    }

    /// **Hook** (from `Core::pinned_revision_moved`, follow lock held): the PR's managed
    /// worktree, if it has one, checks out the new pinned head. Best effort: when moving fails,
    /// the worktree is removed, and the next open creates it again at the pinned head.
    pub(crate) fn managed_worktree_follows(
        &self,
        repository_id: RepositoryId,
        number: u64,
        head_oid: &str,
    ) {
        let Ok(repository) = self.repository(repository_id) else {
            return;
        };
        let path = self.managed_worktree_path(&repository, number);
        if !path.exists() {
            return;
        }
        let (Ok(repo), Ok(head)) = (self.open_git_repo_of(&repository), Oid::new(head_oid)) else {
            return;
        };
        let wanted = normalize(&path);
        let at_head = repo.worktrees().is_ok_and(|worktrees| {
            worktrees.iter().any(|worktree| {
                normalize(&worktree.path) == wanted && worktree.head.as_ref() == Some(&head)
            })
        });
        if !at_head && repo.move_managed_worktree(&path, &head).is_err() {
            self.remove_managed_worktree(&repository, number);
        }
    }

    /// Removes a PR's managed worktree, if it has one (on unfollow; follow lock held). Best
    /// effort: a worktree someone checked a branch out in is left alone.
    pub(crate) fn remove_managed_worktree(&self, repository: &Repository, number: u64) {
        let path = self.managed_worktree_path(repository, number);
        self.remove_managed_folder(repository, &path);
        self.prune_empty_folders(repository);
    }

    /// Removes every managed worktree of a repository, as it is removed from Reviewer.
    pub(crate) fn remove_managed_worktrees(&self, repository: &Repository) {
        let _guard = self.follow_guard();
        let folder = self.managed_repository_folder(repository);
        if let Ok(entries) = std::fs::read_dir(&folder) {
            for entry in entries.flatten() {
                self.remove_managed_folder(repository, &entry.path());
            }
        }
        self.prune_empty_folders(repository);
    }

    /// Whether `path` is one of Reviewer's managed worktrees (or inside one).
    pub(crate) fn is_managed_worktree(&self, path: &Path) -> bool {
        normalize(path).starts_with(self.managed_worktrees_root())
    }

    /// `<data dir>/worktrees/<owner>/<repo>/pr-<N>`.
    fn managed_worktree_path(&self, repository: &Repository, number: u64) -> PathBuf {
        self.managed_repository_folder(repository)
            .join(format!("pr-{number}"))
    }

    fn managed_repository_folder(&self, repository: &Repository) -> PathBuf {
        self.managed_worktrees_root()
            .join(folder_name(&repository.owner))
            .join(folder_name(&repository.name))
    }

    /// `<data dir>/worktrees`, canonical as far as it exists (git reports real paths).
    fn managed_worktrees_root(&self) -> PathBuf {
        let database = self.database_path();
        normalize(&database.parent().unwrap_or(database).join(WORKTREES_DIR))
    }

    /// Removes one folder of Reviewer's under the repository's managed worktrees: through git
    /// when it's a worktree of the clone, else (a leftover, or the clone is gone) from disk.
    fn remove_managed_folder(&self, repository: &Repository, path: &Path) {
        if !self.is_managed_worktree(path) {
            return;
        }
        match self.open_git_repo_of(repository) {
            Ok(repo) => match repo.remove_managed_worktree(path) {
                Ok(()) => {}
                Err(reviewer_git::Error::NotManagedWorktree(_)) => {
                    let listed = repo.worktrees().is_ok_and(|worktrees| {
                        worktrees
                            .iter()
                            .any(|worktree| normalize(&worktree.path) == normalize(path))
                    });
                    if !listed {
                        let _ = std::fs::remove_dir_all(path);
                    }
                }
                Err(_) => {}
            },
            Err(_) => {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }

    /// Removes the repository's (and its owner's) managed-worktree folders once they're empty.
    fn prune_empty_folders(&self, repository: &Repository) {
        let folder = self.managed_repository_folder(repository);
        let _ = std::fs::remove_dir(&folder);
        if let Some(owner) = folder.parent() {
            let _ = std::fs::remove_dir(owner);
        }
    }
}

/// `path` as a relative path inside the repository: no root, no `..`.
fn relative_path(path: &str) -> Result<PathBuf> {
    let relative = Path::new(path);
    let valid = !path.is_empty()
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
    if valid {
        Ok(relative.to_path_buf())
    } else {
        Err(CoreError::Editor {
            message: format!("{path:?} isn't a path inside the repository."),
        })
    }
}

/// An owner or repository name as one folder name: GitHub's own characters are kept, anything
/// else (which GitHub doesn't allow) is replaced.
fn folder_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.chars().all(|c| c == '.') {
        format!("_{name}")
    } else {
        name
    }
}

/// Canonicalizes as much of `path` as exists, so `/var/…` and `/private/var/…` compare equal on
/// macOS even for a folder that is gone.
fn normalize(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => normalize(parent).join(name),
        _ => path.to_owned(),
    }
}

fn utf8(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| CoreError::NonUtf8Path {
            path: path.display().to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_must_stay_inside_the_repository() {
        assert_eq!(
            relative_path("app/models.py").unwrap(),
            Path::new("app/models.py")
        );
        for path in ["", "/etc/passwd", "../outside.py", "app/../../outside.py"] {
            assert!(relative_path(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn folder_names_are_single_safe_components() {
        assert_eq!(folder_name("acme"), "acme");
        assert_eq!(folder_name("widgets.js"), "widgets.js");
        assert_eq!(folder_name("a/b"), "a_b");
        assert_eq!(folder_name(".."), "_..");
    }
}
