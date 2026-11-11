//! Drafts (spec: user stories 51–58; Implementation Decisions › Drafts and outbox and Anchor
//! engine; ticket 12): review comments written on a followed PR's pinned revision, offline, and
//! kept on this machine until they are published (ticket 17). Nothing here reaches GitHub.
//!
//! - **Kinds** ([`DraftKind`]): a comment on one line, on a range of lines of one side (LEFT is
//!   the merge-base, RIGHT the head, as on GitHub), or on a whole file. A line or range draft
//!   whose body holds a ```` ```suggestion ```` block is a suggestion; suggestions only replace
//!   new (RIGHT) lines inside the diff, because that is all GitHub can apply.
//! - **Anchors.** Creating a draft captures its anchor with `reviewer-anchor` on the pinned
//!   revision: revision, path, side, line range, the commented lines with up to three lines
//!   around them (read from the whole file, so lines outside the display hunks work too), the
//!   containing change block identity, and whether every line is inside one display hunk. The
//!   anchor is stored whole (JSON in `drafts.anchor`) and comes back as [`Draft::anchor`]; its
//!   [`reviewer_anchor::RevisionRef::id`] is the revision's number as text.
//! - **Outside the diff.** Lines in expanded context or the full-file view (or a range spanning
//!   two hunks) can be commented: such a draft is [`Draft::outside_diff`] ("will post as file
//!   comment"), and publishing turns it into a file-level thread with a quote and a permalink.
//! - **Editing** changes the body only; the anchor stays where it was captured.
//! - **Unfollowing a PR deletes its drafts** (with everything else stored about it), and so does
//!   removing its repository. A draft is anchored to one of the PR's revisions, whose refs are
//!   deleted on unfollow, and following the PR again starts a new review from its current head,
//!   so kept drafts would have nothing to stand on. The app's unfollow confirmation says how
//!   many unpublished drafts go with the PR.
//!
//! - **Re-anchoring and triage** (ticket 16, in `triage`): moving the review to another revision
//!   re-anchors every draft onto it. Carried drafts move silently; the rest keep the anchor they
//!   were written at and [`Draft::needs_triage`] until the reviewer confirms, moves, dismisses or
//!   converts them ([`Core::draft_triage`], [`Core::resolve_draft`]). An orphaned draft can become
//!   a general PR comment ([`Draft::general`]).
//!
//! Integration points:
//! - Publishing ([`crate::publisher`], ticket 17) sends [`Draft::body`] at
//!   [`reviewer_anchor::Anchor::thread_anchor`] (a line or file-level thread), prepending a quote
//!   of [`Draft::quote`] and a commit permalink when [`Anchor::publishes_as_file`] says the lines
//!   are outside the diff, and deletes the drafts it published. It refuses while any draft
//!   [`Draft::needs_triage`]; a [`Draft::general`] draft goes into the review summary with
//!   [`Draft::reference`], whatever revision it was written on.

mod store;
mod triage;

pub use triage::{
    CodeExcerpt, DraftTriage, DraftsReanchored, ExcerptLine, SuggestedPlace, TriageAction,
    TriageDraft, TriageOutcome, TriageSummary,
};
pub(crate) use triage::{DRAFT_COUNT_SQL, NEEDS_TRIAGE_COUNT_SQL};

use reviewer_anchor::{Anchor, FileTexts, RevisionRef, RevisionView, Selection, Subject};
use reviewer_git as git;
use serde::{Deserialize, Serialize};

pub use reviewer_anchor::DiffSide;

use crate::Core;
use crate::diff::{DiffCommits, git_error};
use crate::error::{CoreError, Result};
use crate::follow::{PrState, RevisionInfo};
use crate::registry::RepositoryId;

/// A draft's id, unique across every PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DraftId(pub i64);

impl std::fmt::Display for DraftId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What a new draft comments on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DraftTarget {
    /// The whole file.
    File,
    /// Lines `start..=end` (1-based) of one side of the file: LEFT is the old file (merge-base),
    /// RIGHT the new one (head). A range never spans both sides.
    Lines {
        side: DiffSide,
        start: u32,
        end: u32,
    },
}

/// A draft to create on a followed PR's pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDraft {
    /// The file, as [`crate::DiffFile::path`] names it (its new path, or old path if deleted).
    pub path: String,
    pub target: DraftTarget,
    /// Markdown, as it will be published.
    pub body: String,
}

/// What a draft comments on, as the UI labels it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DraftKind {
    /// One line.
    Line,
    /// Several lines of one side.
    Range,
    /// One or more new lines, with a ```` ```suggestion ```` block replacing them.
    Suggestion,
    /// The whole file.
    File,
}

/// An unpublished comment, anchored to a revision of a followed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: DraftId,
    pub repository_id: RepositoryId,
    pub number: u64,
    pub kind: DraftKind,
    /// Markdown, as it will be published.
    pub body: String,
    /// The file's path in the diff (its new path, or old path if deleted).
    pub path: String,
    /// `None` for a file-level draft.
    pub side: Option<DiffSide>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// The lines are outside the diff (expanded context, the full-file view, or a range across
    /// hunks): the draft will post as a file comment, with a quote and a permalink.
    pub outside_diff: bool,
    /// The commented lines as they read when the draft was written; empty for a file-level
    /// draft.
    pub quote: Vec<String>,
    /// The revision the anchor was captured on: its number (internal) and head commit, which the
    /// UI names it by.
    pub revision: u32,
    pub head_oid: String,
    /// The review moved to another revision and re-anchoring couldn't carry this draft over
    /// (probable or orphaned): it still sits where it was written ([`Draft::revision`] isn't the
    /// pinned one) and is **never published** until it is triaged ([`Core::resolve_draft`]).
    pub needs_triage: bool,
    /// Converted to a general PR comment during triage: it has no position any more, and
    /// publishing appends it to the review summary with its original file and line reference
    /// ([`Draft::reference`]). Its anchor stays where it was written and is never re-anchored.
    pub general: bool,
    /// Imported from your pending review on github.com (ticket 19, [`crate::adopt`]), which is
    /// replaced by the next published review. Cleared once that review is gone from GitHub.
    pub imported: bool,
    pub created_at: String,
    pub updated_at: String,
    /// The whole anchor, for re-anchoring and publishing. Not sent to the UI.
    #[serde(skip)]
    pub anchor: Anchor,
}

/// The drafts of one followed PR, for the drafts panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDrafts {
    pub repository_id: RepositoryId,
    /// `owner/repo`.
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub state: PrState,
    /// The pinned revision's head commit.
    pub pinned_head_oid: String,
    /// In file order, file-level drafts first, then by line.
    pub drafts: Vec<Draft>,
}

impl Core {
    /// Writes a draft on a followed PR's pinned revision, capturing its anchor there. Works
    /// offline: the anchor is read from the clone.
    pub fn create_draft(
        &self,
        repository_id: RepositoryId,
        number: u64,
        draft: &NewDraft,
    ) -> Result<Draft> {
        let body = checked_body(&draft.body)?;
        let pinned = self
            .followed_pull_request(repository_id, number)?
            .pinned_revision;
        let anchor = self.capture_anchor(repository_id, &pinned, &draft.path, draft.target)?;
        check_suggestion(&anchor, body)?;
        let id = self.store.with(|conn| {
            store::insert(conn, repository_id, number, pinned.number, &anchor, body)
        })?;
        self.draft(id)
    }

    /// Replaces a draft's text. Its anchor stays where it was captured.
    pub fn update_draft(&self, id: DraftId, body: &str) -> Result<Draft> {
        let body = checked_body(body)?;
        let current = self.draft(id)?;
        check_suggestion(&current.anchor, body)?;
        if !self.store.with(|conn| store::update_body(conn, id, body))? {
            return Err(CoreError::DraftNotFound { id: id.0 });
        }
        self.draft(id)
    }

    /// Deletes a draft. Deleting one that is already gone does nothing.
    pub fn delete_draft(&self, id: DraftId) -> Result<()> {
        self.store.with(|conn| store::delete(conn, id))
    }

    /// Removes drafts that were just published (ticket 17). A draft edited while it was being
    /// published stays: what was sent is no longer what it says. Returns how many were removed.
    pub(crate) fn delete_published_drafts(&self, drafts: &[&Draft]) -> Result<usize> {
        let keys: Vec<(DraftId, &str)> = drafts
            .iter()
            .map(|draft| (draft.id, draft.updated_at.as_str()))
            .collect();
        self.store.with(|conn| store::delete_published(conn, &keys))
    }

    /// One draft.
    pub fn draft(&self, id: DraftId) -> Result<Draft> {
        self.store
            .with(|conn| store::load(conn, store::Filter::Draft(id)))?
            .pop()
            .ok_or(CoreError::DraftNotFound { id: id.0 })
    }

    /// The drafts of a followed PR: in file order (by path), file-level drafts first, then by
    /// line.
    pub fn pull_request_drafts(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Vec<Draft>> {
        // Only followed PRs have drafts; say so rather than answer with an empty list.
        self.followed_pull_request(repository_id, number)?;
        let mut drafts = self
            .store
            .with(|conn| store::load(conn, store::Filter::PullRequest(repository_id, number)))?;
        sort(&mut drafts);
        Ok(drafts)
    }

    /// Every draft on every followed PR, grouped by PR (repository `owner/repo` order, then PR
    /// number). PRs without drafts are left out.
    pub fn list_drafts(&self) -> Result<Vec<PullRequestDrafts>> {
        let (mut groups, drafts) = self.store.with(|conn| {
            Ok((
                store::pull_requests_with_drafts(conn)?,
                store::load(conn, store::Filter::All)?,
            ))
        })?;
        for draft in drafts {
            if let Some(group) = groups
                .iter_mut()
                .find(|g| g.repository_id == draft.repository_id && g.number == draft.number)
            {
                group.drafts.push(draft);
            }
        }
        groups.retain(|group| !group.drafts.is_empty());
        for group in &mut groups {
            sort(&mut group.drafts);
        }
        Ok(groups)
    }

    /// The anchor of `target` in the file keyed on `path`, on the pinned revision.
    fn capture_anchor(
        &self,
        repository_id: RepositoryId,
        pinned: &RevisionInfo,
        path: &str,
        target: DraftTarget,
    ) -> Result<Anchor> {
        let revision = DiffCommits {
            head: pinned.head_oid.clone(),
            base: pinned.base_oid.clone(),
            merge_base: pinned.merge_base_oid.clone(),
        }
        .to_revision()?;
        let diff = self.revision_diff(repository_id, &revision)?;
        let mut texts = FileTexts::new();
        if let DraftTarget::Lines { side, .. } = target {
            // The side's whole file: lines outside the display hunks (expanded context, full
            // file) can then be commented, and every anchor keeps the lines around it.
            let file = diff.file(path);
            let side_path = match (file, side) {
                (Some(file), DiffSide::Left) => file.old_path.as_deref(),
                (Some(file), DiffSide::Right) => file.new_path.as_deref(),
                (None, _) => Some(path),
            };
            let commit: &git::Oid = match side {
                DiffSide::Left => &revision.merge_base,
                DiffSide::Right => &revision.head,
            };
            if let Some(side_path) = side_path {
                let repo = self.open_git_repo(repository_id)?;
                if let Some(bytes) = repo.read_file(commit, side_path).map_err(git_error)? {
                    texts.insert_bytes(side, side_path, &bytes);
                }
            }
        }
        let view = RevisionView::new(
            RevisionRef::new(pinned.number.to_string(), &pinned.head_oid),
            &diff.files,
            &texts,
        );
        let selection = match target {
            DraftTarget::File => Selection::File,
            DraftTarget::Lines { side, start, end } => Selection::lines(side, start, end),
        };
        Anchor::capture(&view, path, selection).map_err(|error| CoreError::InvalidDraft {
            message: format!("Couldn't place the draft: {error}."),
        })
    }
}

/// The body to store: without trailing whitespace, and not empty.
fn checked_body(body: &str) -> Result<&str> {
    let body = body.trim_end();
    if body.trim().is_empty() {
        return Err(CoreError::InvalidDraft {
            message: "Write something first: a draft can't be empty.".into(),
        });
    }
    Ok(body)
}

/// Whether a body holds a GitHub suggestion block.
fn has_suggestion(body: &str) -> bool {
    body.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("```suggestion") || line.starts_with("~~~suggestion")
    })
}

/// Suggestions replace new lines inside the diff, which is all GitHub can apply.
fn check_suggestion(anchor: &Anchor, body: &str) -> Result<()> {
    if !has_suggestion(body) {
        return Ok(());
    }
    let problem = match anchor.lines() {
        None => {
            "A suggestion replaces lines: select the lines to replace instead of the whole file."
        }
        Some(lines) if lines.side == DiffSide::Left => {
            "A suggestion replaces lines of the new code: select lines on the new side instead of removed ones."
        }
        Some(lines) if !lines.in_diff => {
            "GitHub can only apply suggestions to lines inside the diff, and this comment will post as a file comment. Remove the suggestion block, or comment on lines inside a hunk."
        }
        Some(_) => return Ok(()),
    };
    Err(CoreError::InvalidDraft {
        message: problem.into(),
    })
}

/// What a stored draft is, from its anchor and body.
fn kind_of(anchor: &Anchor, body: &str) -> DraftKind {
    match anchor.lines() {
        None => DraftKind::File,
        Some(lines) if lines.side == DiffSide::Right && lines.in_diff && has_suggestion(body) => {
            DraftKind::Suggestion
        }
        Some(lines) if lines.start < lines.end => DraftKind::Range,
        Some(_) => DraftKind::Line,
    }
}

/// A stored draft as the UI sees it.
pub(crate) struct StoredDraft {
    pub id: DraftId,
    pub repository_id: RepositoryId,
    pub number: u64,
    pub revision: u32,
    pub anchor: Anchor,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    /// The PR's pinned revision.
    pub pinned_revision: u32,
    pub general: bool,
    pub imported: bool,
}

impl From<StoredDraft> for Draft {
    fn from(stored: StoredDraft) -> Self {
        let lines = stored.anchor.lines();
        Draft {
            needs_triage: !stored.general && stored.revision != stored.pinned_revision,
            general: stored.general,
            imported: stored.imported,
            id: stored.id,
            repository_id: stored.repository_id,
            number: stored.number,
            kind: kind_of(&stored.anchor, &stored.body),
            path: stored.anchor.path().to_owned(),
            side: lines.map(|l| l.side),
            start_line: lines.map(|l| l.start),
            end_line: lines.map(|l| l.end),
            outside_diff: lines.is_some_and(|l| !l.in_diff),
            quote: lines.map(|l| l.text.clone()).unwrap_or_default(),
            revision: stored.revision,
            head_oid: stored.anchor.revision.head.clone(),
            body: stored.body,
            created_at: stored.created_at,
            updated_at: stored.updated_at,
            anchor: stored.anchor,
        }
    }
}

impl Draft {
    /// Where the draft was written, as markdown for a general PR comment: "`src/app.py` line 21
    /// (revision `a1b2c3d`)", "`src/app.py` old lines 30–31 (…)", or just the file.
    pub fn reference(&self) -> String {
        let lines = match (self.side, self.start_line, self.end_line) {
            (Some(side), Some(start), Some(end)) => {
                let range = if start == end {
                    format!(" line {end}")
                } else {
                    format!(" lines {start}–{end}")
                };
                match side {
                    DiffSide::Left => format!(" old{range}"),
                    DiffSide::Right => range,
                }
            }
            _ => String::new(),
        };
        let head: String = self.head_oid.chars().take(7).collect();
        format!("`{}`{lines} (revision `{head}`)", self.path)
    }
}

/// By path, file-level drafts first, then by last line (old side first on the same line), then
/// in the order they were written.
fn sort(drafts: &mut [Draft]) {
    drafts.sort_by(|a, b| {
        let key = |d: &Draft| {
            let line = match &d.anchor.subject {
                Subject::File => None,
                Subject::Lines(l) => Some((l.end, l.side == DiffSide::Right, l.start)),
            };
            (d.path.clone(), line, d.id)
        };
        key(a).cmp(&key(b))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_suggestion_blocks() {
        assert!(has_suggestion("```suggestion\nfixed()\n```"));
        assert!(has_suggestion(
            "Like this:\n\n  ```suggestion\nfixed()\n```"
        ));
        assert!(has_suggestion("~~~suggestion\nfixed()\n~~~"));
        assert!(!has_suggestion("```python\nfixed()\n```"));
        assert!(!has_suggestion("Use a suggestion here"));
    }

    #[test]
    fn bodies_lose_trailing_whitespace_and_must_say_something() {
        assert_eq!(checked_body("  Nice.\n\n").unwrap(), "  Nice.");
        assert!(matches!(
            checked_body(" \n\t"),
            Err(CoreError::InvalidDraft { .. })
        ));
    }
}
