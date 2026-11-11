//! reviewer-git — all of Reviewer's git work, as a synchronous library.
//!
//! - **Git store** ([`Repo`]): fetch a PR into the private namespace
//!   `refs/reviewer/pr/<N>/{head,base,rev/<n>}` with explicit refspecs only,
//!   compute merge-bases and [`Revision`]s, delete a PR's refs. Nothing is
//!   ever checked out; HEAD, index and working tree of every worktree stay
//!   untouched.
//! - **Blob reads** ([`Repo::read_file`], [`Repo::read_lines`]) with gix,
//!   offline.
//! - **Worktrees** for the editor launcher ([`Repo::worktrees`],
//!   [`Repo::add_managed_worktree`] …).
//!
//! Every process is spawned through [`Git`], which takes the PATH to use.
//! Requires git ≥ 2.40 ([`MIN_GIT_VERSION`]).

mod blob;
mod command;
mod error;
mod oid;
mod repo;
mod worktree;

pub use blob::{LineSlice, looks_binary, split_lines};
pub use command::{Git, GitVersion, MIN_GIT_VERSION};
pub use error::{Error, Result};
pub use oid::Oid;
pub use repo::{Repo, Revision, refs};
pub use worktree::Worktree;
