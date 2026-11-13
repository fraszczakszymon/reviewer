//! Review scenarios on real git: a `reviewer-testkit` fixture (a bare origin serving
//! `refs/pull/N/head`, and the user's clone) that looks like a GitHub repository to Reviewer, and
//! a `FakeGitHub` seeded with the fixture's real PR numbers and object ids.
//!
//! The clone's `origin` is `git@github.com:acme/widgets.git`, as a real clone's would be. The
//! clone's own config routes ssh through a stand-in (`core.sshCommand`) that serves the fixture
//! origin, so every fetch — Reviewer's, and the user's own `git fetch` — stays on this machine.
//! [`Scenario::set_offline`] makes both GitHub and the stand-in fail the way they do offline.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use reviewer_core::{Core, CoreConfig, Repository, RepositoryId, SharedLlm, ToolEnv};
use reviewer_github::fake::{FakeGitHub, NewPullRequest};
use reviewer_github::{PrRef, RepoRef};
use reviewer_testkit::Fixture;
use tempfile::TempDir;

pub const OWNER: &str = "acme";
pub const NAME: &str = "widgets";
pub const GITHUB_URL: &str = "git@github.com:acme/widgets.git";
/// The owner of the fork that fork PRs come from.
pub const FORK_OWNER: &str = "outside-contributor";

pub struct Scenario {
    pub fx: Fixture,
    pub github: FakeGitHub,
    pub repo: RepoRef,
    data: TempDir,
    offline_flag: PathBuf,
}

impl Scenario {
    /// A fixture whose `main` has one commit, known to GitHub as `acme/widgets`.
    pub fn new() -> Self {
        let fx = Fixture::new();
        let offline_flag = fx.root().join("offline");
        let ssh = fx.root().join("fake-ssh");
        std::fs::write(
            &ssh,
            format!(
                r#"#!/bin/sh
# Stands in for ssh: serves the fixture origin for github.com, or fails as ssh does offline.
if [ -e '{offline}' ]; then
  echo "ssh: Could not resolve hostname github.com: nodename nor servname provided, or not known" >&2
  exit 255
fi
for last; do :; done
case "$last" in
  git-upload-pack*) exec git upload-pack '{origin}' ;;
  *) echo "fake ssh: unexpected command: $last" >&2; exit 1 ;;
esac
"#,
                offline = offline_flag.display(),
                origin = fx.origin().display(),
            ),
        )
        .expect("write fake ssh");
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755))
            .expect("make fake ssh executable");
        let ssh = ssh.to_string_lossy().into_owned();
        fx.clone_git(&["config", "core.sshCommand", &ssh]);
        fx.clone_git(&["config", "ssh.variant", "ssh"]);
        fx.clone_git(&["remote", "set-url", "origin", GITHUB_URL]);

        let github = FakeGitHub::new(super::VIEWER);
        let repo = RepoRef::new(OWNER, NAME);
        github.add_repository(&repo, "main");
        Self {
            fx,
            github,
            repo,
            data: tempfile::tempdir().expect("create app data dir"),
            offline_flag,
        }
    }

    /// The environment Reviewer's `git` runs with: the fixture's isolated user config.
    pub fn tools(&self) -> ToolEnv {
        self.fx
            .git_env()
            .into_iter()
            .fold(ToolEnv::inherited(), |tools, (key, value)| {
                tools.var(key, value)
            })
    }

    /// Opens the core as the app does on launch (again, for a "restart"). Writes to the fake
    /// GitHub are recorded in that core's audit log, as the app's `gh` client's are.
    pub fn open_core(&self) -> Core {
        let config = CoreConfig::new(self.data.path())
            .tools(self.tools())
            .github(Arc::new(self.github.clone()));
        let core = Core::open(config).expect("open core");
        self.github.set_write_observer(core.audit_observer());
        core
    }

    /// Opens the core as [`Scenario::open_core`] does, with `customize` adding to its config
    /// (e.g. a stub attachment fetcher).
    pub fn open_core_with(&self, customize: impl FnOnce(CoreConfig) -> CoreConfig) -> Core {
        let config = CoreConfig::new(self.data.path())
            .tools(self.tools())
            .github(Arc::new(self.github.clone()));
        let core = Core::open(customize(config)).expect("open core");
        self.github.set_write_observer(core.audit_observer());
        core
    }

    /// Opens the core with an LLM provider, as the app does once an Anthropic key is set. Tests
    /// pass a `FakeProvider`: they never reach the real API.
    pub fn open_core_with_llm(&self, llm: SharedLlm) -> Core {
        let config = CoreConfig::new(self.data.path())
            .tools(self.tools())
            .github(Arc::new(self.github.clone()))
            .llm(llm);
        let core = Core::open(config).expect("open core");
        self.github.set_write_observer(core.audit_observer());
        core
    }

    /// A core with the clone registered.
    pub fn core_with_repository(&self) -> (Core, RepositoryId) {
        let core = self.open_core();
        let id = self.register(&core).id;
        (core, id)
    }

    pub fn register(&self, core: &Core) -> Repository {
        let registration = core
            .register_repository(self.fx.clone_dir())
            .expect("register the clone");
        assert_eq!(registration.github_warning, None);
        registration.repository
    }

    /// Publishes fixture PR `number` on the fake GitHub with its real base branch, head and base
    /// object ids; `customize` sets title, author, draft…
    pub fn publish_with(
        &self,
        number: u64,
        customize: impl FnOnce(NewPullRequest) -> NewPullRequest,
    ) -> PrRef {
        let pr = self.fx.pr(number);
        let head_branch = pr
            .head_branch
            .clone()
            .unwrap_or_else(|| format!("patch-{number}"));
        let mut new = NewPullRequest::new(number, &pr.base_branch, &head_branch)
            .head_oid(&self.fx.pr_head(number))
            .base_oid(&self.fx.pr_base_tip(number));
        if pr.head_branch.is_none() {
            new = new.from_fork(FORK_OWNER);
        }
        self.github.add_pull_request(&self.repo, customize(new))
    }

    pub fn publish(&self, number: u64) -> PrRef {
        self.publish_with(number, |pr| pr)
    }

    /// Takes GitHub and the clone's remote offline (or back online).
    pub fn set_offline(&self, offline: bool) {
        self.github.set_offline(offline);
        if offline {
            std::fs::write(&self.offline_flag, "").expect("write offline flag");
        } else {
            let _ = std::fs::remove_file(&self.offline_flag);
        }
    }

    /// Takes only the clone's remote offline: GitHub still answers.
    pub fn set_remote_offline(&self, offline: bool) {
        if offline {
            std::fs::write(&self.offline_flag, "").expect("write offline flag");
        } else {
            let _ = std::fs::remove_file(&self.offline_flag);
        }
    }

    /// Every ref under `refs/reviewer/` in the clone, as `name oid`.
    pub fn reviewer_refs(&self) -> Vec<String> {
        self.fx
            .clone_git(&[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/reviewer",
            ])
            .lines()
            .map(str::to_owned)
            .collect()
    }
}
