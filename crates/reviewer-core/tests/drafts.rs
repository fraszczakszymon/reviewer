//! Local drafts on followed PRs, driven through the core service API against real fixture
//! repositories and the fake GitHub: every kind of draft with its stored anchor, editing and
//! deleting, surviving a restart, the list across PRs, and what unfollowing does.

mod support;

use reviewer_anchor::{BlockRef, DiffSide, Subject};
use reviewer_core::{
    BlockId, Core, CoreError, Draft, DraftKind, DraftTarget, NewDraft, PrState, RepositoryId,
};
use reviewer_github::ThreadAnchor;
use reviewer_testkit::{numbered_lines, write};
use support::scenario::Scenario;

use DiffSide::{Left, Right};

const APP: &str = "src/app.py";
const NOTES: &str = "docs/notes.md";

/// What the PR puts in place of line 20 of `src/app.py` (new lines 20–22).
const FETCH: [&str; 3] = [
    "def fetch(conn):",
    "    retry(conn)",
    "    return conn.read()",
];

/// `src/app.py` before the PR: 40 numbered lines.
fn app_before() -> String {
    numbered_lines("line", 1..=40)
}

/// The PR's `src/app.py`: line 20 becomes [`FETCH`] and lines 30–31 are removed, so new lines
/// 20–22 are added, old lines 30–31 removed, and new lines 32–40 read the same as old ones.
/// Two display hunks: old 17–23 / new 17–25, and old 27–34 / new 29–34.
fn app_after() -> String {
    let mut out = String::new();
    for n in 1..=40 {
        match n {
            20 => FETCH.iter().for_each(|line| {
                out.push_str(line);
                out.push('\n');
            }),
            30 | 31 => {}
            _ => out.push_str(&format!("line {n}\n")),
        }
    }
    out
}

/// A followed PR changing `src/app.py` and `docs/notes.md`.
struct Review {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
}

impl Review {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base files",
            vec![
                write(APP, app_before()),
                write(NOTES, "# Notes\n\nSome notes.\n"),
            ],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit(
            "feature",
            "fetch with retries",
            vec![
                write(APP, app_after()),
                write(NOTES, "# Notes\n\nBetter notes.\n"),
            ],
        );
        let pr = s.fx.open_pr("feature", "main");
        s.publish_with(pr, |pr| pr.title("Fetch with retries"));
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        Self { s, core, id, pr }
    }

    fn create(&self, path: &str, target: DraftTarget, body: &str) -> Result<Draft, CoreError> {
        self.core.create_draft(
            self.id,
            self.pr,
            &NewDraft {
                path: path.into(),
                target,
                body: body.into(),
            },
        )
    }

    fn draft(&self, path: &str, target: DraftTarget, body: &str) -> Draft {
        self.create(path, target, body).expect("create the draft")
    }

    fn drafts(&self) -> Vec<Draft> {
        self.core.pull_request_drafts(self.id, self.pr).unwrap()
    }

    fn pinned_head(&self) -> String {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .pinned_revision
            .head_oid
    }

    /// The identities of a file's change blocks on the pinned revision, in diff order.
    fn blocks(&self, path: &str) -> Vec<BlockId> {
        let revision = self.core.pinned_revision(self.id, self.pr).unwrap();
        let view = self.core.diff_revision(self.id, &revision).unwrap();
        let file = view.files.iter().find(|file| file.path == path).unwrap();
        file.blocks.iter().map(|block| block.id.clone()).collect()
    }
}

fn lines(side: DiffSide, start: u32, end: u32) -> DraftTarget {
    DraftTarget::Lines { side, start, end }
}

fn line(side: DiffSide, line: u32) -> DraftTarget {
    lines(side, line, line)
}

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

fn invalid(result: Result<Draft, CoreError>) -> String {
    match result {
        Err(CoreError::InvalidDraft { message }) => message,
        other => panic!("expected an invalid draft, got {other:?}"),
    }
}

#[test]
fn a_line_draft_stores_its_anchor() {
    let r = Review::new();
    let draft = r.draft(APP, line(Right, 21), "Why retry here?");

    assert_eq!(draft.kind, DraftKind::Line);
    assert_eq!(draft.number, r.pr);
    assert_eq!(draft.body, "Why retry here?");
    assert_eq!(draft.path, APP);
    assert_eq!(
        (draft.side, draft.start_line, draft.end_line),
        (Some(Right), Some(21), Some(21))
    );
    assert!(!draft.outside_diff);
    assert_eq!(draft.quote, strings(&["    retry(conn)"]));
    assert_eq!(draft.revision, 1);
    assert_eq!(draft.head_oid, r.pinned_head());

    let anchor = &draft.anchor;
    assert_eq!(anchor.revision.head, r.pinned_head());
    assert_eq!(anchor.revision.id, "1");
    assert_eq!(anchor.old_path.as_deref(), Some(APP));
    assert_eq!(anchor.new_path.as_deref(), Some(APP));
    assert!(anchor.file_in_diff);
    let anchored = anchor.lines().expect("a line anchor");
    assert_eq!(
        (anchored.side, anchored.start, anchored.end),
        (Right, 21, 21)
    );
    assert_eq!(anchored.text, strings(&["    retry(conn)"]));
    assert_eq!(
        anchored.before,
        strings(&["line 18", "line 19", "def fetch(conn):"])
    );
    assert_eq!(
        anchored.after,
        strings(&["    return conn.read()", "line 21", "line 22"])
    );
    assert_eq!(
        anchored.block,
        Some(BlockRef {
            id: r.blocks(APP)[0].clone(),
            start: 20
        }),
        "the containing change block, where it starts on the new side"
    );
    assert!(anchored.in_diff);
    assert_eq!(
        anchor.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 21,
            side: Right,
            start: None
        })
    );
}

#[test]
fn a_range_on_the_left_side_stores_the_removed_lines() {
    let r = Review::new();
    let draft = r.draft(APP, lines(Left, 30, 31), "Who still calls these?");

    assert_eq!(draft.kind, DraftKind::Range);
    assert_eq!(
        (draft.side, draft.start_line, draft.end_line),
        (Some(Left), Some(30), Some(31))
    );
    assert_eq!(draft.quote, strings(&["line 30", "line 31"]));
    assert!(!draft.outside_diff);

    let anchored = draft.anchor.lines().unwrap();
    assert_eq!(
        (anchored.side, anchored.start, anchored.end),
        (Left, 30, 31)
    );
    assert_eq!(anchored.text, strings(&["line 30", "line 31"]));
    assert_eq!(anchored.before, strings(&["line 27", "line 28", "line 29"]));
    assert_eq!(anchored.after, strings(&["line 32", "line 33", "line 34"]));
    assert_eq!(
        anchored.block,
        Some(BlockRef {
            id: r.blocks(APP)[1].clone(),
            start: 30
        })
    );
    assert!(anchored.in_diff);
    assert_eq!(
        draft.anchor.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 31,
            side: Left,
            start: Some(reviewer_github::LineStart {
                line: 30,
                side: Left
            }),
        })
    );

    // A left range may take in context lines around the removed ones.
    let wider = r.draft(APP, lines(Left, 28, 31), "And these?");
    let wider = wider.anchor.lines().unwrap();
    assert_eq!(
        wider.text,
        strings(&["line 28", "line 29", "line 30", "line 31"])
    );
    assert_eq!(wider.block.as_ref().map(|b| b.start), Some(30));
    assert!(wider.in_diff);
}

#[test]
fn a_suggestion_replaces_new_lines() {
    let r = Review::new();
    let body = "Pass the retries through:\n\n```suggestion\ndef fetch(conn, retries=3):\n    retry(conn, retries)\n    return conn.read()\n```\n";
    let draft = r.draft(APP, lines(Right, 20, 22), body);

    assert_eq!(draft.kind, DraftKind::Suggestion);
    assert_eq!(
        draft.body,
        body.trim_end(),
        "stored without trailing whitespace"
    );
    assert_eq!(draft.quote, strings(&FETCH));
    let anchored = draft.anchor.lines().unwrap();
    assert_eq!(
        (anchored.side, anchored.start, anchored.end),
        (Right, 20, 22)
    );
    assert_eq!(anchored.text, strings(&FETCH));
    assert_eq!(anchored.before, strings(&["line 17", "line 18", "line 19"]));
    assert!(anchored.in_diff);
    assert_eq!(
        anchored.block.as_ref().map(|b| &b.id),
        Some(&r.blocks(APP)[0])
    );
}

#[test]
fn a_file_draft_anchors_to_the_whole_file() {
    let r = Review::new();
    let draft = r.draft(NOTES, DraftTarget::File, "Link the design doc.");

    assert_eq!(draft.kind, DraftKind::File);
    assert_eq!(draft.path, NOTES);
    assert_eq!(
        (draft.side, draft.start_line, draft.end_line),
        (None, None, None)
    );
    assert!(draft.quote.is_empty());
    assert!(
        !draft.outside_diff,
        "a file comment is a file comment, not outside the diff"
    );
    assert_eq!(draft.anchor.subject, Subject::File);
    assert_eq!(draft.anchor.new_path.as_deref(), Some(NOTES));
    assert!(draft.anchor.file_in_diff);
    assert_eq!(draft.anchor.revision.head, r.pinned_head());
    assert_eq!(draft.anchor.thread_anchor(), Some(ThreadAnchor::File));
}

#[test]
fn lines_outside_the_diff_will_post_as_a_file_comment() {
    let r = Review::new();
    // New line 37 sits in the collapsed context after the last hunk (new 29–34).
    let draft = r.draft(APP, line(Right, 37), "This should move too.");

    assert_eq!(draft.kind, DraftKind::Line);
    assert!(draft.outside_diff);
    assert_eq!(draft.quote, strings(&["line 37"]));
    let anchored = draft.anchor.lines().unwrap();
    assert_eq!(
        (anchored.side, anchored.start, anchored.end),
        (Right, 37, 37)
    );
    assert_eq!(anchored.text, strings(&["line 37"]));
    assert_eq!(anchored.before, strings(&["line 34", "line 35", "line 36"]));
    assert_eq!(anchored.after, strings(&["line 38", "line 39", "line 40"]));
    assert_eq!(anchored.block, None);
    assert!(!anchored.in_diff);
    assert!(draft.anchor.publishes_as_file());
    assert_eq!(draft.anchor.thread_anchor(), Some(ThreadAnchor::File));

    // So is a range that leaves its display hunk, even if it starts inside one.
    let straddling = r.draft(APP, lines(Right, 33, 36), "Same here.");
    assert!(straddling.outside_diff);
    assert_eq!(
        straddling.quote,
        strings(&["line 33", "line 34", "line 35", "line 36"])
    );
    assert_eq!(straddling.kind, DraftKind::Range);

    // And old lines in the context above the first hunk.
    let above = r.draft(APP, lines(Left, 2, 3), "Unrelated, but…");
    assert!(above.outside_diff);
    assert_eq!(above.quote, strings(&["line 2", "line 3"]));
    assert_eq!(above.anchor.lines().unwrap().before, strings(&["line 1"]));
}

#[test]
fn drafts_that_cant_be_placed_or_said_are_refused() {
    let r = Review::new();
    let suggestion = "```suggestion\nline thirty\n```";

    assert!(invalid(r.create(APP, line(Right, 21), "  \n ")).contains("can't be empty"));
    assert!(invalid(r.create(APP, line(Left, 30), suggestion)).contains("new side"));
    assert!(invalid(r.create(APP, line(Right, 37), suggestion)).contains("inside the diff"));
    assert!(invalid(r.create(APP, DraftTarget::File, suggestion)).contains("lines"));
    assert!(invalid(r.create(APP, line(Right, 41), "Past the end")).contains("past the end"));
    assert!(!invalid(r.create(APP, lines(Right, 5, 4), "Backwards")).is_empty());
    assert!(!invalid(r.create("src/missing.py", line(Right, 1), "Nowhere")).is_empty());
    assert!(r.drafts().is_empty(), "nothing was stored");

    let unfollowed = r.core.create_draft(
        r.id,
        r.pr + 100,
        &NewDraft {
            path: APP.into(),
            target: line(Right, 21),
            body: "Hello".into(),
        },
    );
    assert!(matches!(unfollowed, Err(CoreError::NotFollowed { .. })));
    assert!(matches!(
        r.core.pull_request_drafts(r.id, r.pr + 100),
        Err(CoreError::NotFollowed { .. })
    ));
}

#[test]
fn drafts_can_be_edited_and_deleted() {
    let r = Review::new();
    let first = r.draft(APP, line(Right, 21), "Why retry here?");
    let second = r.draft(NOTES, DraftTarget::File, "Link the design doc.");

    // Editing changes the text only; the anchor stays where it was captured.
    let edited = r
        .core
        .update_draft(first.id, "```suggestion\n    retry(conn, times=3)\n```")
        .unwrap();
    assert_eq!(edited.id, first.id);
    assert_eq!(edited.body, "```suggestion\n    retry(conn, times=3)\n```");
    assert_eq!(
        edited.kind,
        DraftKind::Suggestion,
        "a suggestion block makes it one"
    );
    assert_eq!(edited.anchor, first.anchor);
    assert_eq!(edited.created_at, first.created_at);
    assert_eq!(r.core.draft(first.id).unwrap(), edited);

    // The same rules as when writing it.
    assert!(matches!(
        r.core.update_draft(first.id, ""),
        Err(CoreError::InvalidDraft { .. })
    ));
    assert!(matches!(
        r.core.update_draft(second.id, "```suggestion\nx\n```"),
        Err(CoreError::InvalidDraft { .. })
    ));

    r.core.delete_draft(first.id).unwrap();
    assert_eq!(r.drafts(), vec![second.clone()]);
    assert!(matches!(
        r.core.draft(first.id),
        Err(CoreError::DraftNotFound { .. })
    ));
    assert!(matches!(
        r.core.update_draft(first.id, "Too late"),
        Err(CoreError::DraftNotFound { .. })
    ));
    // Deleting again does nothing.
    r.core.delete_draft(first.id).unwrap();
    assert_eq!(r.drafts(), vec![second]);
}

#[test]
fn a_prs_drafts_come_in_file_and_line_order() {
    let r = Review::new();
    let late = r.draft(APP, line(Right, 37), "outside");
    let removed = r.draft(APP, lines(Left, 30, 31), "removed");
    let file = r.draft(APP, DraftTarget::File, "file");
    let added = r.draft(APP, line(Right, 21), "added");
    let notes = r.draft(NOTES, DraftTarget::File, "notes");

    let ids: Vec<_> = r.drafts().into_iter().map(|d| d.id).collect();
    assert_eq!(ids, vec![notes.id, file.id, added.id, removed.id, late.id]);
}

#[test]
fn drafts_survive_a_restart_and_work_offline() {
    let r = Review::new();
    r.s.set_offline(true);
    let written = [
        r.draft(NOTES, DraftTarget::File, "Link the design doc."),
        r.draft(APP, line(Right, 21), "Why retry here?"),
        r.draft(APP, lines(Left, 30, 31), "Who still calls these?"),
        r.draft(APP, line(Right, 37), "This should move too."),
    ];
    let edited = r
        .core
        .update_draft(written[1].id, "Why retry here? (edited)")
        .unwrap();
    let expected = vec![
        written[0].clone(),
        edited,
        written[2].clone(),
        written[3].clone(),
    ];
    assert_eq!(r.drafts(), expected);

    let Review { s, core, id, pr } = r;
    drop(core);
    let reopened = s.open_core();
    assert_eq!(reopened.pull_request_drafts(id, pr).unwrap(), expected);
    assert_eq!(reopened.list_drafts().unwrap()[0].drafts, expected);
}

#[test]
fn the_drafts_list_spans_followed_prs() {
    let r = Review::new();
    r.s.fx.create_branch("docs", "main");
    r.s.fx.commit(
        "docs",
        "more docs",
        vec![write("docs/guide.md", "# Guide\n\nStep one.\nStep two.\n")],
    );
    let docs = r.s.fx.open_pr("docs", "main");
    r.s.publish_with(docs, |pr| pr.title("Write a guide"));
    r.s.fx.create_branch("quiet", "main");
    r.s.fx
        .commit("quiet", "nothing to say", vec![write("quiet.txt", "shh\n")]);
    let quiet = r.s.fx.open_pr("quiet", "main");
    r.s.publish(quiet);
    for number in [docs, quiet] {
        r.core.follow_pull_request(r.id, number).unwrap();
    }

    let guide = r
        .core
        .create_draft(
            r.id,
            docs,
            &NewDraft {
                path: "docs/guide.md".into(),
                target: line(Right, 4),
                body: "Step three?".into(),
            },
        )
        .unwrap();
    let app = r.draft(APP, line(Right, 21), "Why retry here?");
    let notes = r.draft(NOTES, DraftTarget::File, "Link the design doc.");

    let list = r.core.list_drafts().unwrap();
    let summary: Vec<_> = list
        .iter()
        .map(|group| {
            (
                group.repository.as_str(),
                group.number,
                group.title.as_str(),
                group.state,
                group.drafts.iter().map(|d| d.id).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                "acme/widgets",
                r.pr,
                "Fetch with retries",
                PrState::Open,
                vec![notes.id, app.id]
            ),
            (
                "acme/widgets",
                docs,
                "Write a guide",
                PrState::Open,
                vec![guide.id]
            ),
        ],
        "PRs without drafts are left out"
    );
    assert_eq!(list[0].pinned_head_oid, r.pinned_head());
    assert_eq!(list[0].repository_id, r.id);
    assert_eq!(list[1].drafts[0].number, docs);
}

#[test]
fn unfollowing_a_pr_deletes_its_drafts() {
    let r = Review::new();
    let draft = r.draft(APP, line(Right, 21), "Why retry here?");
    assert_eq!(r.core.list_drafts().unwrap().len(), 1);

    r.core.unfollow_pull_request(r.id, r.pr).unwrap();
    assert!(r.core.list_drafts().unwrap().is_empty());
    assert!(matches!(
        r.core.draft(draft.id),
        Err(CoreError::DraftNotFound { .. })
    ));

    // Following it again starts a new review without them.
    r.core.follow_pull_request(r.id, r.pr).unwrap();
    assert!(r.drafts().is_empty());
}
