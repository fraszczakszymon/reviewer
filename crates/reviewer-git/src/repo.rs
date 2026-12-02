//! Opening a repository, fetching PRs into the private ref namespace, and
//! revisions.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Git;
use crate::error::{Error, Result};
use crate::oid::Oid;

/// Names of the private refs that hold a followed PR's commits. They live
/// under `refs/reviewer/`, so `git branch` never lists them and no remote's
/// fetch refspec (hence no `git fetch --prune`) ever touches them.
pub mod refs {
    /// `refs/reviewer/pr/<N>/` — every ref of one PR.
    pub fn prefix(pr: u64) -> String {
        format!("refs/reviewer/pr/{pr}/")
    }

    /// `refs/reviewer/pr/<N>/head` — the PR head as last fetched.
    pub fn head(pr: u64) -> String {
        format!("refs/reviewer/pr/{pr}/head")
    }

    /// `refs/reviewer/pr/<N>/base` — the base branch tip as last fetched.
    pub fn base(pr: u64) -> String {
        format!("refs/reviewer/pr/{pr}/base")
    }

    /// `refs/reviewer/pr/<N>/rev/<n>` — the head of revision `n`, kept so its
    /// commits survive force-pushes and `git gc`.
    pub fn revision(pr: u64, number: u32) -> String {
        format!("refs/reviewer/pr/{pr}/rev/{number}")
    }
}

/// Reviewer's share of a clone ([`Repo::reviewer_storage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerStorage {
    /// Refs under `refs/reviewer/`.
    pub refs: usize,
    /// Disk size of the objects only those refs reach.
    pub bytes: u64,
}

/// One observed state of a followed PR. The diff of a revision is GitHub's
/// three-dot diff: `merge_base` → `head`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Revision {
    pub head: Oid,
    pub base: Oid,
    pub merge_base: Oid,
}

/// A local repository (any of its worktrees, or the bare/common git dir).
///
/// Every operation runs against the common git directory, never inside a
/// worktree, so no HEAD, index or working tree is ever read or written —
/// except the managed worktrees this crate creates itself.
pub struct Repo {
    git: Git,
    git_dir: PathBuf,
    objects: gix::ThreadSafeRepository,
}

impl std::fmt::Debug for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repo")
            .field("git_dir", &self.git_dir)
            .finish()
    }
}

impl Repo {
    /// Open the repository containing `path` (a clone, one of its worktrees,
    /// a subfolder of either, or a git directory).
    pub fn open(git: Git, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let (output, _) = git.output(
            path,
            ["rev-parse", "--path-format=absolute", "--git-common-dir"],
            None,
        )?;
        if !output.status.success() {
            return Err(Error::NotARepository {
                path: path.to_owned(),
                reason: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        let dir = String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned();
        let git_dir = PathBuf::from(&dir)
            .canonicalize()
            .map_err(|source| Error::Io {
                action: "resolving",
                path: PathBuf::from(&dir),
                source,
            })?;
        let objects =
            gix::ThreadSafeRepository::open_opts(&git_dir, gix::open::Options::isolated())
                .map_err(|err| Error::NotARepository {
                    path: path.to_owned(),
                    reason: err.to_string(),
                })?;
        Ok(Repo {
            git,
            git_dir,
            objects,
        })
    }

    /// The common git directory: shared by every worktree, and where the
    /// `refs/reviewer/` namespace lives. Repositories are deduplicated on it.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The spawner this repository uses.
    pub fn git(&self) -> &Git {
        &self.git
    }

    pub(crate) fn objects(&self) -> gix::Repository {
        self.objects.to_thread_local()
    }

    pub(crate) fn git_bytes<S: AsRef<std::ffi::OsStr>>(&self, args: &[S]) -> Result<Vec<u8>> {
        self.git.run(&self.git_dir, args, None)
    }

    pub(crate) fn git_text<S: AsRef<std::ffi::OsStr>>(&self, args: &[S]) -> Result<String> {
        self.git.run_text(&self.git_dir, args)
    }

    /// The names of the clone's remotes.
    pub fn remotes(&self) -> Result<Vec<String>> {
        Ok(self
            .git_text(&["remote"])?
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Fetch PR `pr` from `remote` into `refs/reviewer/pr/<N>/head` (from
    /// `refs/pull/<N>/head`, which also serves fork PRs) and
    /// `refs/reviewer/pr/<N>/base` (from `refs/heads/<base_branch>`), and
    /// return the resulting revision. Does not record a revision ref; see
    /// [`Repo::record_revision`].
    ///
    /// The fetch uses the remote's own configuration (URL, credentials, SSH
    /// keys) but only these two explicit refspecs, with `--no-tags`, no
    /// pruning and an empty `--refmap`, so tags and remote-tracking refs are
    /// never updated as a side effect. It is atomic: on failure (offline,
    /// unknown PR…) neither ref changes. Nothing is checked out.
    pub fn fetch_pr(&self, remote: &str, pr: u64, base_branch: &str) -> Result<Revision> {
        check_remote_name(remote)?;
        check_branch_name(base_branch)?;
        if !self.remotes()?.iter().any(|r| r == remote) {
            return Err(Error::UnknownRemote(remote.to_owned()));
        }
        let head_spec = format!("+refs/pull/{pr}/head:{}", refs::head(pr));
        let base_spec = format!("+refs/heads/{base_branch}:{}", refs::base(pr));
        let (output, _) = self.git.output(
            &self.git_dir,
            [
                "-c",
                "fetch.recurseSubmodules=false",
                "-c",
                "fetch.writeCommitGraph=false",
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-prune",
                "--no-prune-tags",
                "--refmap=",
                "--atomic",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                "--no-recurse-submodules",
                "--no-show-forced-updates",
                "--",
                remote,
                &head_spec,
                &base_spec,
            ],
            None,
        )?;
        if !output.status.success() {
            return Err(Error::Fetch {
                remote: remote.to_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        self.revision(pr)
    }

    /// The PR's revision as last fetched, from local refs only (offline).
    pub fn revision(&self, pr: u64) -> Result<Revision> {
        let head = self
            .resolve_commit(&refs::head(pr))?
            .ok_or_else(|| Error::NotFound(refs::head(pr)))?;
        let base = self
            .resolve_commit(&refs::base(pr))?
            .ok_or_else(|| Error::NotFound(refs::base(pr)))?;
        let merge_base = self.merge_base(&base, &head)?;
        Ok(Revision {
            head,
            base,
            merge_base,
        })
    }

    /// The best common ancestor of two commits (`git merge-base`).
    pub fn merge_base(&self, a: &Oid, b: &Oid) -> Result<Oid> {
        let (output, command) =
            self.git
                .output(&self.git_dir, ["merge-base", a.as_str(), b.as_str()], None)?;
        match output.status.code() {
            Some(0) => Oid::new(String::from_utf8_lossy(&output.stdout).trim()),
            Some(1) if output.stderr.is_empty() => Err(Error::NoMergeBase {
                a: a.to_string(),
                b: b.to_string(),
            }),
            _ => Err(crate::command::command_error(command, &output)),
        }
    }

    /// The commit a ref (or any revision expression) points at, if it exists.
    pub fn resolve_commit(&self, rev: &str) -> Result<Option<Oid>> {
        let (output, command) = self.git.output(
            &self.git_dir,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ],
            None,
        )?;
        match output.status.code() {
            Some(0) => Ok(Some(Oid::new(
                String::from_utf8_lossy(&output.stdout).trim(),
            )?)),
            Some(1) => Ok(None),
            _ => Err(crate::command::command_error(command, &output)),
        }
    }

    /// Whether the commit is present in the local object store.
    pub fn has_commit(&self, oid: &Oid) -> Result<bool> {
        Ok(self.resolve_commit(oid.as_str())?.is_some())
    }

    /// The commit a local branch (`refs/heads/<name>`) points at, if the clone has that branch.
    /// Branches are shared by every worktree of the clone.
    pub fn local_branch(&self, name: &str) -> Result<Option<Oid>> {
        check_branch_name(name)?;
        self.resolve_commit(&format!("refs/heads/{name}"))
    }

    /// The commits the clone's remote-tracking branches named `name` point at
    /// (`refs/remotes/<remote>/<name>`, one per remote that has one), as the last fetch or push
    /// left them.
    pub fn remote_branches(&self, name: &str) -> Result<Vec<Oid>> {
        check_branch_name(name)?;
        // A branch name holds no glob characters, so the pattern matches that name only; `*`
        // stands for one path component (the remote).
        self.git_text(&[
            "for-each-ref",
            "--format=%(objectname)",
            &format!("refs/remotes/*/{name}"),
        ])?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(Oid::new)
        .collect()
    }

    /// Whether `ancestor` is reachable from `descendant` (a commit is its own ancestor).
    pub fn is_ancestor(&self, ancestor: &Oid, descendant: &Oid) -> Result<bool> {
        let (output, command) = self.git.output(
            &self.git_dir,
            [
                "merge-base",
                "--is-ancestor",
                ancestor.as_str(),
                descendant.as_str(),
            ],
            None,
        )?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) if output.stderr.is_empty() => Ok(false),
            _ => Err(crate::command::command_error(command, &output)),
        }
    }

    /// Create `refs/reviewer/pr/<N>/rev/<number>` at the revision's head.
    /// Numbering is the caller's job. Revision refs are immutable: recording
    /// the same head again is a no-op, a different head is an error.
    pub fn record_revision(&self, pr: u64, number: u32, revision: &Revision) -> Result<()> {
        let name = refs::revision(pr, number);
        match self.resolve_commit(&name)? {
            Some(existing) if existing == revision.head => Ok(()),
            Some(existing) => Err(Error::RevisionExists {
                name,
                existing: existing.to_string(),
            }),
            None => {
                // The empty old value makes the update fail if the ref appeared meanwhile.
                self.git_bytes(&["update-ref", &name, revision.head.as_str(), ""])?;
                Ok(())
            }
        }
    }

    /// The recorded revision refs of a PR as `(number, head)`, by number.
    pub fn revision_refs(&self, pr: u64) -> Result<Vec<(u32, Oid)>> {
        let prefix = format!("{}rev/", refs::prefix(pr));
        let mut revisions = Vec::new();
        for (name, oid) in self.pr_refs(pr)? {
            if let Some(number) = name.strip_prefix(&prefix).and_then(|n| n.parse().ok()) {
                revisions.push((number, oid));
            }
        }
        revisions.sort();
        Ok(revisions)
    }

    /// Every ref of a PR under `refs/reviewer/pr/<N>/`, as `(name, oid)`.
    pub fn pr_refs(&self, pr: u64) -> Result<Vec<(String, Oid)>> {
        let prefix = refs::prefix(pr);
        let listing = self.git_text(&[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            prefix.trim_end_matches('/'),
        ])?;
        listing
            .lines()
            .filter(|l| !l.is_empty())
            .map(|line| {
                let (name, oid) = line
                    .rsplit_once(' ')
                    .ok_or_else(|| Error::Parse(format!("for-each-ref line {line:?}")))?;
                Ok((name.to_owned(), Oid::new(oid)?))
            })
            .filter(|r| {
                r.as_ref()
                    .map_or(true, |(name, _)| name.starts_with(&prefix))
            })
            .collect()
    }

    /// What Reviewer keeps in this clone: its refs under `refs/reviewer/` and the disk size of
    /// the objects only they reach (not the clone's own branches, tags, remotes or worktree
    /// HEADs). Unfollowing deletes the refs; their objects then wait for git's own cleanup.
    pub fn reviewer_storage(&self) -> Result<ReviewerStorage> {
        let refs = self
            .git_text(&["for-each-ref", "--format=%(refname)", "refs/reviewer/"])?
            .lines()
            .filter(|line| !line.is_empty())
            .count();
        if refs == 0 {
            return Ok(ReviewerStorage { refs: 0, bytes: 0 });
        }
        let usage = self.git_text(&[
            "rev-list",
            "--objects",
            "--disk-usage",
            "--glob=refs/reviewer/*",
            "--not",
            "--exclude=refs/reviewer/*",
            "--all",
        ])?;
        let bytes = usage
            .trim()
            .parse()
            .map_err(|_| Error::Parse(format!("rev-list --disk-usage printed {usage:?}")))?;
        Ok(ReviewerStorage { refs, bytes })
    }

    /// Delete every ref of a PR (head, base and all revisions) in one
    /// transaction. Returns how many refs were deleted.
    pub fn delete_pr_refs(&self, pr: u64) -> Result<usize> {
        let refs = self.pr_refs(pr)?;
        if refs.is_empty() {
            return Ok(0);
        }
        let mut input = String::new();
        for (name, oid) in &refs {
            input.push_str(&format!("delete {name} {oid}\n"));
        }
        self.git.run(
            &self.git_dir,
            ["update-ref", "--stdin"],
            Some(input.as_bytes()),
        )?;
        Ok(refs.len())
    }
}

/// Reject remote names that could be mistaken for options or URLs.
fn check_remote_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(['/', ':', '\\', ' '])
        && name.chars().all(|c| !c.is_control());
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid {
            what: "remote name",
            value: name.to_owned(),
        })
    }
}

/// `git check-ref-format --branch` rules, checked in-process.
pub(crate) fn check_branch_name(name: &str) -> Result<()> {
    let invalid = || Error::Invalid {
        what: "branch name",
        value: name.to_owned(),
    };
    if name.is_empty()
        || name == "@"
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name.chars().any(|c| {
            c.is_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '\u{7f}')
        })
    {
        return Err(invalid());
    }
    if name
        .split('/')
        .any(|part| part.starts_with('.') || part.ends_with(".lock"))
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_can_be_shared_across_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Repo>();
    }

    #[test]
    fn branch_names_follow_git_rules() {
        for good in ["main", "feature/x-1", "release-2.0", "user/FEAT-1707"] {
            assert!(check_branch_name(good).is_ok(), "{good}");
        }
        for bad in [
            "", "-x", "a..b", "a b", "a:b", "x.lock", "a/.b", "a/", "@", "a@{1}", "x*",
        ] {
            assert!(check_branch_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn remote_names_cannot_be_options_or_urls() {
        assert!(check_remote_name("origin").is_ok());
        assert!(check_remote_name("upstream-2").is_ok());
        for bad in ["", "--upload-pack=x", "git@host:x", "/tmp/repo", "a b"] {
            assert!(check_remote_name(bad).is_err(), "{bad}");
        }
    }
}
