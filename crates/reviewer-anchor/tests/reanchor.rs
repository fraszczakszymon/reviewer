//! Re-anchoring drafts across revisions of fixture PRs.

mod common;

use common::*;
use reviewer_anchor::{
    DiffSide, OrphanReason, ProbableReason, Reanchored, Selection, Summary, TextRequest, reanchor,
    reanchor_all, texts_needed,
};
use reviewer_github::ThreadAnchor;
use reviewer_testkit::{delete, rename, write};

use DiffSide::{Left, Right};

/// The PR's file with its change block replaced by `lines`.
fn pr_file_with(lines: &[&str]) -> String {
    text(40, &[(20, lines)])
}

#[test]
fn carried_across_a_rebase_that_shifts_lines() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let in_block = rev1.right(21);
    let range = rev1.capture(PATH, Selection::lines(Right, 20, 22));
    let context = rev1.right(24); // "line 22", context below the block
    let outside = rev1.right(35); // "line 33", outside every hunk
    let removed = rev1.capture(PATH, Selection::line(Left, 20));
    let left_context = rev1.capture(PATH, Selection::line(Left, 18));
    assert!(!outside.lines().unwrap().in_diff);
    assert!(left_context.lines().unwrap().block.is_none());

    s.rebase_onto_header(3);
    let anchors = [
        &in_block,
        &range,
        &context,
        &outside,
        &removed,
        &left_context,
    ];
    let rev2 = s.snapshot("rev2", &anchors);
    let triage = reanchor_all(anchors.iter().copied().enumerate(), &rev2.view());

    assert_eq!(
        triage.summary,
        Summary {
            carried: 6,
            probable: 0,
            orphaned: 0
        }
    );
    let at = |i: usize| lines_of(triage.results[i].1.anchor().unwrap());
    assert_eq!(at(0), (Right, 24, 24));
    assert_eq!(at(1), (Right, 23, 25));
    assert_eq!(at(2), (Right, 27, 27));
    assert_eq!(at(3), (Right, 38, 38));
    assert_eq!(at(4), (Left, 23, 23));
    assert_eq!(at(5), (Left, 21, 21));

    let moved = carried(&triage.results[0].1);
    assert_eq!(moved.revision, rev2.revision);
    let line = moved.lines().unwrap();
    assert_eq!(line.text, ["    retry(conn)"]);
    assert_eq!(
        line.block.as_ref().unwrap().id,
        in_block.lines().unwrap().block.as_ref().unwrap().id
    );
    assert_eq!(line.block.as_ref().unwrap().start, 23);
    assert!(line.in_diff);
    assert!(!carried(&triage.results[3].1).lines().unwrap().in_diff);
}

#[test]
fn carried_past_unrelated_edits_elsewhere_in_the_file() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let in_block = rev1.right(21);
    let range = rev1.capture(PATH, Selection::lines(Right, 20, 22));
    let edited_later = rev1.right(37); // "line 35"

    s.fx.push_to_pr(
        s.pr,
        "more",
        vec![write(
            PATH,
            text(40, &[(20, &FETCH), (35, &["line 35 changed"])]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    assert_eq!(rev2.file(PATH).blocks.len(), 2);

    assert_eq!(
        lines_of(carried(&reanchor(&in_block, &rev2.view()))),
        (Right, 21, 21)
    );
    assert_eq!(
        lines_of(carried(&reanchor(&range, &rev2.view()))),
        (Right, 20, 22)
    );
    // The far line itself was edited: found again, but only probably.
    let s2 = reanchor(&edited_later, &rev2.view());
    let suggestion = probable(&s2);
    assert_eq!(suggestion.reason, ProbableReason::LinesEdited);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 37, 37));
    assert_eq!(suggestion.anchor.lines().unwrap().text, ["line 35 changed"]);
}

#[test]
fn carried_when_the_file_is_renamed() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let in_block = rev1.right(21);
    let removed = rev1.capture(PATH, Selection::line(Left, 20));
    let file = rev1.capture(PATH, Selection::File);

    s.fx.amend_pr(s.pr, vec![rename(PATH, "app/services.py")]);
    let rev2 = s.snapshot("rev2", &[]);
    assert!(rev2.diff.file("app/services.py").is_some());

    let moved = reanchor(&in_block, &rev2.view());
    let moved = carried(&moved);
    assert_eq!(moved.path(), "app/services.py");
    assert_eq!(moved.old_path.as_deref(), Some(PATH));
    assert_eq!(lines_of(moved), (Right, 21, 21));
    assert_eq!(
        moved.lines().unwrap().block.as_ref().unwrap().id.path,
        "app/services.py"
    );

    let left = reanchor(&removed, &rev2.view());
    let left = carried(&left);
    assert_eq!(
        (left.path(), lines_of(left)),
        ("app/services.py", (Left, 20, 20))
    );

    let file = reanchor(&file, &rev2.view());
    assert_eq!(carried(&file).path(), "app/services.py");
}

#[test]
fn carried_when_context_next_to_the_block_changes() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let in_block = rev1.right(21);
    let range = rev1.capture(PATH, Selection::lines(Right, 20, 22));
    let context_line = rev1.right(19);

    // The base edits lines inside the block's display context; the PR is
    // rebased.
    s.fx.commit(
        "main",
        "neighbours",
        vec![write(
            PATH,
            text(40, &[(18, &["line 18 edited"]), (22, &["line 22 edited"])]),
        )],
    );
    s.fx.rebase_pr(s.pr);
    let rev2 = s.snapshot("rev2", &[]);

    let moved = reanchor(&in_block, &rev2.view());
    let moved = carried(&moved);
    assert_eq!(lines_of(moved), (Right, 21, 21));
    assert_eq!(
        moved.lines().unwrap().after,
        ["    return conn.read()", "line 21", "line 22 edited"],
        "the context is captured afresh"
    );
    assert_eq!(
        lines_of(carried(&reanchor(&range, &rev2.view()))),
        (Right, 20, 22)
    );

    // A comment on the context line itself sees its surroundings change.
    let ctx = reanchor(&context_line, &rev2.view());
    let suggestion = probable(&ctx);
    assert_eq!(suggestion.reason, ProbableReason::ContextChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 19, 19));
}

#[test]
fn probable_when_the_commented_line_was_edited_slightly() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            pr_file_with(&[
                "def fetch(conn):",
                "    retry(conn, 3)",
                "    return conn.read()",
            ]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::LinesEdited);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 21, 21));
    assert_eq!(
        suggestion.anchor.lines().unwrap().text,
        ["    retry(conn, 3)"]
    );
    assert!(
        (60..100).contains(&suggestion.confidence),
        "{}",
        suggestion.confidence
    );
}

#[test]
fn probable_when_the_block_grew() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            pr_file_with(&[
                "def fetch(conn):",
                "    retry(conn)",
                "    log(conn)",
                "    return conn.read()",
            ]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::BlockChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 21, 21));
    assert!(suggestion.confidence >= 90, "{}", suggestion.confidence);
    assert_ne!(
        suggestion
            .anchor
            .lines()
            .unwrap()
            .block
            .as_ref()
            .unwrap()
            .id,
        anchor.lines().unwrap().block.as_ref().unwrap().id
    );
}

#[test]
fn probable_for_a_context_line_next_to_a_changed_block() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(19);
    assert!(anchor.lines().unwrap().block.is_none());
    assert!(anchor.lines().unwrap().in_diff);

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            pr_file_with(&[
                "def fetch(connection):",
                "    retry(connection)",
                "    return connection.read()",
            ]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::ContextChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 19, 19));
}

#[test]
fn probable_after_a_whitespace_only_change() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            pr_file_with(&[
                "def fetch(conn):",
                "        retry(conn)",
                "    return conn.read()",
            ]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::WhitespaceChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 21, 21));
}

#[test]
fn duplicates_are_told_apart_by_their_context() {
    // "    retry(conn)" also appears twice in the base file.
    let s = session_with(
        text(40, &[(5, &["    retry(conn)"]), (35, &["    retry(conn)"])]),
        text(
            40,
            &[
                (5, &["    retry(conn)"]),
                (20, &FETCH),
                (35, &["    retry(conn)"]),
            ],
        ),
    );
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            text(
                40,
                &[
                    (5, &["    retry(conn)"]),
                    (
                        20,
                        &[
                            "def fetch(conn):",
                            "    # once",
                            "    retry(conn)",
                            "    return conn.read()",
                        ],
                    ),
                    (35, &["    retry(conn)"]),
                ],
            ),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 22, 22));
    assert_eq!(suggestion.reason, ProbableReason::BlockChanged);
}

/// Seven identical lines around each target, between distinct filler.
fn stanzas() -> String {
    let mut out = String::new();
    for s in 1..=3 {
        for f in 1..=4 {
            out.push_str(&format!("filler {s}.{f}\n"));
        }
        for line in [
            "begin()",
            "a = 1",
            "b = 2",
            "flush(buffer)",
            "c = 3",
            "d = 4",
            "end()",
        ] {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[test]
fn identical_duplicates_resolve_to_the_nearest() {
    let base = stanzas();
    let s = session_with(base.clone(), base + "appended()\n");
    let rev1 = s.snapshot("rev1", &[]);
    // flush(buffer) of the second stanza: line 11 + 4 + 4 = 19.
    let anchor = rev1.right(19);
    assert_eq!(anchor.lines().unwrap().text, ["flush(buffer)"]);
    assert!(!anchor.lines().unwrap().in_diff);

    s.rebase_onto_header(2);
    let rev2 = s.snapshot("rev2", &[&anchor]);
    let outcome = reanchor(&anchor, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(
        suggestion.reason,
        ProbableReason::Ambiguous { candidates: 3 }
    );
    assert_eq!(lines_of(&suggestion.anchor), (Right, 21, 21));
}

#[test]
fn orphaned_when_the_lines_are_deleted() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let line = rev1.right(21);
    let range = rev1.capture(PATH, Selection::lines(Right, 20, 22));

    s.fx.amend_pr(s.pr, vec![write(PATH, pr_file_with(&["line twenty"]))]);
    let rev2 = s.snapshot("rev2", &[]);
    for anchor in [&line, &range] {
        assert_eq!(
            reanchor(anchor, &rev2.view()),
            Reanchored::Orphaned(OrphanReason::LinesNotFound)
        );
    }
}

#[test]
fn orphaned_when_the_file_is_deleted() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let line = rev1.right(21);
    let file = rev1.capture(PATH, Selection::File);
    let removed = rev1.capture(PATH, Selection::line(Left, 20));

    s.fx.push_to_pr(s.pr, "drop", vec![delete(PATH)]);
    let rev2 = s.snapshot("rev2", &[]);
    for anchor in [&line, &file] {
        assert_eq!(
            reanchor(anchor, &rev2.view()),
            Reanchored::Orphaned(OrphanReason::FileDeleted)
        );
    }
    // The old side still exists: the removed line is now part of the
    // file's deletion.
    let outcome = reanchor(&removed, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::BlockChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Left, 20, 20));
    assert_eq!(suggestion.anchor.new_path, None);
}

#[test]
fn file_level_anchors() {
    let s = session();
    s.fx.push_to_pr(s.pr, "notes", vec![write("docs/notes.md", "# Notes\n")]);
    let rev1 = s.snapshot("rev1", &[]);
    let file = rev1.capture(PATH, Selection::File);
    let notes = rev1.capture("docs/notes.md", Selection::File);
    assert!(file.is_file_level() && file.publishes_as_file());
    assert_eq!(file.thread_anchor(), Some(ThreadAnchor::File));

    // Renamed: followed. The added notes file disappears from the PR.
    let head = s.fx.pr_head(s.pr);
    let parent = s.fx.rev_parse(&format!("{head}^"));
    s.fx.force_push_pr(s.pr, &parent);
    s.fx.amend_pr(s.pr, vec![rename(PATH, "app/services.py")]);
    let rev2 = s.snapshot("rev2", &[&file, &notes]);
    let moved = reanchor(&file, &rev2.view());
    let moved = carried(&moved);
    assert_eq!(moved.path(), "app/services.py");
    assert!(moved.file_in_diff);
    assert_eq!(
        reanchor(&notes, &rev2.view()),
        Reanchored::Orphaned(OrphanReason::FileNotFound)
    );

    // Deleted: orphaned.
    s.fx.push_to_pr(s.pr, "drop", vec![delete("app/services.py")]);
    let rev3 = s.snapshot("rev3", &[]);
    assert_eq!(
        reanchor(moved, &rev3.view()),
        Reanchored::Orphaned(OrphanReason::FileDeleted)
    );
}

#[test]
fn outside_diff_anchors_publish_as_file_threads() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let outside = rev1.capture(PATH, Selection::lines(Right, 34, 35));
    let l = outside.lines().unwrap();
    assert_eq!(l.text, ["line 32", "line 33"]);
    assert!(!l.in_diff && l.block.is_none());
    assert!(outside.publishes_as_file());
    assert_eq!(outside.thread_anchor(), Some(ThreadAnchor::File));

    // A range that starts in the hunk and leaves it is outside the diff too.
    let straddling = rev1.capture(PATH, Selection::lines(Right, 24, 27));
    assert!(!straddling.lines().unwrap().in_diff);

    // The PR now edits the line below: the anchor ends up in a hunk, with
    // changed surroundings.
    s.fx.push_to_pr(
        s.pr,
        "edit",
        vec![write(
            PATH,
            text(40, &[(20, &FETCH), (34, &["line 34 edited"])]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&outside, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::ContextChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 34, 35));
    assert!(suggestion.anchor.lines().unwrap().in_diff);
    assert!(!suggestion.anchor.publishes_as_file());
}

#[test]
fn multi_line_range_partially_surviving() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let range = rev1.capture(PATH, Selection::lines(Right, 20, 22));

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            pr_file_with(&["def fetch(conn):", "    return conn.read()"]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let outcome = reanchor(&range, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(
        suggestion.reason,
        ProbableReason::PartiallyFound { found: 2, total: 3 }
    );
    assert_eq!(lines_of(&suggestion.anchor), (Right, 20, 21));
    assert_eq!(
        suggestion.anchor.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 21,
            side: Right,
            start: Some(reviewer_github::LineStart {
                line: 20,
                side: Right
            }),
        })
    );
}

#[test]
fn left_side_anchors() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let removed = rev1.capture(PATH, Selection::line(Left, 20));
    let l = removed.lines().unwrap();
    assert_eq!(l.text, ["line 20"]);
    assert_eq!(l.block.as_ref().unwrap().start, 20);

    s.rebase_onto_header(3);
    let rev2 = s.snapshot("rev2", &[]);
    let moved = reanchor(&removed, &rev2.view());
    let moved = carried(&moved);
    assert_eq!(lines_of(moved), (Left, 23, 23));
    assert_eq!(
        moved.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 23,
            side: Left,
            start: None
        })
    );

    // The replacement changes: the removed line is still removed, but its
    // block is different.
    s.fx.amend_pr(
        s.pr,
        vec![write(PATH, {
            let mut t = reviewer_testkit::numbered_lines("header", 1..=3);
            t.push_str(&pr_file_with(&[
                "def fetch(conn, timeout):",
                "    return conn.read()",
            ]));
            t
        })],
    );
    let rev3 = s.snapshot("rev3", &[]);
    let outcome = reanchor(moved, &rev3.view());
    let suggestion = probable(&outcome);
    assert_eq!(suggestion.reason, ProbableReason::BlockChanged);
    assert_eq!(lines_of(&suggestion.anchor), (Left, 23, 23));
}

#[test]
fn diff_only_views_still_carry_blocks_and_hunk_lines() {
    let s = session();
    let rev1 = s.snapshot_without_texts("rev1");
    let in_block = rev1.right(21);
    let context = rev1.right(23);
    assert_eq!(
        context.lines().unwrap().after,
        ["line 22", "line 23"],
        "context stops at the hunk's edge"
    );

    s.rebase_onto_header(3);
    let rev2 = s.snapshot_without_texts("rev2");
    assert_eq!(
        lines_of(carried(&reanchor(&in_block, &rev2.view()))),
        (Right, 24, 24)
    );
    assert_eq!(
        lines_of(carried(&reanchor(&context, &rev2.view()))),
        (Right, 26, 26)
    );
}

#[test]
fn texts_needed_covers_files_outside_the_new_diff() {
    let s = session();
    s.fx.push_to_pr(
        s.pr,
        "other",
        vec![write("app/other.py", "def other():\n    return 1\n")],
    );
    let rev1 = s.snapshot("rev1", &[]);
    let other = rev1.capture("app/other.py", Selection::line(Right, 2));
    let line = rev1.right(21);

    // The author drops the new file but keeps it in the base... by adding
    // it to main and rebasing: it is no longer part of the PR's diff.
    s.fx.commit(
        "main",
        "other",
        vec![write("app/other.py", "def other():\n    return 1\n")],
    );
    s.fx.rebase_pr(s.pr);
    let bare = s.snapshot_without_texts("rev2");
    assert!(bare.diff.file("app/other.py").is_none());
    assert_eq!(
        texts_needed(&bare.diff.files, [&other, &line]),
        vec![
            TextRequest {
                side: Right,
                path: "app/other.py".into()
            },
            TextRequest {
                side: Right,
                path: PATH.into()
            },
        ]
    );
    assert_eq!(
        reanchor(&other, &bare.view()),
        Reanchored::Orphaned(OrphanReason::FileNotFound)
    );

    let rev2 = s.snapshot("rev2", &[&other]);
    let outcome = reanchor(&other, &rev2.view());
    let suggestion = probable(&outcome);
    assert_eq!(lines_of(&suggestion.anchor), (Right, 2, 2));
    assert_eq!(suggestion.reason, ProbableReason::BlockChanged);
    assert!(!suggestion.anchor.file_in_diff);
    assert_eq!(
        suggestion.anchor.thread_anchor(),
        None,
        "only a PR comment is possible"
    );
}

#[test]
fn batch_summary_counts_each_outcome() {
    let s = session_with(
        base_file(),
        text(
            40,
            &[
                (10, &["cache.clear()"]),
                (20, &FETCH),
                (30, &["value = compute(30)"]),
            ],
        ),
    );
    let rev1 = s.snapshot("rev1", &[]);
    let carried_draft = rev1.right(21);
    let probable_draft = rev1.right(32);
    let orphaned_draft = rev1.right(10);
    assert_eq!(
        probable_draft.lines().unwrap().text,
        ["value = compute(30)"]
    );

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            text(40, &[(20, &FETCH), (30, &["value = compute(31)"])]),
        )],
    );
    let rev2 = s.snapshot("rev2", &[]);
    let drafts = [
        ("d1", &carried_draft),
        ("d2", &probable_draft),
        ("d3", &orphaned_draft),
    ];
    let triage = reanchor_all(drafts, &rev2.view());
    assert_eq!(
        triage.summary,
        Summary {
            carried: 1,
            probable: 1,
            orphaned: 1
        }
    );
    assert_eq!(triage.summary.needs_triage(), 2);
    assert_eq!(
        triage.results.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        ["d1", "d2", "d3"]
    );
    assert_eq!(
        triage.to_triage().map(|(k, _)| *k).collect::<Vec<_>>(),
        ["d2", "d3"]
    );
}

#[test]
fn already_on_the_target_revision() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);
    assert_eq!(
        reanchor(&anchor, &rev1.view()),
        Reanchored::Carried(anchor.clone())
    );
}

#[test]
fn results_are_deterministic() {
    let base = stanzas();
    let s = session_with(
        base.clone(),
        base.replace("filler 2.2", "filler 2.2 edited"),
    );
    let rev1 = s.snapshot("rev1", &[]);
    let anchors: Vec<_> = [8, 11, 19, 22, 30, 33]
        .into_iter()
        .map(|n| rev1.right(n))
        .collect();

    s.fx.amend_pr(
        s.pr,
        vec![write(
            PATH,
            format!(
                "top()\n{}",
                base.replace("filler 2.2", "filler 2.2 edited again")
            ),
        )],
    );
    let rev2 = s.snapshot("rev2", &anchors.iter().collect::<Vec<_>>());
    let view = rev2.view();
    let first = reanchor_all(anchors.iter().enumerate(), &view);
    let second = reanchor_all(anchors.iter().enumerate(), &view);
    assert_eq!(first, second);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap()
    );
    let mut reversed = reanchor_all(anchors.iter().enumerate().rev(), &view).results;
    reversed.reverse();
    assert_eq!(first.results, reversed);
    for (i, anchor) in anchors.iter().enumerate() {
        assert_eq!(reanchor(anchor, &view), first.results[i].1, "anchor {i}");
    }
}
