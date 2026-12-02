//! reviewer-git — all of Reviewer's git work, as a synchronous library.
//!
//! - **Git store** ([`Repo`]): fetch a PR into the private namespace
//!   `refs/reviewer/pr/<N>/{head,base,rev/<n>}` with explicit refspecs only,
//!   compute merge-bases and [`Revision`]s, delete a PR's refs. Nothing is
//!   ever checked out; HEAD, index and working tree of every worktree stay
//!   untouched.
//! - **Diffs** ([`Repo::diff_revision`], [`Repo::diff`]): GitHub's three-dot
//!   diff (merge-base → head) with rename detection, produced by the `git`
//!   CLI with user configuration neutralized, parsed into [`FileDiff`]s with
//!   numbered [`DisplayHunk`]s. [`DiffOptions`] can hide whitespace-only
//!   changes while keeping the normal diff's change blocks.
//! - **Commits** of a range ([`Repo::commits_between`]), for a PR's Commits
//!   tab.
//! - **Change block engine** ([`ChangeBlock`], [`BlockId`]): zero-context
//!   blocks with content-based identities, mapped onto display hunks, plus
//!   what changed in a reopened block since it was viewed ([`since_viewed`]).
//! - **Blob reads** ([`Repo::read_file`], [`Repo::read_lines`]) with gix,
//!   offline, and a commit's file list ([`Repo::list_files`]).
//! - **Finding a phrase** in a commit's files ([`Repo::grep`]), with
//!   `git grep` on the tree, for the viewer's ⌘F across a PR.
//! - **Noise files** ([`NoiseRules`], [`Repo::classify_noise`]).
//! - **Worktrees** for the editor launcher ([`Repo::worktrees`],
//!   [`Repo::add_managed_worktree`] …).
//!
//! Every process is spawned through [`Git`], which takes the PATH to use.
//! Requires git ≥ 2.36 ([`MIN_GIT_VERSION`]). Newer gits read attributes from the commit being
//! diffed (2.40, 2.42); older ones from the clone's checkout.

mod blob;
mod blocks;
mod command;
mod commits;
mod diff;
mod error;
mod grep;
mod noise;
mod oid;
mod repo;
mod since;
mod tree;
mod whitespace;
mod worktree;

pub use blob::{LineSlice, looks_binary, split_lines};
pub use blocks::{AppliedState, BlockId, BlockKind, ChangeBlock, block_hash};
pub use command::{Git, GitVersion, MIN_GIT_VERSION};
pub use commits::{BranchCommit, CommitInfo};
pub use diff::{
    Diff, DiffDelta, DiffLine, DiffOptions, DisplayHunk, FileDiff, FileStatus, LineKind,
};
pub use error::{Error, Result};
pub use grep::{
    Grep, GrepFile, GrepLine, GrepOptions, MAX_LINE_TEXT, TreeGrep, TreeGrepLine, TreeGrepOptions,
    count_occurrences,
};
pub use noise::{
    DEFAULT_NOISE_PATTERNS, NoiseAttributes, NoiseReason, NoiseRules, glob_match, is_migration,
};
pub use oid::Oid;
pub use repo::{Repo, ReviewerStorage, Revision, refs};
pub use since::{SinceChange, SinceLine, nothing_to_reread, since_viewed};
pub use tree::TreeBlob;
pub use worktree::Worktree;
