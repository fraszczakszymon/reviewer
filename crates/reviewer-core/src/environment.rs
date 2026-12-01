//! What the app runs on: the external tools it needs and where it keeps its data.
//!
//! Integration point (catalog operation R1): the GitHub status — `gh` missing, not logged in, or
//! logged in as `<login>` — joins this as a startup check once the GitHub client is wired in.

use serde::Serialize;

use crate::Core;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub git: ToolStatus,
    pub gh: ToolStatus,
    /// The PATH tools are resolved on (the user's shell PATH in the app).
    pub search_path: String,
    pub database_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub name: String,
    /// Absolute path of the executable, or `None` when it isn't installed.
    pub path: Option<String>,
    /// How to fix it, when it's missing.
    pub missing_hint: Option<String>,
    /// Its version (git only), e.g. `2.39.5`.
    pub version: Option<String>,
    /// What's wrong when it's installed but too old (git older than 2.36), and how to fix it.
    pub outdated_hint: Option<String>,
}

impl Core {
    pub fn environment(&self) -> Environment {
        Environment {
            git: self.tool_status(
                "git",
                "Install git with `xcode-select --install` or `brew install git`, then restart Reviewer.",
            ),
            gh: self.tool_status(
                "gh",
                "Reviewer talks to GitHub through the GitHub CLI. Install it with `brew install gh`, run `gh auth login`, then restart Reviewer. Or use a personal access token instead (Settings › GitHub access).",
            ),
            search_path: self
                .tools
                .search_path()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            database_path: self.database_path().display().to_string(),
        }
    }

    fn tool_status(&self, name: &str, hint: &str) -> ToolStatus {
        let path = self
            .tools
            .which(name)
            .map(|path| path.display().to_string());
        // git's version: Reviewer needs 2.36 or later (`reviewer_git::MIN_GIT_VERSION`).
        let version = (name == "git" && path.is_some())
            .then(|| self.tools.git().known_version())
            .flatten();
        let outdated_hint = version.filter(|v| !v.is_supported()).map(|v| {
            let min = reviewer_git::MIN_GIT_VERSION;
            format!(
                "git {}.{}.{} is too old: Reviewer needs {}.{} or later. Install a newer one with `brew install git`, then restart Reviewer.",
                v.major, v.minor, v.patch, min.major, min.minor
            )
        });
        ToolStatus {
            name: name.to_string(),
            missing_hint: path.is_none().then(|| hint.to_string()),
            version: version.map(|v| format!("{}.{}.{}", v.major, v.minor, v.patch)),
            outdated_hint,
            path,
        }
    }
}
