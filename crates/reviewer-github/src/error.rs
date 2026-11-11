//! The crate's error type. Every transport maps its failures onto these variants, so callers
//! (and `FakeGitHub`) see the same errors whether the request went through `gh` or a token.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// One entry of a GraphQL `errors` array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphQlError {
    pub message: String,
    /// GitHub's error `type`, such as `NOT_FOUND`, `FORBIDDEN`, `RATE_LIMITED`, `UNPROCESSABLE`.
    pub kind: Option<String>,
    /// The response path the error belongs to, e.g. `["pr3", "pullRequest"]`.
    pub path: Vec<String>,
}

impl GraphQlError {
    pub fn new(kind: Option<&str>, message: impl Into<String>) -> Self {
        GraphQlError {
            message: message.into(),
            kind: kind.map(str::to_owned),
            path: Vec::new(),
        }
    }

    pub fn is_kind(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("the GitHub CLI (`gh`) was not found on PATH; install it with `brew install gh`")]
    GhMissing,

    #[error("`gh` is not logged in to github.com ({message}); run `gh auth login`")]
    NotAuthenticated { message: String },

    /// The request never reached GitHub (no network, DNS failure, connection refused).
    #[error("cannot reach GitHub: {message}")]
    Offline { message: String },

    #[error("GitHub rate limit exceeded: {message}")]
    RateLimited {
        message: String,
        /// Seconds to wait, from a `Retry-After` header (secondary rate limits).
        retry_after_secs: Option<u64>,
        /// Unix time at which the primary limit resets, from `X-RateLimit-Reset`.
        reset_at: Option<u64>,
    },

    #[error("not found on GitHub: {message}")]
    NotFound { message: String },

    /// The credentials work but lack access: missing token permission or OAuth scope, SAML
    /// enforcement, or a repository the account cannot see.
    #[error("GitHub refused access: {message}")]
    Forbidden {
        message: String,
        /// `X-Accepted-GitHub-Permissions`, e.g. `pull_requests=read`, when GitHub sent it.
        accepted_permissions: Option<String>,
    },

    /// GraphQL errors that don't map onto a more specific variant. `data` holds whatever partial
    /// data came back alongside them.
    #[error("GitHub GraphQL error: {}", summarize(errors))]
    GraphQl {
        errors: Vec<GraphQlError>,
        data: Option<Value>,
    },

    #[error("GitHub returned HTTP {status}: {message}")]
    Http { status: u16, message: String },

    #[error("malformed GitHub response: {0}")]
    Malformed(String),

    /// `gh` failed before producing an HTTP response, for a reason not covered above.
    #[error("`gh` failed (exit code {code:?}): {stderr}")]
    Gh { code: Option<i32>, stderr: String },

    #[error("could not run `gh`: {0}")]
    Spawn(String),

    #[error("`gh` did not finish within {0:?}")]
    Timeout(Duration),

    /// The caller passed something GitHub would reject before any request is made.
    #[error("invalid GitHub request: {0}")]
    InvalidInput(String),
}

fn summarize(errors: &[GraphQlError]) -> String {
    match errors {
        [] => "no details".to_owned(),
        [one] => one.message.clone(),
        [first, rest @ ..] => format!("{} (and {} more)", first.message, rest.len()),
    }
}

impl Error {
    /// True when the failure means "we're not online" rather than "GitHub said no".
    pub fn is_offline(&self) -> bool {
        matches!(self, Error::Offline { .. } | Error::Timeout(_))
    }

    /// True when retrying the same request later can succeed without any change on our side.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Offline { .. } | Error::Timeout(_) | Error::RateLimited { .. } => true,
            Error::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }

    /// A GraphQL `UNPROCESSABLE`-style rejection, as GitHub sends for invalid mutations.
    pub fn unprocessable(message: impl Into<String>) -> Self {
        Error::GraphQl {
            errors: vec![GraphQlError::new(Some("UNPROCESSABLE"), message)],
            data: None,
        }
    }

    pub(crate) fn malformed(context: &str, detail: impl std::fmt::Display) -> Self {
        Error::Malformed(format!("{context}: {detail}"))
    }
}
