//! Re-anchoring drafts and triaging the ones that can't be carried over (spec: user stories 13,
//! 59–63; Implementation Decisions › Anchor engine; ticket 16).
//!
//! - **When.** Moving a review to another revision ([`Core::move_to_revision`]) re-anchors every
//!   draft of the PR that isn't on that revision (and isn't a general PR comment) with the engine
//!   that places review threads (`reviewer_anchor::reanchor_all`), reading the new revision's
//!   texts the way thread placement does.
//! - **Carried** drafts get their new anchor and revision at once, without asking. A carried
//!   anchor whose file left the PR's diff can't hold a review thread any more, so such a draft is
//!   orphaned instead (as a thread there would be outdated).
//! - **Probable** drafts store the suggestion (its anchor, confidence and reason); **orphaned**
//!   drafts store why. Both keep the anchor they were written at: [`Draft::needs_triage`] until
//!   the reviewer resolves them, and they are never published meanwhile.
//! - **Triage** ([`Core::draft_triage`]) lists them with their old code (the lines around the
//!   anchor, on the revision it was written on) and, for probable ones, the suggested place and
//!   its code. [`Core::resolve_draft`] confirms the suggestion (probable only), moves the draft to
//!   lines picked on the pinned revision, dismisses (deletes) it, or turns it into a general PR
//!   comment (orphaned only). Triage can stop at any point and resume later: what's left waits.
//! - **Catching up.** A draft that needs triage but has nothing stored for the pinned revision
//!   (re-anchoring failed during the move, or the draft predates re-anchoring) is re-anchored
//!   when triage opens.
//! - Writes are guarded by the pinned revision, so nothing computed for one revision lands after
//!   the review moved on.

use reviewer_anchor::{
    Anchor, DiffSide, OrphanReason, ProbableReason, Reanchored, Suggestion, reanchor_all,
    texts_needed,
};
use serde::{Deserialize, Serialize};

use super::{Draft, DraftId, DraftTarget, check_suggestion, store};
use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::RevisionInfo;
use crate::registry::RepositoryId;

/// Counts a followed PR's drafts, for [`crate::FollowedPr::drafts`] (`f` is the followed PR).
pub(crate) const DRAFT_COUNT_SQL: &str =
    "(SELECT COUNT(*) FROM drafts x WHERE x.followed_pr_id = f.id)";

/// Counts a followed PR's drafts that need triage, for
/// [`crate::FollowedPr::drafts_needing_triage`] (`f` is the followed PR).
pub(crate) const NEEDS_TRIAGE_COUNT_SQL: &str = "(SELECT COUNT(*) FROM drafts x
      WHERE x.followed_pr_id = f.id AND x.general = 0 AND x.revision <> f.pinned_revision)";

/// What re-anchoring a PR's drafts did, for the move summary ("5 drafts carried over
/// automatically · 3 drafts need your attention").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftsReanchored {
    /// Moved to the new revision without asking.
    pub carried: u32,
    /// Found nearby: a suggested place waits for confirmation.
    pub probable: u32,
    /// No place found.
    pub orphaned: u32,
    /// Drafts that need triage now: the probable and orphaned ones, plus any that couldn't be
    /// re-anchored at all (opening triage tries them again).
    pub needs_triage: u32,
}

/// A followed PR's drafts that need triage, for the triage flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftTriage {
    pub repository_id: RepositoryId,
    pub number: u64,
    /// The pinned revision the drafts are re-anchored onto: its number (internal) and head
    /// commit, which the UI names it by.
    pub revision: u32,
    pub head_oid: String,
    /// The head commit of the revision the last move left, when drafts were re-anchored by a move
    /// onto the pinned revision.
    pub from_head_oid: Option<String>,
    pub summary: TriageSummary,
    /// Every draft waiting for triage, in file and line order.
    pub drafts: Vec<TriageDraft>,
}

/// Counts for the top of the triage flow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageSummary {
    /// Carried over automatically onto the pinned revision (by the last move, and any catching
    /// up since).
    pub carried: u32,
    /// Waiting, with a suggested place.
    pub probable: u32,
    /// Waiting, with no place found.
    pub orphaned: u32,
}

/// One draft waiting for triage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageDraft {
    /// Still where it was written ([`Draft::head_oid`] names that revision).
    pub draft: Draft,
    pub outcome: TriageOutcome,
    /// Why it wasn't carried over, for the reviewer ("The commented lines were edited.").
    pub reason: String,
    /// The commented lines and the lines around them, on the revision the draft was written on;
    /// `None` for a file-level draft.
    pub old_code: Option<CodeExcerpt>,
}

/// What re-anchoring found for a draft that wasn't carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TriageOutcome {
    /// Found nearby but not certain: confirm, move or dismiss.
    #[serde(rename_all = "camelCase")]
    Probable {
        /// Percent, below 100.
        confidence: u8,
        suggestion: SuggestedPlace,
    },
    /// No place found (the lines are gone, or the file is): move, dismiss, or convert to a
    /// general PR comment.
    Orphaned,
}

/// Where a probable draft would go on the pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedPlace {
    /// The file, as [`crate::DiffFile::path`] names it.
    pub path: String,
    /// `None` for a file-level place.
    pub side: Option<DiffSide>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// Outside the diff: the draft would post as a file comment.
    pub outside_diff: bool,
    /// The suggested lines and the lines around them; `None` for a file-level place.
    pub code: Option<CodeExcerpt>,
}

/// A few lines of one side of a file at one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeExcerpt {
    /// The file's path on that side.
    pub path: String,
    pub side: DiffSide,
    /// The head commit of the revision the lines are from.
    pub head_oid: String,
    pub lines: Vec<ExcerptLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcerptLine {
    /// 1-based, on the excerpt's side.
    pub number: u32,
    pub text: String,
    /// One of the commented (or suggested) lines, not context.
    pub commented: bool,
}

/// How the reviewer resolves a draft in triage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum TriageAction {
    /// Take the suggested place (probable drafts only).
    Confirm,
    /// Put the draft on lines (or the whole file) of the pinned revision, captured there afresh,
    /// as a new draft would be.
    #[serde(rename_all = "camelCase")]
    MoveTo { path: String, target: DraftTarget },
    /// Delete the draft.
    Dismiss,
    /// Keep it as a general PR comment, appended to the review summary when published with its
    /// original file and line reference (orphaned drafts only).
    ConvertToPrComment,
}

/// What re-anchoring found for a draft that wasn't carried, as stored (`drafts.triage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Pending {
    Probable(Box<Suggestion>),
    Orphaned(Orphan),
}

/// Why a draft can't be placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Orphan {
    FileDeleted,
    FileNotFound,
    LinesNotFound,
    TextUnavailable,
    PositionUnknown,
    /// Found, but the PR's diff doesn't change the file any more: no review thread can hold it.
    FileNotInDiff,
}

/// A draft's outcome on the new revision.
enum Outcome {
    Carried(Box<Anchor>),
    Pending(Pending),
}

impl Core {
    /// A followed PR's drafts that need triage, with the summary of the last re-anchoring (see
    /// the module docs). Drafts that need triage but were never re-anchored onto the pinned
    /// revision are re-anchored first. Works offline.
    pub fn draft_triage(&self, repository_id: RepositoryId, number: u64) -> Result<DraftTriage> {
        let pinned = self
            .followed_pull_request(repository_id, number)?
            .pinned_revision;
        self.catch_up_drafts(repository_id, number, &pinned)?;

        let mut drafts = Vec::new();
        for draft in self.pull_request_drafts(repository_id, number)? {
            if !draft.needs_triage {
                continue;
            }
            match self.store.with(|conn| store::pending(conn, draft.id))? {
                Some((revision, pending)) if revision == pinned.number => {
                    drafts.push(triage_draft(draft, pending));
                }
                // Moved meanwhile: the next look catches up.
                _ => {}
            }
        }

        let last = self
            .store
            .with(|conn| store::last_reanchoring(conn, repository_id, number))?;
        let (carried, from) = match last {
            Some((from, to, carried)) if to == pinned.number => (carried, from),
            _ => (0, None),
        };
        let from_head_oid = match from {
            Some(from) => self
                .pull_request_revisions(repository_id, number)?
                .into_iter()
                .find(|info| info.number == from)
                .map(|info| info.head_oid),
            None => None,
        };
        let count = |orphaned: bool| {
            drafts
                .iter()
                .filter(|d| matches!(d.outcome, TriageOutcome::Orphaned) == orphaned)
                .count() as u32
        };
        Ok(DraftTriage {
            repository_id,
            number,
            revision: pinned.number,
            head_oid: pinned.head_oid,
            from_head_oid,
            summary: TriageSummary {
                carried,
                probable: count(false),
                orphaned: count(true),
            },
            drafts,
        })
    }

    /// Resolves a draft in triage (see [`TriageAction`]). Returns the draft as it is now, or
    /// `None` once dismissed. Works offline.
    pub fn resolve_draft(&self, id: DraftId, action: &TriageAction) -> Result<Option<Draft>> {
        let draft = self.draft(id)?;
        let pinned = self
            .followed_pull_request(draft.repository_id, draft.number)?
            .pinned_revision;
        let written = match action {
            TriageAction::Dismiss => {
                self.delete_draft(id)?;
                return Ok(None);
            }
            TriageAction::Confirm => {
                let Some(Pending::Probable(suggestion)) = self.pending_on(&draft, &pinned)? else {
                    return Err(cannot_confirm(&draft));
                };
                check_suggestion(&suggestion.anchor, &draft.body)?;
                self.store.with(|conn| {
                    store::set_anchor(
                        conn,
                        id,
                        Some(draft.revision),
                        pinned.number,
                        &suggestion.anchor,
                    )
                })?
            }
            TriageAction::MoveTo { path, target } => {
                let anchor = self.capture_anchor(draft.repository_id, &pinned, path, *target)?;
                check_suggestion(&anchor, &draft.body)?;
                self.store
                    .with(|conn| store::set_anchor(conn, id, None, pinned.number, &anchor))?
            }
            TriageAction::ConvertToPrComment => {
                let Some(Pending::Orphaned(_)) = self.pending_on(&draft, &pinned)? else {
                    return Err(cannot_convert(&draft));
                };
                self.store
                    .with(|conn| store::set_general(conn, id, pinned.number))?
            }
        };
        if !written {
            // Deleted, or the review moved to another revision while this was being worked out.
            self.draft(id)?;
            return Err(CoreError::InvalidDraft {
                message: "The review moved to another revision meanwhile. Look at the draft again before deciding.".into(),
            });
        }
        self.draft(id).map(Some)
    }

    /// The drafts publishing sends (ticket 17): every draft of the PR except those waiting for
    /// triage. Line and file drafts are on the pinned revision; general ones
    /// ([`Draft::general`]) go into the review summary.
    pub fn publishable_drafts(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<Vec<Draft>> {
        Ok(self
            .pull_request_drafts(repository_id, number)?
            .into_iter()
            .filter(|draft| !draft.needs_triage)
            .collect())
    }

    /// **Move hook** (from [`Core::pinned_revision_moved`]): re-anchors the PR's drafts onto `to`
    /// after the review moved there from `from`. Best effort: the move stands either way, and
    /// drafts that couldn't be re-anchored need triage (opening it tries again).
    pub(crate) fn reanchor_drafts_after_move(
        &self,
        repository_id: RepositoryId,
        number: u64,
        from: &RevisionInfo,
        to: &RevisionInfo,
    ) -> DraftsReanchored {
        let Ok(drafts) = self.pull_request_drafts(repository_id, number) else {
            return DraftsReanchored::default();
        };
        let moving: Vec<Draft> = drafts
            .into_iter()
            .filter(|draft| !draft.general && draft.revision != to.number)
            .collect();
        if moving.is_empty() {
            return DraftsReanchored::default();
        }
        self.reanchor_drafts(repository_id, number, to, &moving, Some(from.number))
            .unwrap_or(DraftsReanchored {
                needs_triage: moving.len() as u32,
                ..DraftsReanchored::default()
            })
    }

    /// Re-anchors the PR's drafts that need triage but have nothing stored for `pinned`.
    fn catch_up_drafts(
        &self,
        repository_id: RepositoryId,
        number: u64,
        pinned: &RevisionInfo,
    ) -> Result<()> {
        let mut stale = Vec::new();
        for draft in self.pull_request_drafts(repository_id, number)? {
            if !draft.needs_triage {
                continue;
            }
            let fresh = matches!(
                self.store.with(|conn| store::pending(conn, draft.id))?,
                Some((revision, _)) if revision == pinned.number
            );
            if !fresh {
                stale.push(draft);
            }
        }
        if !stale.is_empty() {
            self.reanchor_drafts(repository_id, number, pinned, &stale, None)?;
        }
        Ok(())
    }

    /// What is stored for a draft waiting for triage on `pinned`, catching up first if nothing
    /// is. `None` for a draft that doesn't need triage.
    fn pending_on(&self, draft: &Draft, pinned: &RevisionInfo) -> Result<Option<Pending>> {
        if !draft.needs_triage {
            return Ok(None);
        }
        let stored = || -> Result<Option<Pending>> {
            Ok(self
                .store
                .with(|conn| store::pending(conn, draft.id))?
                .filter(|(revision, _)| *revision == pinned.number)
                .map(|(_, pending)| pending))
        };
        if let Some(pending) = stored()? {
            return Ok(Some(pending));
        }
        self.catch_up_drafts(draft.repository_id, draft.number, pinned)?;
        stored()
    }

    /// Re-anchors `drafts` onto the PR's pinned revision `target` and stores the outcomes:
    /// carried drafts move, the others wait for triage. `from` is the revision a move left (the
    /// record of a catch-up has none).
    pub(crate) fn reanchor_drafts(
        &self,
        repository_id: RepositoryId,
        number: u64,
        target: &RevisionInfo,
        drafts: &[Draft],
        from: Option<u32>,
    ) -> Result<DraftsReanchored> {
        let repo = self.open_git_repo(repository_id)?;
        let mut loaded = self.load_revision(repository_id, target)?;
        let requests = texts_needed(&loaded.diff.files, drafts.iter().map(|draft| &draft.anchor));
        loaded.read(&repo, requests)?;
        let results = reanchor_all(
            drafts.iter().map(|draft| (draft, &draft.anchor)),
            &loaded.view(),
        )
        .results;
        let outcomes: Vec<(&Draft, Outcome)> = results
            .into_iter()
            .map(|(draft, found)| (draft, outcome(&draft.anchor, found)))
            .collect();

        self.store.with(|conn| {
            let tx = conn.transaction()?;
            let mut counts = DraftsReanchored::default();
            for (draft, outcome) in &outcomes {
                match outcome {
                    Outcome::Carried(anchor) => {
                        if store::set_anchor(
                            &tx,
                            draft.id,
                            Some(draft.revision),
                            target.number,
                            anchor,
                        )? {
                            counts.carried += 1;
                        }
                    }
                    Outcome::Pending(pending) => {
                        if store::set_pending(
                            &tx,
                            draft.id,
                            draft.revision,
                            target.number,
                            pending,
                        )? {
                            match pending {
                                Pending::Probable(_) => counts.probable += 1,
                                Pending::Orphaned(_) => counts.orphaned += 1,
                            }
                        }
                    }
                }
            }
            counts.needs_triage = counts.probable + counts.orphaned;
            store::record_reanchoring(&tx, repository_id, number, from, target.number, &counts)?;
            tx.commit()?;
            Ok(counts)
        })
    }
}

/// A draft's outcome on the new revision. A draft whose file was in the diff and isn't any more
/// can't be posted as a review thread there, so it is orphaned wherever its lines are.
fn outcome(original: &Anchor, found: Reanchored) -> Outcome {
    let left_the_diff = |anchor: &Anchor| original.file_in_diff && !anchor.file_in_diff;
    match found {
        Reanchored::Carried(anchor) if left_the_diff(&anchor) => {
            Outcome::Pending(Pending::Orphaned(Orphan::FileNotInDiff))
        }
        Reanchored::Carried(anchor) => Outcome::Carried(Box::new(anchor)),
        Reanchored::Probable(suggestion) if left_the_diff(&suggestion.anchor) => {
            Outcome::Pending(Pending::Orphaned(Orphan::FileNotInDiff))
        }
        Reanchored::Probable(suggestion) => {
            Outcome::Pending(Pending::Probable(Box::new(suggestion)))
        }
        Reanchored::Orphaned(reason) => Outcome::Pending(Pending::Orphaned(reason.into())),
    }
}

fn triage_draft(draft: Draft, pending: Pending) -> TriageDraft {
    let old_code = excerpt(&draft.anchor);
    let (outcome, reason) = match pending {
        Pending::Probable(suggestion) => (
            TriageOutcome::Probable {
                confidence: suggestion.confidence,
                suggestion: suggested_place(&suggestion.anchor),
            },
            probable_reason(suggestion.reason),
        ),
        Pending::Orphaned(orphan) => (TriageOutcome::Orphaned, orphan_reason(orphan, &draft.path)),
    };
    TriageDraft {
        draft,
        outcome,
        reason,
        old_code,
    }
}

fn suggested_place(anchor: &Anchor) -> SuggestedPlace {
    let lines = anchor.lines();
    SuggestedPlace {
        path: anchor.path().to_owned(),
        side: lines.map(|l| l.side),
        start_line: lines.map(|l| l.start),
        end_line: lines.map(|l| l.end),
        outside_diff: lines.is_some_and(|l| !l.in_diff),
        code: excerpt(anchor),
    }
}

/// An anchor's lines with what surrounds them, numbered (the anchor holds them contiguously).
fn excerpt(anchor: &Anchor) -> Option<CodeExcerpt> {
    let lines = anchor.lines()?;
    let path = match lines.side {
        DiffSide::Left => anchor.old_path.as_deref(),
        DiffSide::Right => anchor.new_path.as_deref(),
    }
    .unwrap_or(anchor.path())
    .to_owned();
    let line = |number: u32, text: &String, commented: bool| ExcerptLine {
        number,
        text: text.clone(),
        commented,
    };
    let first = lines.start.saturating_sub(lines.before.len() as u32);
    let excerpt = (lines
        .before
        .iter()
        .zip(first..)
        .map(|(t, n)| line(n, t, false)))
    .chain(
        lines
            .text
            .iter()
            .zip(lines.start..)
            .map(|(t, n)| line(n, t, true)),
    )
    .chain(
        lines
            .after
            .iter()
            .zip(lines.end + 1..)
            .map(|(t, n)| line(n, t, false)),
    )
    .collect();
    Some(CodeExcerpt {
        path,
        side: lines.side,
        head_oid: anchor.revision.head.clone(),
        lines: excerpt,
    })
}

fn probable_reason(reason: ProbableReason) -> String {
    match reason {
        ProbableReason::PartiallyFound { found, total } => {
            format!("Only {found} of the {total} commented lines are still there.")
        }
        ProbableReason::LinesEdited => "The commented lines were edited.".into(),
        ProbableReason::WhitespaceChanged => {
            "Only whitespace changed in the commented lines.".into()
        }
        ProbableReason::Ambiguous { candidates } => format!(
            "The same lines appear in {candidates} places; this is the one nearest to where they were."
        ),
        ProbableReason::BlockChanged => {
            "The change around the commented lines was reworked, but the lines themselves are intact.".into()
        }
        ProbableReason::ContextChanged => {
            "The commented lines are intact, but the code around them changed.".into()
        }
    }
}

fn orphan_reason(orphan: Orphan, path: &str) -> String {
    match orphan {
        Orphan::FileDeleted => format!("This revision deletes `{path}`."),
        Orphan::FileNotFound => format!("`{path}` isn't in this revision."),
        Orphan::LinesNotFound => "The commented lines are gone.".into(),
        Orphan::TextUnavailable => format!("`{path}` can't be searched: it isn't text."),
        Orphan::PositionUnknown => "Where the draft was can't be worked out.".into(),
        Orphan::FileNotInDiff => format!(
            "The PR doesn't change `{path}` any more, so a review comment can't be attached to it."
        ),
    }
}

fn cannot_confirm(draft: &Draft) -> CoreError {
    let message = if draft.needs_triage {
        "There's no suggested place to confirm for this draft: move it, dismiss it, or turn it into a PR comment."
    } else {
        "This draft doesn't need triage: it's already on the revision you're reviewing."
    };
    CoreError::InvalidDraft {
        message: message.into(),
    }
}

fn cannot_convert(draft: &Draft) -> CoreError {
    let message = if draft.general {
        "This draft is already a PR comment."
    } else if draft.needs_triage {
        "This draft has a suggested place: confirm it, move it or dismiss it. Only a draft whose lines are gone becomes a PR comment."
    } else {
        "Only a draft whose lines are gone becomes a PR comment; this one is placed on the revision you're reviewing."
    };
    CoreError::InvalidDraft {
        message: message.into(),
    }
}

impl From<OrphanReason> for Orphan {
    fn from(reason: OrphanReason) -> Self {
        match reason {
            OrphanReason::FileDeleted => Orphan::FileDeleted,
            OrphanReason::FileNotFound => Orphan::FileNotFound,
            OrphanReason::LinesNotFound => Orphan::LinesNotFound,
            OrphanReason::TextUnavailable => Orphan::TextUnavailable,
            OrphanReason::PositionUnknown => Orphan::PositionUnknown,
        }
    }
}
