use std::path::PathBuf;

/// Everything that can go wrong in this crate.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// `git` could not be started (usually: not on the PATH).
    #[error("could not run git: {0}")]
    Spawn(#[source] std::io::Error),

    /// A `git` command exited unsuccessfully.
    #[error("git {command} failed: {stderr}")]
    Command {
        command: String,
        code: Option<i32>,
        stderr: String,
    },

    /// The folder is not inside a git repository.
    #[error("{} is not a git repository: {reason}", path.display())]
    NotARepository { path: PathBuf, reason: String },

    /// The clone has no remote with this name.
    #[error("the repository has no remote named {0:?}")]
    UnknownRemote(String),

    /// Fetching from the remote failed (offline, missing ref, auth…). Nothing
    /// was updated.
    #[error("fetching from {remote} failed: {stderr}")]
    Fetch { remote: String, stderr: String },

    /// An argument that would end up in a git command line is malformed.
    #[error("invalid {what}: {value:?}")]
    Invalid { what: &'static str, value: String },

    /// The two commits share no history.
    #[error("{a} and {b} have no common ancestor")]
    NoMergeBase { a: String, b: String },

    /// A revision ref already exists with a different value; revision refs are
    /// immutable.
    #[error("{name} already points at {existing}")]
    RevisionExists { name: String, existing: String },

    /// The ref or object does not exist in the local repository.
    #[error("{0} not found")]
    NotFound(String),

    /// The path names a directory or submodule rather than a file.
    #[error("{path} at {commit} is not a file")]
    NotAFile { commit: String, path: String },

    /// Reading from the object database failed.
    #[error("reading git objects failed: {0}")]
    ObjectStore(String),

    /// `git` produced output this crate does not understand.
    #[error("unexpected git output: {0}")]
    Parse(String),

    /// The path is not a detached worktree of this repository, so the app
    /// refuses to move or remove it.
    #[error("{} is not a managed worktree of this repository", .0.display())]
    NotManagedWorktree(PathBuf),

    /// A filesystem operation failed.
    #[error("{action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
