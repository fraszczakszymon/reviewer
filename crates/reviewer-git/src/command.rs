use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Environment variables that would redirect git to another repository,
/// inject configuration or change diff output. They are removed before every
/// spawn so a stray value inherited by the app (for example when launched from
/// a git hook) cannot leak into its git runs.
const SCRUBBED_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_SUPER_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_QUARANTINE_PATH",
    "GIT_REPLACE_REF_BASE",
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ATTR_SOURCE",
    "GIT_EXTERNAL_DIFF",
    "GIT_DIFF_OPTS",
    "GIT_DIFF_PATH_COUNTER",
    "GIT_DIFF_PATH_TOTAL",
    "GIT_PAGER",
    "PAGER",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
    "GIT_REFLOG_ACTION",
];

/// How to spawn the `git` CLI.
///
/// By default `git` is looked up on the inherited `PATH`. The app injects the
/// user's interactive-shell PATH with [`Git::with_path`] so Finder launches
/// find the same `git` as the terminal. Tests inject an isolated environment
/// with [`Git::with_envs`].
#[derive(Clone, Debug, Default)]
pub struct Git {
    path: Option<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl Git {
    /// Spawn `git` from the inherited environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Use this `PATH` to find `git` (and for everything git spawns).
    pub fn with_path(mut self, path: impl Into<OsString>) -> Self {
        self.path = Some(path.into());
        self
    }

    /// Set an extra environment variable on every git run.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Set extra environment variables on every git run.
    pub fn with_envs<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        self.env
            .extend(vars.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// The version of the `git` this spawner runs. This crate needs at least
    /// [`MIN_GIT_VERSION`]; newer features are used when the git has them (`Git::has`).
    pub fn version(&self) -> Result<GitVersion> {
        let text = self.run_text(Path::new("/"), ["version"])?;
        GitVersion::parse(&text).ok_or_else(|| Error::Parse(format!("git version {text:?}")))
    }

    /// A `git -C <dir>` command with the scrubbed, injected environment.
    pub(crate) fn command(&self, dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        for key in SCRUBBED_ENV {
            cmd.env_remove(key);
        }
        if let Some(path) = &self.path {
            cmd.env("PATH", path);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            // System-wide attributes would make diffs differ from GitHub.
            .env("GIT_ATTR_NOSYSTEM", "1")
            // Read-only background work must never take optional locks.
            .env("GIT_OPTIONAL_LOCKS", "0")
            // Diffs must reflect real objects, not local replacements.
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            // Untranslated messages and diff markers.
            .env("LC_ALL", "C");
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        cmd.arg("-C").arg(dir).arg("--no-pager");
        cmd
    }

    /// Run git and return its raw output, whatever the exit status.
    pub(crate) fn output<I, S>(
        &self,
        dir: &Path,
        args: I,
        stdin: Option<&[u8]>,
    ) -> Result<(Output, String)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut cmd = self.command(dir);
        let mut display = Vec::new();
        for arg in args {
            display.push(arg.as_ref().to_string_lossy().into_owned());
            cmd.arg(arg);
        }
        let display = subcommand(&display);
        cmd.stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(Error::Spawn)?;
        let output = match (stdin, child.stdin.take()) {
            (Some(input), Some(mut pipe)) => {
                let input = input.to_vec();
                // A writer thread, so a large input cannot deadlock against stdout.
                let writer = std::thread::spawn(move || pipe.write_all(&input));
                let output = child.wait_with_output().map_err(Error::Spawn)?;
                // A write error (e.g. git exiting early) surfaces via the exit status.
                let _ = writer.join();
                output
            }
            _ => child.wait_with_output().map_err(Error::Spawn)?,
        };
        Ok((output, display))
    }

    /// Run git and return stdout, or [`Error::Command`] on a non-zero exit.
    pub(crate) fn run<I, S>(&self, dir: &Path, args: I, stdin: Option<&[u8]>) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let (output, command) = self.output(dir, args, stdin)?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(command_error(command, &output))
        }
    }

    /// [`Git::run`], decoding stdout as UTF-8 (lossy) without the trailing newline.
    pub(crate) fn run_text<I, S>(&self, dir: &Path, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let out = self.run(dir, args, None)?;
        let mut text = String::from_utf8_lossy(&out).into_owned();
        if text.ends_with('\n') {
            text.pop();
        }
        Ok(text)
    }
}

/// A `git` release, e.g. `2.54.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

/// The oldest git this crate supports: `worktree list -z` (2.36). Apple's git, 2.39 on macOS 14
/// and 15, is newer than that.
pub const MIN_GIT_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 36,
    patch: 0,
};

/// `git --attr-source=<tree>`: a diff reads attributes from the commit, not the checkout.
pub(crate) const ATTR_SOURCE: GitVersion = GitVersion {
    major: 2,
    minor: 42,
    patch: 0,
};

/// `git check-attr --source <tree>`: attributes read from a commit.
pub(crate) const CHECK_ATTR_SOURCE: GitVersion = GitVersion {
    major: 2,
    minor: 40,
    patch: 0,
};

/// Versions already read, per `PATH` the git is found on (`None`: the inherited one), so
/// `git version` runs once per git rather than once per command.
static VERSIONS: OnceLock<Mutex<HashMap<Option<OsString>, Option<GitVersion>>>> = OnceLock::new();

impl Git {
    /// This git's version, read once per `PATH`; `None` when it can't be read.
    pub fn known_version(&self) -> Option<GitVersion> {
        let cache = VERSIONS.get_or_init(Default::default);
        let lock = || {
            cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        if let Some(version) = lock().get(&self.path) {
            return *version;
        }
        let version = self.version().ok();
        lock().insert(self.path.clone(), version);
        version
    }

    /// Whether this git is `version` or newer. A version that can't be read counts as new: the
    /// command then says itself what's wrong.
    pub(crate) fn has(&self, version: GitVersion) -> bool {
        self.known_version().is_none_or(|have| have >= version)
    }
}

impl GitVersion {
    /// Parse `git version 2.54.0 (Apple Git-157)` and similar.
    pub fn parse(text: &str) -> Option<Self> {
        let number = text
            .trim()
            .strip_prefix("git version ")?
            .split_whitespace()
            .next()?;
        let mut parts = number.split('.').map(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<u32>()
        });
        Some(GitVersion {
            major: parts.next()?.ok()?,
            minor: parts.next()?.ok()?,
            patch: parts.next().and_then(Result::ok).unwrap_or(0),
        })
    }

    pub fn is_supported(&self) -> bool {
        *self >= MIN_GIT_VERSION
    }
}

/// The git subcommand in an argument list, for error messages.
fn subcommand(args: &[String]) -> String {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-c" {
            iter.next();
        } else if !arg.starts_with('-') {
            return arg.clone();
        }
    }
    args.join(" ")
}

pub(crate) fn command_error(command: String, output: &Output) -> Error {
    Error::Command {
        command,
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        let apple = GitVersion::parse("git version 2.54.0 (Apple Git-157)\n").unwrap();
        assert_eq!((apple.major, apple.minor, apple.patch), (2, 54, 0));
        assert!(apple.is_supported());
        // Apple's git on macOS 14 and 15 works (with attributes from the checkout)…
        let apple_old = GitVersion::parse("git version 2.39.5 (Apple Git-154)").unwrap();
        assert!(apple_old.is_supported());
        // …a git without `worktree list -z` doesn't.
        let old = GitVersion::parse("git version 2.35.1").unwrap();
        assert!(!old.is_supported());
        assert_eq!(
            GitVersion::parse("git version 2.45.windows.1").map(|v| v.minor),
            Some(45)
        );
        assert!(GitVersion::parse("nonsense").is_none());
    }

    #[test]
    fn names_the_subcommand_in_errors() {
        let args: Vec<String> = ["-c", "a=b", "--no-pager", "diff", "--raw"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(subcommand(&args), "diff");
    }
}
