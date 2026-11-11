//! reviewer-anchor — the anchor engine.
//!
//! One engine answers two questions: *where does this comment live?* and
//! *where does it land on another revision?* It re-anchors drafts when the
//! reviewer moves to a newer revision, and places existing GitHub review
//! threads on the pinned revision.
//!
//! - **Capture** ([`Anchor::capture`]): from a revision's diff and file texts,
//!   record what a comment points at: revision, path, side, line range, the
//!   commented text with up to [`CONTEXT_LINES`] lines on each side, the
//!   containing change block identity, and whether the lines are inside a
//!   display hunk (outside-diff anchors publish as file-level threads).
//!   File-level anchors hold only the path.
//! - **Re-anchoring** ([`reanchor`], [`reanchor_all`]): map an anchor onto a
//!   newer revision. The outcome is [`Reanchored::Carried`] (the containing
//!   block still exists, or, outside any block, the text and its surroundings
//!   are found unchanged in exactly one place), [`Reanchored::Probable`] (a
//!   suggested position with a confidence and a reason) or
//!   [`Reanchored::Orphaned`] (with a reason). Renames are followed.
//! - **Threads** ([`place_thread`], [`place_threads`]): an existing GitHub
//!   thread is turned into an anchor on the commit it was written on (or the
//!   commit GitHub currently positions it on) and re-anchored onto the pinned
//!   revision: [`ThreadPlacement::Placed`] or [`ThreadPlacement::Outdated`].
//!
//! The crate is pure and synchronous: callers pass in diffs
//! ([`reviewer_git::FileDiff`]) and file texts ([`FileTexts`]); nothing here
//! reads git or the network. [`texts_needed`] tells the caller which texts to
//! load. Results are deterministic: the same inputs always give the same
//! outcome (see [`reanchor`] for the matching rules and tie-breaks).
//!
//! Line numbers are 1-based and refer to the side's version of the file:
//! LEFT is the revision's merge-base, RIGHT its head, as on GitHub.

mod capture;
mod error;
mod matching;
mod model;
mod reanchor;
mod similarity;
mod thread;
mod view;

pub use error::{Error, Result};
pub use model::{Anchor, BlockRef, CONTEXT_LINES, LineAnchor, RevisionRef, Selection, Subject};
pub use reanchor::{
    OrphanReason, ProbableReason, Reanchored, Suggestion, Summary, Triage, reanchor, reanchor_all,
};
pub use reviewer_github::DiffSide;
pub use thread::{Fit, ThreadLocation, ThreadPlacement, place_thread, place_threads};
pub use view::{FileTexts, RevisionView, TextRequest, texts_needed};
