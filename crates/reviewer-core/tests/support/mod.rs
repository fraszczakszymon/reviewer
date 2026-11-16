//! Test helpers for driving the core service API.
//!
//! - [`scenario`]: anything that fetches PRs. Built on `reviewer-testkit` fixtures (a real
//!   origin serving `refs/pull/N/head`) and a `FakeGitHub` seeded with their real object ids.
//! - [`review`]: review sessions across PRs and revisions, naming change blocks by their text.
//! - [`Sandbox`] (below): temp folders and bare-bones clones with arbitrary remotes, for the
//!   registry tests, which never fetch and need remote setups a fixture doesn't have.
//!
//! Every git process runs hermetically: no global or system config, and no repository discovery
//! above the sandbox root.

#![allow(dead_code)]

pub mod review;
pub mod scenario;

/// Noon on 2026-01-01, the day everything the fake GitHub timestamps happens on (its clock starts
/// at midnight and moves a minute per event). Syncs that should see a merge or close as recent run
/// at this time: a day after it, the sync unfollows the PR.
pub fn fake_github_day() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600 + 12 * 3_600)
}

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use reviewer_core::{Core, CoreConfig, ToolEnv};
use reviewer_github::fake::FakeGitHub;
use tempfile::TempDir;

/// The login the fake GitHub reports for the viewer.
pub const VIEWER: &str = "reviewer-tester";

pub struct Sandbox {
    _dir: TempDir,
    root: PathBuf,
    /// The GitHub every core opened on this sandbox talks to. It knows no repositories until a
    /// test adds them, so registration falls back to local data with a warning.
    pub github: FakeGitHub,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        // Canonical, because the core reports canonical paths (`/var` → `/private/var` on macOS).
        let root = dir.path().canonicalize().expect("canonicalize temp dir");
        Self {
            _dir: dir,
            root,
            github: FakeGitHub::new(VIEWER),
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Where the app keeps its database in these tests.
    pub fn data_dir(&self) -> PathBuf {
        self.path("app-data")
    }

    /// The environment the core spawns `git` with: the inherited PATH, made hermetic.
    pub fn tools(&self) -> ToolEnv {
        ToolEnv::inherited()
            .var("GIT_CONFIG_GLOBAL", "/dev/null")
            .var("GIT_CONFIG_NOSYSTEM", "1")
            .var("GIT_CEILING_DIRECTORIES", &self.root)
    }

    /// Opens the core on this sandbox's data directory, as the app does on launch, talking to the
    /// sandbox's fake GitHub (tests never reach the real one).
    pub fn open_core(&self) -> Core {
        let config = CoreConfig::new(self.data_dir())
            .tools(self.tools())
            .github(Arc::new(self.github.clone()));
        Core::open(config).expect("open core")
    }

    /// An empty folder that isn't a git repository.
    pub fn folder(&self, relative: &str) -> PathBuf {
        let dir = self.path(relative);
        std::fs::create_dir_all(&dir).expect("create folder");
        dir
    }

    /// A clone with one commit on `main` and the given remotes (`(name, url)`).
    pub fn clone_with_remotes(&self, name: &str, remotes: &[(&str, &str)]) -> PathBuf {
        let dir = self.folder(name);
        git(&dir, &["init", "--quiet", "--initial-branch=main"]);
        git(
            &dir,
            &["commit", "--quiet", "--allow-empty", "-m", "Initial commit"],
        );
        for (remote, url) in remotes {
            git(&dir, &["remote", "add", remote, url]);
        }
        dir
    }

    /// A clone whose `origin` is `url`.
    pub fn clone_of(&self, name: &str, url: &str) -> PathBuf {
        self.clone_with_remotes(name, &[("origin", url)])
    }

    /// Adds a linked worktree of `clone` on a new branch, next to it in the sandbox.
    pub fn add_worktree(&self, clone: &Path, name: &str) -> PathBuf {
        let dir = self.path(name);
        git(
            clone,
            &["worktree", "add", "--quiet", "-b", name, path_str(&dir)],
        );
        dir
    }
}

/// Creates `refs/remotes/<remote>/<branch>` at `HEAD`, as a fetch would.
pub fn add_remote_branch(clone: &Path, remote: &str, branch: &str) {
    git(
        clone,
        &[
            "update-ref",
            &format!("refs/remotes/{remote}/{branch}"),
            "HEAD",
        ],
    );
}

/// Points `refs/remotes/<remote>/HEAD` at `branch`, as `git clone` does.
pub fn set_remote_head(clone: &Path, remote: &str, branch: &str) {
    add_remote_branch(clone, remote, branch);
    git(
        clone,
        &[
            "symbolic-ref",
            &format!("refs/remotes/{remote}/HEAD"),
            &format!("refs/remotes/{remote}/{branch}"),
        ],
    );
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Reviewer Tests")
        .env("GIT_AUTHOR_EMAIL", "tests@example.invalid")
        .env("GIT_COMMITTER_NAME", "Reviewer Tests")
        .env("GIT_COMMITTER_EMAIL", "tests@example.invalid")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 test path")
}
