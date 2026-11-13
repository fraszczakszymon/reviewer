//! Placing existing GitHub review threads on the pinned revision.

mod common;

use common::*;
use reviewer_anchor::{
    DiffSide, Fit, OrphanReason, ProbableReason, Subject, ThreadLocation, ThreadPlacement,
    place_thread, place_threads,
};
use reviewer_github::{CommentState, ReviewComment, ReviewThread, ThreadSubject};
use reviewer_testkit::{delete, write};

use DiffSide::{Left, Right};

/// Where GitHub reports a single-comment thread.
struct Reported<'a> {
    side: DiffSide,
    line: Option<u32>,
    original_line: Option<u32>,
    outdated: bool,
    commit: &'a str,
    original_commit: &'a str,
    diff_hunk: String,
}

fn thread(r: Reported<'_>) -> ReviewThread {
    ReviewThread {
        id: "PRRT_1".into(),
        path: PATH.into(),
        subject: ThreadSubject::Line,
        line: r.line,
        start_line: None,
        original_line: r.original_line,
        original_start_line: None,
        diff_side: r.side,
        start_diff_side: None,
        is_resolved: false,
        is_outdated: r.outdated,
        resolved_by: None,
        viewer_can_reply: true,
        viewer_can_resolve: true,
        viewer_can_unresolve: false,
        comments: vec![ReviewComment {
            id: "PRRC_1".into(),
            author: None,
            body: "Why retry here?".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            url: "https://example.invalid/pull/1#discussion_r1".into(),
            state: CommentState::Submitted,
            review_id: Some("PRR_1".into()),
            reply_to_id: None,
            original_commit_oid: Some(r.original_commit.into()),
            commit_oid: Some(r.commit.into()),
            path: PATH.into(),
            line: r.line,
            start_line: None,
            original_line: r.original_line,
            original_start_line: None,
            diff_hunk: r.diff_hunk,
            outdated: r.outdated,
            is_minimized: false,
            reactions: Vec::new(),
        }],
    }
}

fn placed(placement: &ThreadPlacement) -> (&reviewer_anchor::Anchor, Fit) {
    match placement {
        ThreadPlacement::Placed { anchor, fit } => (anchor, *fit),
        other => panic!("expected placed, got {other:#?}"),
    }
}

#[test]
fn a_current_thread_is_placed_where_github_says() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let head = rev1.head();
    let t = thread(Reported {
        side: Right,
        line: Some(21),
        original_line: Some(21),
        outdated: false,
        commit: &head,
        original_commit: &head,
        diff_hunk: github_diff_hunk(rev1.file(PATH), Right, 21),
    });
    let placement = place_thread(&ThreadLocation::from(&t), &rev1.view(), &[]);
    let (anchor, fit) = placed(&placement);
    assert_eq!(fit, Fit::Carried);
    assert_eq!(lines_of(anchor), (Right, 21, 21));
    assert_eq!(anchor.lines().unwrap().text, ["    retry(conn)"]);
    assert_eq!(anchor.revision, rev1.revision);
}

#[test]
fn a_thread_from_an_older_revision_uses_githubs_current_line_or_its_original() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let hunk = github_diff_hunk(rev1.file(PATH), Right, 21);
    s.rebase_onto_header(3);
    let rev2 = s.snapshot("rev2", &[]);
    let h2 = rev2.head();
    let t = ThreadLocation::from(&thread(Reported {
        side: Right,
        line: Some(24),
        original_line: Some(21),
        outdated: false,
        commit: &h2,
        original_commit: &h1,
        diff_hunk: hunk,
    }));

    // Pinned on the new revision: GitHub's current position.
    let on_rev2 = place_thread(&t, &rev2.view(), &[]);
    let (anchor, fit) = placed(&on_rev2);
    assert_eq!((fit, lines_of(anchor)), (Fit::Carried, (Right, 24, 24)));

    // Still pinned on the old one: the original position.
    let on_rev1 = place_thread(&t, &rev1.view(), &[]);
    let (anchor, fit) = placed(&on_rev1);
    assert_eq!((fit, lines_of(anchor)), (Fit::Carried, (Right, 21, 21)));
}

#[test]
fn an_outdated_thread_whose_lines_are_gone_is_outdated() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let hunk = github_diff_hunk(rev1.file(PATH), Right, 21);
    s.fx.amend_pr(s.pr, vec![write(PATH, text(40, &[(20, &["line twenty"])]))]);
    let rev2 = s.snapshot("rev2", &[]);
    let t = ThreadLocation::from(&thread(Reported {
        side: Right,
        line: None,
        original_line: Some(21),
        outdated: true,
        commit: &h1,
        original_commit: &h1,
        diff_hunk: hunk,
    }));
    assert_eq!(
        place_thread(&t, &rev2.view(), &[]),
        ThreadPlacement::Outdated(OrphanReason::LinesNotFound)
    );
    // With the original revision at hand the answer is the same.
    assert_eq!(
        place_thread(&t, &rev2.view(), &[rev1.view()]),
        ThreadPlacement::Outdated(OrphanReason::LinesNotFound)
    );
}

#[test]
fn an_outdated_thread_found_nearby_is_placed_as_probable() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let hunk = github_diff_hunk(rev1.file(PATH), Right, 21);
    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            text(
                40,
                &[(
                    20,
                    &[
                        "def fetch(conn, retries=3):",
                        "    retry(conn)",
                        "    return conn.read()",
                    ],
                )],
            ),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let t = ThreadLocation::from(&thread(Reported {
        side: Right,
        line: None,
        original_line: Some(21),
        outdated: true,
        commit: &h1,
        original_commit: &h1,
        diff_hunk: hunk,
    }));

    // From the diff hunk alone: the context above changed.
    let from_hunk = place_thread(&t, &rev2.view(), &[]);
    let (anchor, fit) = placed(&from_hunk);
    assert_eq!(lines_of(anchor), (Right, 21, 21));
    assert!(matches!(
        fit,
        Fit::Probable {
            reason: ProbableReason::ContextChanged,
            ..
        }
    ));

    // From the original revision: its change block changed.
    let from_origin = place_thread(&t, &rev2.view(), &[rev1.view()]);
    let (anchor, fit) = placed(&from_origin);
    assert_eq!(lines_of(anchor), (Right, 21, 21));
    assert!(matches!(
        fit,
        Fit::Probable {
            reason: ProbableReason::BlockChanged,
            ..
        }
    ));
}

#[test]
fn the_original_revision_makes_placement_exact() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let hunk = github_diff_hunk(rev1.file(PATH), Right, 21);
    s.rebase_onto_header(3);
    let rev2 = s.snapshot("rev2", &[]);
    // GitHub positions it on a head we have not fetched.
    let unknown = "f".repeat(40);
    let t = ThreadLocation::from(&thread(Reported {
        side: Right,
        line: Some(30),
        original_line: Some(21),
        outdated: false,
        commit: &unknown,
        original_commit: &h1,
        diff_hunk: hunk,
    }));

    let source = t.source_anchor(&[rev1.view()]).unwrap();
    assert!(
        source.lines().unwrap().block.is_some(),
        "captured with its block"
    );
    let placement = place_thread(&t, &rev2.view(), &[rev1.view()]);
    let (anchor, fit) = placed(&placement);
    assert_eq!((fit, lines_of(anchor)), (Fit::Carried, (Right, 24, 24)));

    // The diff hunk alone carries it too: its text and the lines above are
    // unchanged and unique.
    let source = t.source_anchor(&[]).unwrap();
    let lines = source.lines().unwrap();
    assert_eq!(lines.before, ["line 18", "line 19", "def fetch(conn):"]);
    assert!(lines.after.is_empty() && lines.block.is_none());
    let placement = place_thread(&t, &rev2.view(), &[]);
    let (anchor, fit) = placed(&placement);
    assert_eq!((fit, lines_of(anchor)), (Fit::Carried, (Right, 24, 24)));
}

#[test]
fn left_side_threads() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let hunk = github_diff_hunk(rev1.file(PATH), Left, 20);
    assert!(hunk.ends_with("\n-line 20"));
    s.rebase_onto_header(3);
    let rev2 = s.snapshot("rev2", &[]);
    let t = ThreadLocation::from(&thread(Reported {
        side: Left,
        line: None,
        original_line: Some(20),
        outdated: true,
        commit: &h1,
        original_commit: &h1,
        diff_hunk: hunk,
    }));
    let placement = place_thread(&t, &rev2.view(), &[rev1.view()]);
    let (anchor, fit) = placed(&placement);
    assert_eq!((fit, lines_of(anchor)), (Fit::Carried, (Left, 23, 23)));
    assert_eq!(anchor.lines().unwrap().text, ["line 20"]);
}

#[test]
fn file_level_threads() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let h1 = rev1.head();
    let mut file_thread = thread(Reported {
        side: Right,
        line: None,
        original_line: None,
        outdated: false,
        commit: &h1,
        original_commit: &h1,
        diff_hunk: String::new(),
    });
    file_thread.subject = ThreadSubject::File;
    let t = ThreadLocation::from(&file_thread);

    let placement = place_thread(&t, &rev1.view(), &[]);
    let (anchor, fit) = placed(&placement);
    assert_eq!(fit, Fit::Carried);
    assert_eq!(anchor.subject, Subject::File);
    assert_eq!(anchor.path(), PATH);

    s.fx.push_to_pr(s.pr, "drop", vec![delete(PATH)]);
    let rev2 = s.snapshot("rev2", &[]);
    assert_eq!(
        place_thread(&t, &rev2.view(), &[rev1.view()]),
        ThreadPlacement::Outdated(OrphanReason::FileDeleted)
    );
    assert_eq!(
        place_thread(&t, &rev2.view(), &[]),
        ThreadPlacement::Outdated(OrphanReason::FileDeleted)
    );
}

#[test]
fn a_range_starting_on_the_other_side_is_placed_on_its_last_line() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let head = rev1.head();
    let mut t = thread(Reported {
        side: Right,
        line: Some(21),
        original_line: Some(21),
        outdated: false,
        commit: &head,
        original_commit: &head,
        diff_hunk: github_diff_hunk(rev1.file(PATH), Right, 21),
    });
    t.start_line = Some(20);
    t.start_diff_side = Some(Left);
    let placement = place_thread(&ThreadLocation::from(&t), &rev1.view(), &[]);
    assert_eq!(lines_of(placed(&placement).0), (Right, 21, 21));

    t.start_diff_side = Some(Right);
    let placement = place_thread(&ThreadLocation::from(&t), &rev1.view(), &[]);
    assert_eq!(lines_of(placed(&placement).0), (Right, 20, 21));
}

#[test]
fn a_thread_without_any_position_is_outdated() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let t = ThreadLocation::from(&thread(Reported {
        side: Right,
        line: None,
        original_line: None,
        outdated: true,
        commit: "",
        original_commit: "",
        diff_hunk: String::new(),
    }));
    assert_eq!(
        place_thread(&t, &rev1.view(), &[]),
        ThreadPlacement::Outdated(OrphanReason::PositionUnknown)
    );
}

#[test]
fn threads_are_placed_in_batches_in_input_order() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let head = rev1.head();
    let at = |line: u32| {
        ThreadLocation::from(&thread(Reported {
            side: Right,
            line: Some(line),
            original_line: Some(line),
            outdated: false,
            commit: &head,
            original_commit: &head,
            diff_hunk: github_diff_hunk(rev1.file(PATH), Right, line),
        }))
    };
    let threads = [at(22), at(20), at(18)];
    let placements = place_threads(threads.iter().enumerate(), &rev1.view(), &[]);
    let lines: Vec<(usize, u32)> = placements
        .iter()
        .map(|(i, p)| (*i, lines_of(placed(p).0).1))
        .collect();
    assert_eq!(lines, [(0, 22), (1, 20), (2, 18)]);
    assert_eq!(
        threads[0].texts_needed(&rev1.diff.files),
        vec![reviewer_anchor::TextRequest {
            side: Right,
            path: PATH.into()
        }]
    );
}
