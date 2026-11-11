//! Worktrees for the editor launcher: find the user's own worktree at a
//! commit, or manage a detached one in an app-owned folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::oid::Oid;
use crate::repo::Repo;

/// Hooks must not run for the app's own checkouts (a post-checkout hook
/// could install dependencies, touch other worktrees…).
const NO_HOOKS: &str = "core.hooksPath=/dev/null";

/// One worktree of a repository, as `git worktree list` reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub path: PathBuf,
    /// The checked-out commit; `None` for a bare repository or an unborn branch.
    pub head: Option<Oid>,
    /// The checked-out branch (`refs/heads/…`), if not detached.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    /// Its folder is gone; git will prune it.
    pub prunable: bool,
}

impl Worktree {
    /// Usable for opening files: an existing, non-bare worktree.
    pub fn is_usable(&self) -> bool {
        !self.bare && !self.prunable && self.path.is_dir()
    }
}

impl Repo {
    /// All worktrees of the repository, main worktree first.
    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        let out = self.git_bytes(&["worktree", "list", "--porcelain", "-z"])?;
        let mut worktrees = Vec::new();
        let mut current: Option<Worktree> = None;
        for token in out.split(|b| *b == 0) {
            let line = String::from_utf8_lossy(token);
            if line.is_empty() {
                worktrees.extend(current.take());
                continue;
            }
            let (key, value) = line.split_once(' ').unwrap_or((&line, ""));
            if key == "worktree" {
                worktrees.extend(current.take());
                current = Some(Worktree {
                    path: PathBuf::from(value),
                    head: None,
                    branch: None,
                    detached: false,
                    bare: false,
                    locked: false,
                    prunable: false,
                });
                continue;
            }
            let Some(wt) = current.as_mut() else {
                return Err(Error::Parse(format!("worktree list line {line:?}")));
            };
            match key {
                "HEAD" => wt.head = Oid::new(value).ok().filter(|o| !o.is_null()),
                "branch" => wt.branch = Some(value.to_owned()),
                "detached" => wt.detached = true,
                "bare" => wt.bare = true,
                "locked" => wt.locked = true,
                "prunable" => wt.prunable = true,
                _ => {}
            }
        }
        worktrees.extend(current);
        Ok(worktrees)
    }

    /// The first usable worktree whose HEAD is exactly `commit` (where the
    /// editor can open files safely), if any.
    pub fn worktree_at(&self, commit: &Oid) -> Result<Option<Worktree>> {
        Ok(self
            .worktrees()?
            .into_iter()
            .find(|wt| wt.is_usable() && wt.head.as_ref() == Some(commit)))
    }

    /// Create a detached worktree at `commit` in `path` (which must not exist
    /// or be empty). Hooks do not run.
    pub fn add_managed_worktree(&self, path: &Path, commit: &Oid) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                action: "creating",
                path: parent.to_owned(),
                source,
            })?;
        }
        let mut args: Vec<OsString> = [
            "-c", NO_HOOKS, "worktree", "add", "--quiet", "--detach", "--",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        args.push(path.as_os_str().to_owned());
        args.push(commit.as_str().into());
        self.git().run(self.git_dir(), &args, None).map(drop)
    }

    /// Check out `commit` (detached) in a managed worktree, discarding any
    /// edits to tracked files there. Refuses worktrees that are not detached
    /// worktrees of this repository, so a user's worktree is never touched.
    pub fn move_managed_worktree(&self, path: &Path, commit: &Oid) -> Result<()> {
        let worktree = self
            .managed_worktree(path)?
            .ok_or_else(|| Error::NotManagedWorktree(path.to_owned()))?;
        self.git()
            .run(
                &worktree.path,
                [
                    "-c",
                    NO_HOOKS,
                    "checkout",
                    "--quiet",
                    "--detach",
                    "--force",
                    commit.as_str(),
                ],
                None,
            )
            .map(drop)
    }

    /// Remove a managed worktree and its folder. Succeeds if it is already
    /// gone; refuses worktrees that are not detached worktrees of this
    /// repository.
    pub fn remove_managed_worktree(&self, path: &Path) -> Result<()> {
        match self.managed_worktree(path)? {
            Some(worktree) => {
                let mut args: Vec<OsString> = ["worktree", "remove", "--force", "--"]
                    .iter()
                    .map(OsString::from)
                    .collect();
                args.push(worktree.path.into_os_string());
                self.git().run(self.git_dir(), &args, None).map(drop)
            }
            None if !path.exists() => Ok(()),
            None => Err(Error::NotManagedWorktree(path.to_owned())),
        }
    }

    /// The listed, detached, non-main worktree at `path`, if there is one.
    /// Errors if `path` is a worktree that is not detached.
    fn managed_worktree(&self, path: &Path) -> Result<Option<Worktree>> {
        let wanted = normalize_path(path);
        let worktrees = self.worktrees()?;
        let main = worktrees.first().map(|wt| normalize_path(&wt.path));
        let Some(found) = worktrees
            .into_iter()
            .skip(1)
            .find(|wt| normalize_path(&wt.path) == wanted)
        else {
            return if main.as_ref() == Some(&wanted) {
                Err(Error::NotManagedWorktree(path.to_owned()))
            } else {
                Ok(None)
            };
        };
        if found.detached && !found.bare && found.branch.is_none() {
            Ok(Some(found))
        } else {
            Err(Error::NotManagedWorktree(path.to_owned()))
        }
    }
}

/// Canonicalize as much of the path as exists, so `/var/…` and
/// `/private/var/…` compare equal on macOS even after the folder is deleted.
fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => normalize_path(parent).join(name),
        _ => path.to_owned(),
    }
}
