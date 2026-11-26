//! Existing review threads (spec: user stories 12, 49, 64–66; Implementation Decisions › Anchor
//! engine; catalog operation R7; ticket 14).
//!
//! - **Fetching.** R7 is fetched when a PR is followed and when a sync finds the PR changed, next
//!   to the conversation (R8, R9), and cached in SQLite, so threads read offline. PRs followed
//!   before threads were cached get theirs on the next sync. Comments of the viewer's own pending
//!   review are left out (they are drafts on GitHub, imported by [`crate::adopt`]), and so are
//!   threads holding nothing else.
//! - **Placing.** [`Core::pull_request_threads`] places every thread on the PR's **pinned
//!   revision** with `reviewer-anchor`: the thread's anchor is captured where it was written
//!   (exactly, on a recorded revision whose head is the thread's commit; otherwise from the
//!   comment's diff hunk) and re-anchored onto the pinned revision. **Carried** threads keep
//!   their lines (remapped), **probable** ones were found nearby (the UI says "moved"), and the
//!   rest are **outdated**: listed apart with their original path and lines. A placed thread
//!   whose file isn't in the pinned revision's diff can't show inline either, so it is outdated
//!   too ([`OutdatedReason::FileNotInDiff`]).
//! - **Caching placements.** Placing reads diffs and blobs, so placements are computed on the
//!   first read of a revision and stored per revision; moving to another revision places the
//!   threads there on its first read. A stored placement is recomputed when what it was computed
//!   from changed (the thread's location, the repository's noise rules, the recorded revisions it
//!   was written on, [`PLACEMENT_VERSION`]); a refresh drops the placements of threads that are
//!   gone.
//! - **New replies.** Every cached comment is *seen* once the reviewer opens the PR
//!   ([`Core::mark_pull_request_opened`]); everything fetched when the PR was followed counts as
//!   seen. Comments that arrive later, except the viewer's own, are new:
//!   [`crate::FollowedPr::new_replies`] counts them for the badge, and [`ThreadComment::is_new`]
//!   marks them.
//!
//! Integration points:
//! - Replies and resolves ([`crate::outbox`], ticket 18) address [`Thread::id`], gated by
//!   [`Thread::viewer_can_reply`], [`Thread::viewer_can_resolve`] and
//!   [`Thread::viewer_can_unresolve`]. "Send now" refreshes the cached threads right after.
//! - Re-anchoring drafts (ticket 16) uses the same engine (`reviewer_anchor::reanchor`); a placed
//!   thread's anchor on the pinned revision is [`Thread::anchor`].
//! - Published drafts (ticket 17) come back as threads with the next sync.

mod place;
mod store;

pub(crate) use store::{NEW_REPLIES_SQL, never_fetched};

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use reviewer_anchor::{
    Anchor, DiffSide, Fit, OrphanReason, ProbableReason, ThreadLocation, ThreadPlacement,
};
use reviewer_github::{AVATAR_SIZE, CommentState, PrRef, ReviewThread, ThreadSubject};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::RevisionInfo;
use crate::github::github_failure;
use crate::registry::RepositoryId;

/// The version of the placing rules. Stored placements computed under another version are placed
/// again: bump it when placing (here or in `reviewer-anchor`) changes its results.
pub const PLACEMENT_VERSION: u32 = 1;

/// A followed PR's review threads, placed on its pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreads {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// The revision the threads are placed on (the pinned one): its number (internal) and head
    /// commit, which the UI names it by.
    pub revision: u32,
    pub head_oid: String,
    /// Threads shown inline, by path, then line (file-level threads first), then age.
    pub placed: Vec<Thread>,
    /// Threads that can't be shown on the pinned revision (the Outdated section), by original
    /// path and line, then age.
    pub outdated: Vec<Thread>,
    /// When R7 was last fetched from GitHub; `None` if never.
    pub fetched_at: Option<String>,
}

/// One review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    /// The thread's node id: replies (W3, W6) and resolves (W7) address it.
    pub id: String,
    /// Where it was written, as GitHub reports it.
    pub origin: ThreadOrigin,
    /// Where it shows on the pinned revision.
    pub position: ThreadPosition,
    pub is_resolved: bool,
    /// Who resolved it.
    pub resolved_by: Option<String>,
    /// GitHub's flag: the commented lines changed since the thread was written.
    pub is_outdated: bool,
    pub viewer_can_reply: bool,
    pub viewer_can_resolve: bool,
    pub viewer_can_unresolve: bool,
    /// Oldest first; never empty.
    pub comments: Vec<ThreadComment>,
    /// The diff lines GitHub shows above the thread, ending at its line (its first comment's
    /// `diffHunk`); empty for a file-level thread. The Discussions tab shows its last lines.
    pub diff_hunk: String,
    /// The thread's anchor on the pinned revision, when it is placed. Not sent to the UI.
    #[serde(skip)]
    pub anchor: Option<Anchor>,
}

/// Where a thread was written: its path, side and lines on `commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadOrigin {
    pub path: String,
    /// `None` for a file-level thread.
    pub side: Option<DiffSide>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// The commit the thread was written on.
    pub commit: Option<String>,
}

/// Where a thread shows on the pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ThreadPosition {
    /// Inline, under its last line (or under the file's header for a file-level thread).
    #[serde(rename_all = "camelCase")]
    Placed {
        /// The file as [`crate::DiffFile::path`] names it.
        path: String,
        /// `None` for a file-level thread.
        side: Option<DiffSide>,
        start_line: Option<u32>,
        end_line: Option<u32>,
        fit: ThreadFit,
    },
    /// In the Outdated section.
    #[serde(rename_all = "camelCase")]
    Outdated { reason: OutdatedReason },
}

/// How well a placed thread fits where it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ThreadFit {
    /// Its lines are where it was written (remapped exactly).
    Carried,
    /// Found nearby but not certain: the UI hints that it moved.
    #[serde(rename_all = "camelCase")]
    Probable {
        /// Percent, below 100.
        confidence: u8,
        reason: MovedReason,
    },
}

/// Why a placed thread is only probable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MovedReason {
    /// Only some of the commented lines were found.
    PartiallyFound,
    /// The commented lines were edited.
    LinesEdited,
    /// Only whitespace changed in the commented lines.
    WhitespaceChanged,
    /// The same lines appear in several places; the nearest was chosen.
    Ambiguous,
    /// The change around the lines changed, but the lines are intact.
    BlockChanged,
    /// The lines are intact but what surrounds them changed.
    ContextChanged,
}

/// Why a thread can't be shown inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutdatedReason {
    /// The pinned revision deletes the file.
    FileDeleted,
    /// The file isn't in the pinned revision.
    FileNotFound,
    /// The commented lines are gone.
    LinesNotFound,
    /// The file has no text to search (binary).
    TextUnavailable,
    /// GitHub's report doesn't say where the thread is.
    PositionUnknown,
    /// The lines were found, but the pinned revision's diff doesn't change the file.
    FileNotInDiff,
}

/// One comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadComment {
    pub id: String,
    /// `None` for a deleted account.
    pub author: Option<String>,
    pub is_bot: bool,
    /// The author's avatar on GitHub's avatar host, for [`Core::download_avatars`].
    pub avatar_url: Option<String>,
    /// GitHub-flavoured markdown (with embedded HTML, as bots write it).
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    /// The comment on GitHub.
    pub url: String,
    /// Hidden on GitHub (spam, outdated, resolved…).
    pub is_minimized: bool,
    /// Arrived after the PR was last opened, and not written by you.
    pub is_new: bool,
    /// The review it was submitted with (the Discussions tab groups threads under the review
    /// their first comment came with, as GitHub does).
    pub review_id: Option<String>,
    /// Reactions people left.
    pub reactions: Vec<crate::reactions::Reaction>,
}

impl Core {
    /// A followed PR's review threads, placed on its pinned revision (see the module docs). Works
    /// offline: threads come from the cache, placing reads the clone.
    pub fn pull_request_threads(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<PullRequestThreads> {
        let pinned = self
            .followed_pull_request(repository_id, number)?
            .pinned_revision;
        let stored = self
            .store
            .with(|conn| store::load(conn, repository_id, number))?
            .ok_or(CoreError::NotFollowed {
                repository_id,
                number,
            })?;
        let placements = self.thread_placements(repository_id, number, &stored, &pinned)?;
        // Your reactions waiting in the outbox show as if sent, marked pending (story 209).
        let queued = self.queued_reactions(repository_id, number)?;

        let mut placed = Vec::new();
        let mut outdated = Vec::new();
        for thread in &stored.threads {
            let mut view = thread_view(
                thread,
                placements.get(&thread.id),
                &stored.seen,
                stored.viewer.as_deref(),
            );
            for comment in &mut view.comments {
                if let Some(queued) = queued.get(&comment.id) {
                    crate::reactions::with_queued(&mut comment.reactions, queued);
                }
            }
            match view.position {
                ThreadPosition::Placed { .. } => placed.push(view),
                ThreadPosition::Outdated { .. } => outdated.push(view),
            }
        }
        placed.sort_by(by_position);
        outdated.sort_by(by_origin);
        Ok(PullRequestThreads {
            repository_id,
            number,
            revision: pinned.number,
            head_oid: pinned.head_oid,
            placed,
            outdated,
            fetched_at: stored.fetched_at,
        })
    }

    /// Records that the reviewer opened a followed PR: the replies it has now are no longer new,
    /// so its "new replies" badge goes away.
    pub fn mark_pull_request_opened(&self, repository_id: RepositoryId, number: u64) -> Result<()> {
        let now = crate::sync::rfc3339(SystemTime::now());
        if self
            .store
            .with(|conn| store::mark_opened(conn, repository_id, number, &now))?
        {
            Ok(())
        } else {
            Err(CoreError::NotFollowed {
                repository_id,
                number,
            })
        }
    }

    /// Fetches R7 for a PR: every thread with its submitted comments.
    pub(crate) fn fetch_threads(&self, pr: &PrRef) -> Result<Vec<ReviewThread>> {
        let threads = self.github.review_threads(pr).map_err(|error| {
            github_failure(
                &format!("load the review threads of PR #{}", pr.number),
                &error,
            )
        })?;
        Ok(threads
            .into_iter()
            .filter_map(|mut thread| {
                thread
                    .comments
                    .retain(|comment| comment.state == CommentState::Submitted);
                (!thread.comments.is_empty()).then_some(thread)
            })
            .collect())
    }

    /// Stores fetched threads for a followed PR (nothing if it was unfollowed meanwhile).
    pub(crate) fn save_threads(
        &self,
        repository_id: RepositoryId,
        number: u64,
        threads: &[ReviewThread],
        now: &str,
    ) -> Result<()> {
        self.store.with(
            |conn| match store::followed_pr_id(conn, repository_id, number)? {
                Some(id) => store::save(conn, id, threads, now),
                None => Ok(()),
            },
        )
    }

    /// Where each thread lands on the pinned revision: stored placements that are still valid,
    /// and freshly computed (then stored) ones for the rest.
    fn thread_placements(
        &self,
        repository_id: RepositoryId,
        number: u64,
        stored: &store::Stored,
        pinned: &RevisionInfo,
    ) -> Result<HashMap<String, ThreadPlacement>> {
        if stored.threads.is_empty() {
            return Ok(HashMap::new());
        }
        let revisions = self.pull_request_revisions(repository_id, number)?;
        let noise = self.noise_rules(repository_id)?.fingerprint();
        let cached = self
            .store
            .with(|conn| store::placements(conn, stored.followed_pr_id, pinned.number))?;

        let mut out = HashMap::new();
        let mut missing: Vec<(String, ThreadLocation, String)> = Vec::new();
        for thread in &stored.threads {
            let location = ThreadLocation::from(thread);
            let hash = input_hash(&location, &noise, &revisions);
            match cached.get(&thread.id) {
                Some((cached_hash, placement)) if *cached_hash == hash => {
                    out.insert(thread.id.clone(), placement.clone());
                }
                _ => missing.push((thread.id.clone(), location, hash)),
            }
        }
        if missing.is_empty() {
            return Ok(out);
        }

        let threads: Vec<(String, &ThreadLocation)> = missing
            .iter()
            .map(|(id, location, _)| (id.clone(), location))
            .collect();
        let placed = self.place_threads_on(repository_id, pinned, &revisions, &threads)?;
        let rows: Vec<(String, String, ThreadPlacement)> = placed
            .into_iter()
            .zip(&missing)
            .map(|((id, placement), (_, _, hash))| (id, hash.clone(), placement))
            .collect();
        self.store.with(|conn| {
            store::save_placements(conn, stored.followed_pr_id, pinned.number, &rows)
        })?;
        out.extend(rows.into_iter().map(|(id, _, placement)| (id, placement)));
        Ok(out)
    }
}

/// What a thread's placement on a revision depends on besides the revision itself: its location,
/// the noise rules (they shape the diff's blocks) and the recorded revisions it was written on.
fn input_hash(location: &ThreadLocation, noise: &str, revisions: &[RevisionInfo]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("v{PLACEMENT_VERSION}\0").as_bytes());
    hasher.update(serde_json::to_vec(location).unwrap_or_default());
    hasher.update(b"\0");
    hasher.update(noise.as_bytes());
    for revision in revisions
        .iter()
        .filter(|r| place::written_on(location, &r.head_oid))
    {
        hasher.update(format!("\0{}:{}", revision.number, revision.head_oid).as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// A cached thread as the UI sees it.
fn thread_view(
    thread: &ReviewThread,
    placement: Option<&ThreadPlacement>,
    seen: &HashSet<String>,
    viewer: Option<&str>,
) -> Thread {
    let (position, anchor) = match placement {
        Some(ThreadPlacement::Placed { anchor, fit }) if anchor.file_in_diff => {
            let lines = anchor.lines();
            (
                ThreadPosition::Placed {
                    path: anchor.path().to_owned(),
                    side: lines.map(|l| l.side),
                    start_line: lines.map(|l| l.start),
                    end_line: lines.map(|l| l.end),
                    fit: ThreadFit::from(*fit),
                },
                Some(anchor.clone()),
            )
        }
        Some(ThreadPlacement::Placed { .. }) => (
            ThreadPosition::Outdated {
                reason: OutdatedReason::FileNotInDiff,
            },
            None,
        ),
        Some(ThreadPlacement::Outdated(reason)) => (
            ThreadPosition::Outdated {
                reason: OutdatedReason::from(*reason),
            },
            None,
        ),
        None => (
            ThreadPosition::Outdated {
                reason: OutdatedReason::PositionUnknown,
            },
            None,
        ),
    };
    let is_viewer = |login: &str| viewer.is_some_and(|v| v.eq_ignore_ascii_case(login));
    let comments = thread
        .comments
        .iter()
        .map(|comment| {
            let author = comment.author.as_ref();
            ThreadComment {
                id: comment.id.clone(),
                author: author.map(|a| a.login.clone()),
                is_bot: author.is_some_and(|a| a.is_bot),
                avatar_url: author.map(|a| avatar_url(&a.login)),
                body: comment.body.clone(),
                created_at: comment.created_at.clone(),
                updated_at: comment.updated_at.clone(),
                url: comment.url.clone(),
                is_minimized: comment.is_minimized,
                is_new: !seen.contains(&comment.id) && !author.is_some_and(|a| is_viewer(&a.login)),
                review_id: comment.review_id.clone(),
                reactions: crate::reactions::reactions_of(&comment.reactions),
            }
        })
        .collect();
    Thread {
        id: thread.id.clone(),
        origin: origin(thread),
        position,
        is_resolved: thread.is_resolved,
        resolved_by: thread.resolved_by.clone(),
        is_outdated: thread.is_outdated,
        viewer_can_reply: thread.viewer_can_reply,
        viewer_can_resolve: thread.viewer_can_resolve,
        viewer_can_unresolve: thread.viewer_can_unresolve,
        comments,
        diff_hunk: thread
            .comments
            .first()
            .map(|comment| comment.diff_hunk.clone())
            .unwrap_or_default(),
        anchor,
    }
}

/// Where GitHub says the thread was written: its original lines (one side; a range whose start
/// is on the other side counts from its last line), or its current ones if GitHub sends no
/// original. The outbox ([`crate::outbox`]) names the threads it replies to by it.
pub(crate) fn origin(thread: &ReviewThread) -> ThreadOrigin {
    let (start, end) = match (thread.original_line, thread.line) {
        (Some(end), _) => (thread.original_start_line, Some(end)),
        (None, end) => (thread.start_line, end),
    };
    let line_thread = thread.subject == ThreadSubject::Line && end.is_some();
    let same_side = thread
        .start_diff_side
        .is_none_or(|side| side == thread.diff_side);
    let start = start
        .filter(|s| same_side && end.is_some_and(|e| *s <= e))
        .or(end);
    ThreadOrigin {
        path: thread.path.clone(),
        side: line_thread.then_some(thread.diff_side),
        start_line: if line_thread { start } else { None },
        end_line: if line_thread { end } else { None },
        commit: thread.original_commit_oid().map(str::to_owned),
    }
}

/// A login's avatar on GitHub's avatar host (bots without their `[bot]` suffix).
fn avatar_url(login: &str) -> String {
    let login = login.strip_suffix("[bot]").unwrap_or(login);
    format!("https://avatars.githubusercontent.com/{login}?s={AVATAR_SIZE}")
}

fn first_comment_time(thread: &Thread) -> &str {
    thread
        .comments
        .first()
        .map_or("", |c| c.created_at.as_str())
}

fn by_position(a: &Thread, b: &Thread) -> Ordering {
    let key = |t: &Thread| match &t.position {
        ThreadPosition::Placed {
            path,
            side,
            end_line,
            ..
        } => (
            path.clone(),
            end_line.map(|line| (line, *side == Some(DiffSide::Right))),
        ),
        ThreadPosition::Outdated { .. } => (String::new(), None),
    };
    key(a)
        .cmp(&key(b))
        .then_with(|| first_comment_time(a).cmp(first_comment_time(b)))
        .then_with(|| a.id.cmp(&b.id))
}

fn by_origin(a: &Thread, b: &Thread) -> Ordering {
    (&a.origin.path, a.origin.end_line)
        .cmp(&(&b.origin.path, b.origin.end_line))
        .then_with(|| first_comment_time(a).cmp(first_comment_time(b)))
        .then_with(|| a.id.cmp(&b.id))
}

impl From<Fit> for ThreadFit {
    fn from(fit: Fit) -> Self {
        match fit {
            Fit::Carried => ThreadFit::Carried,
            Fit::Probable { confidence, reason } => ThreadFit::Probable {
                confidence,
                reason: MovedReason::from(reason),
            },
        }
    }
}

impl From<ProbableReason> for MovedReason {
    fn from(reason: ProbableReason) -> Self {
        match reason {
            ProbableReason::PartiallyFound { .. } => MovedReason::PartiallyFound,
            ProbableReason::LinesEdited => MovedReason::LinesEdited,
            ProbableReason::WhitespaceChanged => MovedReason::WhitespaceChanged,
            ProbableReason::Ambiguous { .. } => MovedReason::Ambiguous,
            ProbableReason::BlockChanged => MovedReason::BlockChanged,
            ProbableReason::ContextChanged => MovedReason::ContextChanged,
        }
    }
}

impl From<OrphanReason> for OutdatedReason {
    fn from(reason: OrphanReason) -> Self {
        match reason {
            OrphanReason::FileDeleted => OutdatedReason::FileDeleted,
            OrphanReason::FileNotFound => OutdatedReason::FileNotFound,
            OrphanReason::LinesNotFound => OutdatedReason::LinesNotFound,
            OrphanReason::TextUnavailable => OutdatedReason::TextUnavailable,
            OrphanReason::PositionUnknown => OutdatedReason::PositionUnknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_come_from_githubs_avatar_host() {
        assert_eq!(
            avatar_url("octo"),
            format!("https://avatars.githubusercontent.com/octo?s={AVATAR_SIZE}")
        );
        assert_eq!(
            avatar_url("coderabbitai[bot]"),
            format!("https://avatars.githubusercontent.com/coderabbitai?s={AVATAR_SIZE}")
        );
    }
}
