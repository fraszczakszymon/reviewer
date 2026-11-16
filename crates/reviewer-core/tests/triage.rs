//! Re-anchoring drafts when the review moves to another revision, and triaging the ones that
//! can't be carried over (ticket 16), driven through the core service API against real fixture
//! repositories (rebases and force-pushes scripted with git) and the fake GitHub: carried,
//! probable and orphaned outcomes for line, range, suggestion, file-level and outside-diff
//! drafts; confirm, move, dismiss and convert; pausing and resuming; what publishing may send;
//! and the warning on merged or closed PRs with unpublished drafts.

mod support;

use reviewer_core::{
    Core, CoreError, Draft, DraftKind, DraftTarget, DraftTriage, ExcerptLine, MoveReport, NewDraft,
    PrState, RepositoryId, TriageAction, TriageDraft, TriageOutcome,
};
use reviewer_github::DiffSide;
use reviewer_testkit::{delete, write};
use support::review::sync_new_revision;
use support::scenario::Scenario;

use DiffSide::{Left, Right};

const APP: &str = "src/app.py";
const NOTES: &str = "docs/notes.md";
/// Added by the PR.
const EXTRA: &str = "src/extra.py";

const FETCH: [&str; 3] = [
    "def fetch(conn):",
    "    retry(conn)",
    "    return conn.read()",
];

/// `line N` for 1..=40, except line 38, which reads `LIMIT = 10` (a line outside the PR's diff
/// that fuzzy matching can't mistake for its neighbours), with some lines replaced by several
/// (or none).
fn app(replace: &[(u32, &[&str])]) -> String {
    let mut out = String::new();
    for n in 1..=40 {
        match replace.iter().find(|(at, _)| *at == n) {
            Some((_, lines)) => lines.iter().for_each(|line| {
                out.push_str(line);
                out.push('\n');
            }),
            None if n == 38 => out.push_str("LIMIT = 10\n"),
            None => out.push_str(&format!("line {n}\n")),
        }
    }
    out
}

/// The PR's `src/app.py`: line 20 becomes [`FETCH`] (new 20–22), old lines 30–31 go. Display
/// hunks: old 17–23 / new 17–25 and old 27–34 / new 29–34, so new line 38 (`LIMIT = 10`) is
/// outside the diff.
fn pr_app(fetch: &[&str]) -> String {
    app(&[(20, fetch), (30, &[]), (31, &[])])
}

/// A followed PR changing `src/app.py` and `docs/notes.md` and adding `src/extra.py`, with one
/// draft of every kind on its first revision.
struct Review {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
    line: Draft,
    range: Draft,
    suggestion: Draft,
    file: Draft,
    outside: Draft,
    removed: Draft,
    added_file: Draft,
}

impl Review {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base files",
            vec![
                write(APP, app(&[])),
                write(NOTES, "# Notes\n\nSome notes.\n"),
            ],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit(
            "feature",
            "fetch with retries",
            vec![
                write(APP, pr_app(&FETCH)),
                write(NOTES, "# Notes\n\nBetter notes.\n"),
                write(EXTRA, "def extra():\n    pass\n"),
            ],
        );
        let pr = s.fx.open_pr("feature", "main");
        s.publish_with(pr, |pr| pr.title("Fetch with retries"));
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        let create = |path: &str, target: DraftTarget, body: &str| {
            core.create_draft(
                id,
                pr,
                &NewDraft {
                    path: path.into(),
                    target,
                    body: body.into(),
                },
            )
            .expect("create the draft")
        };
        let line = create(APP, lines(Right, 21, 21), "Retry how often?");
        let range = create(APP, lines(Right, 20, 22), "Could this be shorter?");
        let suggestion = create(
            APP,
            lines(Right, 22, 22),
            "```suggestion\n    return conn.read_all()\n```",
        );
        let file = create(NOTES, DraftTarget::File, "Notes need a heading.");
        let outside = create(APP, lines(Right, 38, 38), "Why 10?");
        let removed = create(APP, lines(Left, 30, 31), "Why remove these?");
        let added_file = create(EXTRA, DraftTarget::File, "Is this used?");
        assert_eq!(suggestion.kind, DraftKind::Suggestion);
        assert!(outside.outside_diff);
        assert!(!line.needs_triage && !line.general);
        Self {
            s,
            core,
            id,
            pr,
            line,
            range,
            suggestion,
            file,
            outside,
            removed,
            added_file,
        }
    }

    /// The author force-pushes the PR's commit rewritten with `changes`.
    fn force_push(&self, changes: Vec<reviewer_testkit::Change>) {
        let head = self.s.fx.amend_pr(self.pr, changes);
        self.s.github.push(&self.s.repo.pr(self.pr), &head);
    }

    /// `main` gets `changes` and the author rebases the PR onto it.
    fn rebase_onto(&self, changes: Vec<reviewer_testkit::Change>) {
        self.s.fx.commit("main", "base work", changes);
        let head = self.s.fx.rebase_pr(self.pr);
        self.s.github.push(&self.s.repo.pr(self.pr), &head);
    }

    /// Syncs the new revision and moves the review to it.
    fn move_to_latest(&self) -> MoveReport {
        let revision = sync_new_revision(&self.core, self.pr);
        let report = self
            .core
            .move_to_revision(self.id, self.pr, revision)
            .expect("move");
        assert_eq!(report.to.number, revision);
        // Nothing reaches GitHub.
        assert!(self.s.github.writes().is_empty());
        report
    }

    fn get(&self, draft: &Draft) -> Draft {
        self.core.draft(draft.id).expect("the draft is still there")
    }

    fn triage(&self) -> DraftTriage {
        self.core.draft_triage(self.id, self.pr).expect("triage")
    }

    fn waiting(&self, draft: &Draft) -> TriageDraft {
        self.triage()
            .drafts
            .into_iter()
            .find(|waiting| waiting.draft.id == draft.id)
            .unwrap_or_else(|| panic!("draft {} doesn't wait for triage", draft.id))
    }

    fn resolve(&self, draft: &Draft, action: TriageAction) -> Result<Option<Draft>, CoreError> {
        self.core.resolve_draft(draft.id, &action)
    }

    fn pinned_head(&self) -> String {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .pinned_revision
            .head_oid
    }

    fn needing_triage(&self) -> u32 {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .drafts_needing_triage
    }
}

fn lines(side: DiffSide, start: u32, end: u32) -> DraftTarget {
    DraftTarget::Lines { side, start, end }
}

fn place(draft: &Draft) -> (Option<DiffSide>, Option<u32>, Option<u32>) {
    (draft.side, draft.start_line, draft.end_line)
}

fn at(side: DiffSide, start: u32, end: u32) -> (Option<DiffSide>, Option<u32>, Option<u32>) {
    (Some(side), Some(start), Some(end))
}

/// `(confidence, path, side, start, end, outside_diff)` of a probable draft's suggestion.
fn suggested(
    waiting: &TriageDraft,
) -> (u8, &str, Option<DiffSide>, Option<u32>, Option<u32>, bool) {
    match &waiting.outcome {
        TriageOutcome::Probable {
            confidence,
            suggestion,
        } => (
            *confidence,
            suggestion.path.as_str(),
            suggestion.side,
            suggestion.start_line,
            suggestion.end_line,
            suggestion.outside_diff,
        ),
        TriageOutcome::Orphaned => panic!("expected a probable draft: {waiting:#?}"),
    }
}

fn is_orphaned(waiting: &TriageDraft) -> bool {
    matches!(waiting.outcome, TriageOutcome::Orphaned)
}

fn excerpt(lines: &[ExcerptLine]) -> Vec<(u32, &str, bool)> {
    lines
        .iter()
        .map(|line| (line.number, line.text.as_str(), line.commented))
        .collect()
}

fn invalid(result: Result<Option<Draft>, CoreError>) -> String {
    match result {
        Err(CoreError::InvalidDraft { message }) => message,
        other => panic!("expected the action to be refused, got {other:?}"),
    }
}

#[test]
fn a_rebase_carries_every_kind_of_draft_over_silently() {
    let r = Review::new();
    // The base gains three lines at the top of the file; the PR is rebased onto it.
    r.rebase_onto(vec![write(
        APP,
        format!("import a\nimport b\nimport c\n{}", app(&[])),
    )]);
    let report = r.move_to_latest();
    assert_eq!(
        (
            report.drafts.carried,
            report.drafts.probable,
            report.drafts.orphaned,
            report.drafts.needs_triage
        ),
        (7, 0, 0, 0)
    );

    let head = r.pinned_head();
    for draft in [
        &r.line,
        &r.range,
        &r.suggestion,
        &r.file,
        &r.outside,
        &r.removed,
        &r.added_file,
    ] {
        let now = r.get(draft);
        assert!(!now.needs_triage, "{now:#?}");
        assert_eq!(now.revision, report.to.number);
        assert_eq!(now.head_oid, head);
        assert_eq!(now.kind, draft.kind);
        assert_eq!(now.quote, draft.quote, "the same lines");
        assert_eq!(now.body, draft.body);
    }
    // Every line moved down by the three new lines.
    assert_eq!(place(&r.get(&r.line)), at(Right, 24, 24));
    assert_eq!(place(&r.get(&r.range)), at(Right, 23, 25));
    assert_eq!(place(&r.get(&r.suggestion)), at(Right, 25, 25));
    assert_eq!(place(&r.get(&r.outside)), at(Right, 41, 41));
    assert!(r.get(&r.outside).outside_diff);
    assert_eq!(place(&r.get(&r.removed)), at(Left, 33, 34));
    assert_eq!(place(&r.get(&r.file)), (None, None, None));

    // Nothing to triage; everything can be published.
    let triage = r.triage();
    assert!(triage.drafts.is_empty());
    assert_eq!(
        (
            triage.summary.carried,
            triage.summary.probable,
            triage.summary.orphaned
        ),
        (7, 0, 0)
    );
    assert_eq!(
        triage.from_head_oid.as_deref(),
        Some(r.line.head_oid.as_str())
    );
    assert_eq!(r.needing_triage(), 0);
    assert_eq!(r.core.publishable_drafts(r.id, r.pr).unwrap().len(), 7);
}

#[test]
fn a_rebase_that_changes_what_surrounds_drafts_needs_triage() {
    let r = Review::new();
    // The base edits the line above `LIMIT = 10` and makes the PR's own change to the notes, so
    // once rebased the PR doesn't change the notes any more.
    r.rebase_onto(vec![
        write(APP, app(&[(37, &["line 37 tweaked"])])),
        write(NOTES, "# Notes\n\nBetter notes.\n"),
    ]);
    let report = r.move_to_latest();
    assert_eq!(
        (
            report.drafts.carried,
            report.drafts.probable,
            report.drafts.orphaned,
            report.drafts.needs_triage
        ),
        (5, 1, 1, 2)
    );
    // The PR's own lines are carried, unchanged.
    assert_eq!(place(&r.get(&r.line)), at(Right, 21, 21));
    assert_eq!(place(&r.get(&r.removed)), at(Left, 30, 31));
    assert!(!r.get(&r.added_file).needs_triage);

    // The outside-diff draft: its line is intact, what's above it changed.
    let outside = r.waiting(&r.outside);
    assert_eq!(
        suggested(&outside),
        (
            suggested(&outside).0,
            APP,
            Some(Right),
            Some(38),
            Some(38),
            true
        )
    );
    assert!(suggested(&outside).0 < 100);
    assert_eq!(
        outside.reason,
        "The commented lines are intact, but the code around them changed."
    );
    let old = outside.old_code.as_ref().unwrap();
    assert_eq!(old.head_oid, r.outside.head_oid);
    assert_eq!(
        excerpt(&old.lines),
        [
            (35, "line 35", false),
            (36, "line 36", false),
            (37, "line 37", false),
            (38, "LIMIT = 10", true),
            (39, "line 39", false),
            (40, "line 40", false),
        ]
    );
    let TriageOutcome::Probable { suggestion, .. } = &outside.outcome else {
        unreachable!()
    };
    let new = suggestion.code.as_ref().unwrap();
    assert_eq!(new.head_oid, r.pinned_head());
    assert_eq!(new.lines[2].text, "line 37 tweaked");

    // The notes draft: the file is fine, but the PR doesn't change it any more, so no review
    // comment can be attached to it.
    let file = r.waiting(&r.file);
    assert!(is_orphaned(&file));
    assert_eq!(file.old_code, None);
    assert_eq!(
        file.reason,
        "The PR doesn't change `docs/notes.md` any more, so a review comment can't be attached to it."
    );

    // Waiting drafts stay where they were written and are flagged.
    let waiting = r.get(&r.outside);
    assert!(waiting.needs_triage);
    assert_eq!(waiting.revision, r.outside.revision);
    assert_eq!(waiting.head_oid, r.outside.head_oid);
    assert_eq!(r.needing_triage(), 2);
    let triage = r.triage();
    assert_eq!(
        (
            triage.summary.carried,
            triage.summary.probable,
            triage.summary.orphaned
        ),
        (5, 1, 1)
    );
    assert_eq!(triage.head_oid, r.pinned_head());
}

#[test]
fn a_force_push_that_edits_the_lines_offers_suggestions_to_confirm_or_move() {
    let r = Review::new();
    r.force_push(vec![write(
        APP,
        app(&[
            (
                20,
                &[
                    "def fetch(conn):",
                    "    retry(conn, 3)",
                    "    return conn.read()",
                ],
            ),
            (30, &[]),
            (31, &[]),
            (39, &["line 39 edited"]),
        ]),
    )]);
    let report = r.move_to_latest();
    // The notes, the added file and the removed lines are carried; the rest are probable.
    assert_eq!(
        (
            report.drafts.carried,
            report.drafts.probable,
            report.drafts.orphaned
        ),
        (3, 4, 0)
    );
    assert!(!r.get(&r.file).needs_triage);
    assert!(!r.get(&r.removed).needs_triage);

    let line = r.waiting(&r.line);
    assert_eq!(line.reason, "The commented lines were edited.");
    let (confidence, _, side, start, end, outside_diff) = suggested(&line);
    assert!((40..100).contains(&confidence), "{confidence}");
    assert_eq!(
        (side, start, end, outside_diff),
        (Some(Right), Some(21), Some(21), false)
    );
    let range = r.waiting(&r.range);
    assert_eq!(suggested(&range).3, Some(20));
    assert_eq!(suggested(&range).4, Some(22));
    let suggestion = r.waiting(&r.suggestion);
    assert_eq!(
        suggestion.reason,
        "The change around the commented lines was reworked, but the lines themselves are intact."
    );
    assert_eq!(suggested(&suggestion).3, Some(22));
    // The edit below `LIMIT = 10` brings it into the diff.
    let outside = r.waiting(&r.outside);
    assert!(!suggested(&outside).5);

    // Probable drafts can't become PR comments: they have a place.
    assert!(
        invalid(r.resolve(&r.line, TriageAction::ConvertToPrComment))
            .starts_with("This draft has a suggested place")
    );

    // Confirm takes the suggestion: on the new revision, at the suggested lines.
    let confirmed = r.resolve(&r.line, TriageAction::Confirm).unwrap().unwrap();
    assert!(!confirmed.needs_triage);
    assert_eq!(confirmed.revision, report.to.number);
    assert_eq!(place(&confirmed), at(Right, 21, 21));
    assert_eq!(confirmed.quote, ["    retry(conn, 3)"]);
    assert_eq!(confirmed.body, r.line.body);
    // Once placed, there's nothing to confirm.
    assert!(
        invalid(r.resolve(&r.line, TriageAction::Confirm))
            .starts_with("This draft doesn't need triage")
    );
    let confirmed = r
        .resolve(&r.suggestion, TriageAction::Confirm)
        .unwrap()
        .unwrap();
    assert_eq!(confirmed.kind, DraftKind::Suggestion);

    // Move puts it on lines picked on the pinned revision instead.
    let moved = r
        .resolve(
            &r.range,
            TriageAction::MoveTo {
                path: APP.into(),
                target: lines(Right, 20, 21),
            },
        )
        .unwrap()
        .unwrap();
    assert!(!moved.needs_triage);
    assert_eq!(place(&moved), at(Right, 20, 21));
    assert_eq!(moved.quote, ["def fetch(conn):", "    retry(conn, 3)"]);
    assert_eq!(moved.head_oid, r.pinned_head());

    // Dismiss deletes it.
    assert_eq!(r.resolve(&r.outside, TriageAction::Dismiss).unwrap(), None);
    assert!(matches!(
        r.core.draft(r.outside.id),
        Err(CoreError::DraftNotFound { .. })
    ));

    let triage = r.triage();
    assert!(triage.drafts.is_empty());
    assert_eq!(r.needing_triage(), 0);
    assert_eq!(r.core.publishable_drafts(r.id, r.pr).unwrap().len(), 6);
    assert!(r.s.github.writes().is_empty());
}

#[test]
fn a_force_push_that_drops_the_lines_orphans_them_for_moving_dismissing_or_converting() {
    let r = Review::new();
    r.force_push(vec![
        write(
            APP,
            app(&[(20, &["line twenty"]), (30, &[]), (31, &[]), (38, &[])]),
        ),
        delete(EXTRA),
    ]);
    let report = r.move_to_latest();
    assert_eq!(
        (
            report.drafts.carried,
            report.drafts.probable,
            report.drafts.orphaned
        ),
        (2, 0, 5)
    );
    for draft in [&r.line, &r.range, &r.suggestion, &r.outside] {
        let waiting = r.waiting(draft);
        assert!(is_orphaned(&waiting), "{waiting:#?}");
        assert_eq!(waiting.reason, "The commented lines are gone.");
        assert!(waiting.old_code.is_some());
    }
    let added_file = r.waiting(&r.added_file);
    assert!(is_orphaned(&added_file));
    assert_eq!(added_file.reason, "`src/extra.py` isn't in this revision.");

    // There's no suggestion to confirm.
    assert!(
        invalid(r.resolve(&r.line, TriageAction::Confirm))
            .starts_with("There's no suggested place to confirm")
    );

    // Convert keeps it as a general PR comment: no longer waiting, not on any line, and
    // published into the summary with where it was written.
    let general = r
        .resolve(&r.line, TriageAction::ConvertToPrComment)
        .unwrap()
        .unwrap();
    assert!(general.general && !general.needs_triage);
    assert_eq!(
        general.revision, r.line.revision,
        "it keeps its original reference"
    );
    assert_eq!(
        general.reference(),
        format!("`{APP}` line 21 (revision `{}`)", &r.line.head_oid[..7])
    );
    assert!(
        invalid(r.resolve(&r.line, TriageAction::ConvertToPrComment))
            .starts_with("This draft is already a PR comment")
    );

    // Move: the reviewer picks where it goes now.
    let moved = r
        .resolve(
            &r.range,
            TriageAction::MoveTo {
                path: APP.into(),
                target: lines(Right, 20, 20),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(place(&moved), at(Right, 20, 20));
    assert_eq!(moved.quote, ["line twenty"]);
    // A suggestion can only move to new lines inside the diff.
    let refused = invalid(r.resolve(
        &r.suggestion,
        TriageAction::MoveTo {
            path: APP.into(),
            target: lines(Right, 5, 5),
        },
    ));
    assert!(
        refused.starts_with("GitHub can only apply suggestions"),
        "{refused}"
    );
    assert!(
        r.get(&r.suggestion).needs_triage,
        "a refused move changes nothing"
    );
    assert_eq!(
        r.resolve(&r.suggestion, TriageAction::Dismiss).unwrap(),
        None
    );
    r.resolve(&r.outside, TriageAction::ConvertToPrComment)
        .unwrap();
    r.resolve(&r.added_file, TriageAction::Dismiss).unwrap();

    assert!(r.triage().drafts.is_empty());
    assert_eq!(r.needing_triage(), 0);
    let publishable = r.core.publishable_drafts(r.id, r.pr).unwrap();
    assert_eq!(publishable.len(), 5);
    assert_eq!(publishable.iter().filter(|d| d.general).count(), 2);
}

#[test]
fn triage_can_pause_and_resume_and_waiting_drafts_are_never_published() {
    let r = Review::new();
    r.force_push(vec![write(APP, pr_app(&["line twenty"]))]);
    r.move_to_latest();
    let waiting = r.triage().drafts.len();
    assert_eq!(waiting, 3, "the line, range and suggestion drafts");

    // One decision, then a pause (a restart, even): the rest still wait.
    r.resolve(&r.line, TriageAction::Dismiss).unwrap();
    let core = r.s.open_core();
    let triage = core.draft_triage(r.id, r.pr).unwrap();
    assert_eq!(triage.drafts.len(), 2);
    assert_eq!(triage.summary.carried, 4);
    assert_eq!(triage.summary.orphaned, 2);
    let followed = core.followed_pull_request(r.id, r.pr).unwrap();
    assert_eq!((followed.drafts, followed.drafts_needing_triage), (6, 2));

    // Drafts waiting for triage are flagged and left out of what publishing sends.
    let drafts = core.pull_request_drafts(r.id, r.pr).unwrap();
    let flagged: Vec<_> = drafts
        .iter()
        .filter(|d| d.needs_triage)
        .map(|d| d.id)
        .collect();
    assert_eq!(flagged.len(), 2);
    let publishable = core.publishable_drafts(r.id, r.pr).unwrap();
    assert_eq!(publishable.len(), 4);
    assert!(publishable.iter().all(|draft| !flagged.contains(&draft.id)));
}

#[test]
fn moving_again_before_triage_re_anchors_the_waiting_drafts_from_where_they_were_written() {
    let r = Review::new();
    let original = r.s.fx.pr_head(r.pr);
    r.force_push(vec![write(APP, pr_app(&["line twenty"]))]);
    r.move_to_latest();
    assert_eq!(r.needing_triage(), 3);

    // The author changes their mind and force-pushes the original commit back.
    r.s.fx.force_push_pr(r.pr, &original);
    r.s.github.push(&r.s.repo.pr(r.pr), &original);
    let report = r.move_to_latest();
    assert_eq!(
        (report.drafts.carried, report.drafts.needs_triage),
        (7, 0),
        "the waiting drafts and the ones carried before"
    );
    assert_eq!(place(&r.get(&r.line)), at(Right, 21, 21));
    assert_eq!(r.get(&r.line).revision, report.to.number);
    assert!(r.triage().drafts.is_empty());
}

#[test]
fn merged_or_closed_prs_with_unpublished_drafts_warn() {
    let r = Review::new();
    let followed = r.core.followed_pull_request(r.id, r.pr).unwrap();
    assert_eq!(followed.drafts, 7);
    assert!(!followed.unpublished_drafts_warning, "open PRs don't warn");

    // A second PR, without drafts.
    r.s.fx.create_branch("other", "main");
    r.s.fx
        .commit("other", "other", vec![write("src/other.py", "other\n")]);
    let other = r.s.fx.open_pr("other", "main");
    r.s.publish(other);
    r.core.follow_pull_request(r.id, other).unwrap();

    r.s.fx.squash_merge_pr(r.pr);
    r.s.github.merge(&r.s.repo.pr(r.pr));
    r.s.fx.close_pr(other);
    r.s.github.close(&r.s.repo.pr(other));
    // Merged and closed just now: a day later, the closed one is unfollowed (see `sync`).
    r.core
        .sync_followed_pull_requests_at(support::fake_github_day())
        .unwrap();

    let merged = r.core.followed_pull_request(r.id, r.pr).unwrap();
    assert_eq!(merged.state, PrState::Merged);
    assert!(merged.unpublished_drafts_warning);
    let closed = r.core.followed_pull_request(r.id, other).unwrap();
    assert_eq!(closed.state, PrState::Closed);
    assert!(!closed.unpublished_drafts_warning, "nothing to lose");

    // The warning goes with the drafts.
    for draft in r.core.pull_request_drafts(r.id, r.pr).unwrap() {
        r.core.delete_draft(draft.id).unwrap();
    }
    let merged = r.core.followed_pull_request(r.id, r.pr).unwrap();
    assert_eq!(merged.drafts, 0);
    assert!(!merged.unpublished_drafts_warning);
}
