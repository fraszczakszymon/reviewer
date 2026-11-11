//! GitHub status (R1) and repository details (R2).
//!
//! Reviewer works offline first: registering a repository never depends on GitHub. Details that
//! only GitHub knows (node id, your permission, the authoritative default branch) are filled in
//! when GitHub is reachable, at registration or later through
//! [`Core::refresh_repository_details`].

use reviewer_github::{Error as GitHubError, RepoRef};
use serde::Serialize;

use crate::Core;
use crate::access::AccessMode;
use crate::error::{CoreError, Result};
use crate::registry::Repository;

/// Whether the app can talk to GitHub, and as whom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum GitHubStatus {
    /// `gh` works and is logged in.
    SignedIn { login: String },
    /// `gh` isn't installed (or isn't on the shell PATH).
    GhMissing { message: String },
    /// `gh` is installed but not logged in to github.com.
    NotAuthenticated { message: String },
    /// GitHub can't be reached; everything already on this machine still works.
    Offline { message: String },
    /// Anything else, as a message for the user.
    Error { message: String },
}

impl Core {
    /// Asks GitHub who the `gh` login is (catalog operation R1), and remembers it for the PR
    /// list's "Mine".
    pub fn github_status(&self) -> GitHubStatus {
        match self.github.viewer() {
            Ok(viewer) => {
                // Only the "Mine" split depends on it; a storage hiccup isn't worth failing for.
                let _ = self.remember_viewer_login(&viewer.login);
                GitHubStatus::SignedIn {
                    login: viewer.login,
                }
            }
            Err(error) => status_from_error(&error, self.github_access().mode),
        }
    }

    /// Fills in GitHub details for every repository that doesn't have them yet (for example, one
    /// registered while offline). Returns the repositories that were updated. Failures are left
    /// for the next attempt; this never fails because GitHub is unreachable.
    pub fn refresh_repository_details(&self) -> Result<Vec<Repository>> {
        let pending: Vec<Repository> = self
            .list_repositories()?
            .into_iter()
            .filter(|repository| repository.github_node_id.is_none())
            .collect();
        let mut updated = Vec::new();
        for repository in pending {
            if self.resolve_on_github(&repository).is_ok() {
                updated.push(self.repository(repository.id)?);
            }
        }
        Ok(updated)
    }

    /// R2 for one repository: stores its node id, your permission and GitHub's default branch.
    /// On failure, returns a message explaining what happened, for the user.
    pub(crate) fn resolve_on_github(
        &self,
        repository: &Repository,
    ) -> std::result::Result<(), String> {
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let info = self
            .github
            .repository(&repo)
            .map_err(|error| registration_warning(&repository.full_name, &error))?;
        let details = GitHubDetails {
            node_id: info.id,
            viewer_permission: info
                .viewer_permission
                .map(|permission| format!("{permission:?}").to_uppercase()),
            default_branch: info.default_branch,
        };
        self.store
            .with(|conn| crate::registry::store_github_details(conn, repository.id, &details))
            .map_err(|error| error.to_string())
    }
}

/// What R2 tells us about a repository.
pub(crate) struct GitHubDetails {
    pub node_id: String,
    pub viewer_permission: Option<String>,
    /// `None` for an empty repository; the local guess is kept then.
    pub default_branch: Option<String>,
}

fn status_from_error(error: &GitHubError, mode: AccessMode) -> GitHubStatus {
    match error {
        GitHubError::NotAuthenticated { .. } if mode == AccessMode::Pat => {
            GitHubStatus::NotAuthenticated {
                message: "GitHub rejected the personal access token (it's missing, expired or revoked). Paste a new one in Settings › GitHub access.".into(),
            }
        }
        GitHubError::GhMissing => GitHubStatus::GhMissing {
            message: "Reviewer talks to GitHub through the GitHub CLI. Install it with `brew install gh`, run `gh auth login`, then restart Reviewer.".into(),
        },
        GitHubError::NotAuthenticated { .. } => GitHubStatus::NotAuthenticated {
            message: "The GitHub CLI isn't logged in. Run `gh auth login` in a terminal, then come back to Reviewer.".into(),
        },
        error if error.is_offline() => GitHubStatus::Offline {
            message: "GitHub can't be reached right now. Everything already on this machine still works.".into(),
        },
        error => GitHubStatus::Error {
            message: format!("Couldn't check your GitHub login: {error}."),
        },
    }
}

/// Why a repository was registered without GitHub's details, for the user.
fn registration_warning(full_name: &str, error: &GitHubError) -> String {
    match error {
        error if error.is_offline() => format!(
            "GitHub can't be reached, so {full_name} was added from your local clone. Its GitHub details are filled in once you're back online."
        ),
        GitHubError::GhMissing | GitHubError::NotAuthenticated { .. } => format!(
            "{full_name} was added from your local clone, but the GitHub CLI isn't ready (see Settings › GitHub access). Its GitHub details are filled in once it is."
        ),
        GitHubError::NotFound { .. } | GitHubError::Forbidden { .. } => format!(
            "{full_name} was added, but your `gh` login can't see it on GitHub. Check that you have access (and, for SSO organizations, that `gh` is authorized for it)."
        ),
        error => format!(
            "{full_name} was added from your local clone, but GitHub couldn't be checked: {error}."
        ),
    }
}

/// A failed GitHub read, as an error for the user. `action` completes "Reviewer couldn't …",
/// e.g. "follow PR #12".
pub(crate) fn github_failure(action: &str, error: &GitHubError) -> CoreError {
    let message = match error {
        error if error.is_offline() => {
            return CoreError::Offline {
                message: format!(
                    "GitHub can't be reached, so Reviewer couldn't {action}. Try again once you're back online."
                ),
            };
        }
        GitHubError::GhMissing => format!(
            "Reviewer couldn't {action}: the GitHub CLI isn't installed. Install it with `brew install gh`, run `gh auth login`, then restart Reviewer."
        ),
        GitHubError::NotAuthenticated { .. } => format!(
            "Reviewer couldn't {action}: GitHub rejected the login. With the GitHub CLI, run `gh auth login` in a terminal; with a token, paste a new one in Settings › GitHub access. Then try again."
        ),
        GitHubError::RateLimited { .. } => format!(
            "Reviewer couldn't {action}: GitHub's rate limit was reached. Try again in a few minutes."
        ),
        GitHubError::NotFound { .. } | GitHubError::Forbidden { .. } => format!(
            "Reviewer couldn't {action}: GitHub says it doesn't exist, or your `gh` login can't see it. Check that you have access (and, for SSO organizations, that `gh` is authorized for it)."
        ),
        error => format!("Reviewer couldn't {action}: {error}."),
    };
    CoreError::GitHub { message }
}
