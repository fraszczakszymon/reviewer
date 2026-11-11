//! Resolving a chosen folder to a repository using only the local clone (the `git` CLI).
//!
//! Read-only: nothing here writes to the clone (no `git remote set-head`, no fetch).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use super::remote_url::{GitHubRepo, parse_github_remote};
use crate::error::{CoreError, Result};
use crate::tools::ToolEnv;

/// Remotes tried first, in order, when a clone has several GitHub remotes. In fork setups
/// `upstream` is the repository PRs are opened against.
const PREFERRED_REMOTES: &[&str] = &["upstream", "origin"];

/// Used when the remote has no `HEAD` and neither `main` nor `master` exists. GitHub's answer
/// (R2) replaces it once the GitHub client is wired in.
const FALLBACK_DEFAULT_BRANCH: &str = "main";

#[derive(Debug, Clone)]
pub(crate) struct LocalRepository {
    /// Canonical top-level folder of the worktree that was picked.
    pub folder: String,
    /// Canonical common git directory, shared by every worktree of the clone.
    pub common_git_dir: String,
    pub remote_name: String,
    pub remote_url: String,
    pub github: GitHubRepo,
    pub default_branch: String,
}

pub(crate) fn resolve(tools: &ToolEnv, folder: &Path) -> Result<LocalRepository> {
    let folder = folder
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| CoreError::FolderNotFound {
            path: folder.display().to_string(),
        })?;
    let git = Git::new(tools, &folder)?;

    let common_git_dir = match git.run(&["rev-parse", "--git-common-dir"]) {
        Ok(out) => canonical(&folder.join(out.path()), &git)?,
        Err(CoreError::Git { stderr, .. }) if stderr.contains("not a git repository") => {
            return Err(CoreError::NotAGitRepository {
                path: folder.display().to_string(),
            });
        }
        Err(other) => return Err(other),
    };
    // Bare repositories (and folders inside the git dir) have no top level; keep the folder.
    let top_level = match git.run(&["rev-parse", "--show-toplevel"]) {
        Ok(out) if !out.text().is_empty() => canonical(&out.path(), &git)?,
        _ => folder.clone(),
    };

    let remotes = remotes(&git)?;
    let (remote_name, remote_url, github) =
        choose_github_remote(&remotes).ok_or_else(|| CoreError::NoGitHubRemote {
            path: top_level.display().to_string(),
            remotes: remotes
                .iter()
                .map(|(name, url)| format!("{name} {url}"))
                .collect(),
        })?;
    let default_branch = default_branch(&git, &remote_name);

    Ok(LocalRepository {
        folder: utf8(top_level)?,
        common_git_dir: utf8(common_git_dir)?,
        remote_name,
        remote_url,
        github,
        default_branch,
    })
}

fn remotes(git: &Git) -> Result<Vec<(String, String)>> {
    let names = git.run(&["remote"])?.text();
    names
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            // `get-url` applies `url.<base>.insteadOf` rewrites, unlike reading the config.
            let url = git.run(&["remote", "get-url", name])?.text();
            Ok((name.to_string(), url))
        })
        .collect()
}

fn choose_github_remote(remotes: &[(String, String)]) -> Option<(String, String, GitHubRepo)> {
    let github: Vec<_> = remotes
        .iter()
        .filter_map(|(name, url)| Some((name, url, parse_github_remote(url)?)))
        .collect();
    let preferred = PREFERRED_REMOTES
        .iter()
        .find_map(|wanted| github.iter().find(|(name, _, _)| name == wanted));
    preferred
        .or_else(|| github.first())
        .map(|(name, url, repo)| (name.to_string(), url.to_string(), repo.clone()))
}

/// The branch `refs/remotes/<remote>/HEAD` points at; otherwise `main` or `master` if the remote
/// has it; otherwise [`FALLBACK_DEFAULT_BRANCH`].
fn default_branch(git: &Git, remote: &str) -> String {
    let remote_prefix = format!("refs/remotes/{remote}/");
    let head_ref = format!("{remote_prefix}HEAD");
    if let Ok(out) = git.run(&["symbolic-ref", "--quiet", &head_ref])
        && let Some(branch) = out.text().strip_prefix(&remote_prefix)
        && !branch.is_empty()
    {
        return branch.to_string();
    }
    ["main", "master"]
        .into_iter()
        .find(|branch| {
            let candidate = format!("{remote_prefix}{branch}");
            git.run(&["rev-parse", "--verify", "--quiet", &candidate])
                .is_ok()
        })
        .unwrap_or(FALLBACK_DEFAULT_BRANCH)
        .to_string()
}

fn canonical(path: &Path, git: &Git) -> Result<PathBuf> {
    path.canonicalize().map_err(|error| CoreError::Git {
        command: format!("resolving {} for {}", path.display(), git.dir.display()),
        stderr: error.to_string(),
    })
}

fn utf8(path: PathBuf) -> Result<String> {
    path.into_os_string()
        .into_string()
        .map_err(|path| CoreError::NonUtf8Path {
            path: PathBuf::from(path).display().to_string(),
        })
}

/// Runs `git` in one folder with the injected environment.
struct Git<'a> {
    program: PathBuf,
    tools: &'a ToolEnv,
    dir: &'a Path,
}

impl<'a> Git<'a> {
    fn new(tools: &'a ToolEnv, dir: &'a Path) -> Result<Self> {
        let program = tools.which("git").ok_or(CoreError::GitNotFound)?;
        Ok(Self {
            program,
            tools,
            dir,
        })
    }

    /// Runs git and returns its output if it exits successfully.
    fn run(&self, args: &[&str]) -> Result<GitOutput> {
        let output: Output = self
            .tools
            .command(&self.program)
            .current_dir(self.dir)
            .args(args)
            // Stable, untranslated messages: some failures are recognised by their text.
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .output()
            .map_err(|source| CoreError::Spawn {
                program: "git".into(),
                source,
            })?;
        if output.status.success() {
            Ok(GitOutput(output.stdout))
        } else {
            Err(CoreError::Git {
                command: format!("git {}", args.join(" ")),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            })
        }
    }
}

struct GitOutput(Vec<u8>);

impl GitOutput {
    fn trimmed(&self) -> &[u8] {
        let end = self
            .0
            .iter()
            .rposition(|b| !matches!(b, b'\n' | b'\r'))
            .map_or(0, |i| i + 1);
        &self.0[..end]
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(self.trimmed()).into_owned()
    }

    /// Output as a path, byte for byte.
    fn path(&self) -> PathBuf {
        PathBuf::from(OsString::from_vec(self.trimmed().to_vec()))
    }
}
