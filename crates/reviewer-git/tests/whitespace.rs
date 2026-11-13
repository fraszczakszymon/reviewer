//! Hiding whitespace (`git diff -w`): display hunks change, change blocks
//! don't, and shown lines map back onto the normal diff's blocks.

mod common;

use common::{diff, file, follow, open, paths};
use reviewer_git::{BlockKind, Diff, DiffLine, DiffOptions, LineKind, NoiseRules, Revision};
use reviewer_testkit::{Fixture, write};

const MIXED_OLD: &str = "def run():\n    a()\n    b()\n";
const MIXED_NEW: &str = "def run():\n        a()\n    c()\n";

fn filler() -> String {
    (1..=20).map(|n| format!("    filler {n}\n")).collect()
}

/// A PR with a whitespace-only file, a file mixing a re-indent with a real
/// edit (plus a separate trailing-whitespace block), a file the two diffs
/// align differently, and a plain edit.
fn scenario() -> (Fixture, reviewer_git::Repo, Revision) {
    let fx = Fixture::with_initial_files(vec![
        write(
            "src/indent.py",
            "def f():\n  return 1\n\ndef g():\n  return 2\n",
        ),
        write(
            "src/mixed.py",
            format!("{MIXED_OLD}{}    end()\n", filler()),
        ),
        write("src/align.txt", "a\nx\nb\n"),
        write("src/real.py", "one\n"),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "reformat and fix",
        vec![
            write(
                "src/indent.py",
                "def f():\n    return 1\n\ndef g():\n    return 2\n",
            ),
            write(
                "src/mixed.py",
                format!("{MIXED_NEW}{}    end()  \n", filler()),
            ),
            write("src/align.txt", "a\nx\n x\nb\n"),
            write("src/real.py", "two\n"),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    (fx, repo, revision)
}

fn hiding_whitespace(repo: &reviewer_git::Repo, revision: &Revision) -> Diff {
    repo.diff_revision_with(
        revision,
        &NoiseRules::default(),
        &DiffOptions {
            ignore_whitespace: true,
        },
    )
    .expect("diff ignoring whitespace")
}

/// `(kind, old, new, text, block)` of a changed line.
type Change<'a> = (LineKind, Option<u32>, Option<u32>, &'a str, Option<usize>);

fn changed(lines: &[DiffLine]) -> Vec<Change<'_>> {
    lines
        .iter()
        .filter(|l| l.kind != LineKind::Context)
        .map(|l| (l.kind, l.old_line, l.new_line, l.text.as_str(), l.block))
        .collect()
}

#[test]
fn keeps_every_file_and_block_of_the_normal_diff() {
    let (_fx, repo, revision) = scenario();
    let normal = diff(&repo, &revision);
    let hidden = hiding_whitespace(&repo, &revision);

    assert_eq!(paths(&hidden), paths(&normal));
    for (n, h) in normal.files.iter().zip(&hidden.files) {
        let ids = |f: &reviewer_git::FileDiff| {
            f.blocks
                .iter()
                .map(|b| (b.id.clone(), b.normalized.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(h), ids(n), "{}: same blocks in both modes", n.path());
    }
    // The default options are the normal diff.
    let default = repo
        .diff_revision_with(&revision, &NoiseRules::default(), &DiffOptions::default())
        .unwrap();
    assert_eq!(default, normal);
}

#[test]
fn a_whitespace_only_file_has_no_hunks() {
    let (_fx, repo, revision) = scenario();
    let normal = diff(&repo, &revision);
    let hidden = hiding_whitespace(&repo, &revision);

    assert_eq!(file(&normal, "src/indent.py").hunks.len(), 1);
    let indent = file(&hidden, "src/indent.py");
    assert!(indent.hunks.is_empty());
    assert_eq!((indent.additions, indent.deletions), (0, 0));
    assert_eq!(
        indent.blocks.len(),
        2,
        "both re-indented lines are still blocks"
    );
    assert!(indent.blocks.iter().all(|b| b.hunk.is_none()));
}

#[test]
fn shown_lines_point_at_the_normal_block_that_changes_them() {
    let (_fx, repo, revision) = scenario();
    let normal = diff(&repo, &revision);
    let hidden = hiding_whitespace(&repo, &revision);

    // Normal: the re-indent and the edit are one block, the trailing space another.
    let before = file(&normal, "src/mixed.py");
    assert_eq!(before.blocks.len(), 2);
    assert_eq!(
        (before.blocks[0].old_start, before.blocks[0].old_lines),
        (2, 2)
    );
    assert_eq!(
        (before.blocks[1].new_start, before.blocks[1].new_lines),
        (24, 1)
    );

    let mixed = file(&hidden, "src/mixed.py");
    assert_eq!(mixed.hunks.len(), 1);
    let hunk = &mixed.hunks[0];
    assert_eq!(
        changed(&hunk.lines),
        [
            (LineKind::Removed, Some(3), None, "    b()", Some(0)),
            (LineKind::Added, None, Some(3), "    c()", Some(0)),
        ]
    );
    // The re-indented line reads as context, with its new text.
    let reindented = hunk.lines.iter().find(|l| l.new_line == Some(2)).unwrap();
    assert_eq!(reindented.kind, LineKind::Context);
    assert_eq!(reindented.text, "        a()");
    assert_eq!(hunk.blocks, [0]);
    assert_eq!(mixed.blocks[0].hunk, Some(0));
    assert_eq!(
        mixed.blocks[1].hunk, None,
        "the trailing-space block is hidden"
    );
    assert_eq!((mixed.additions, mixed.deletions), (1, 1));
}

#[test]
fn a_line_the_diffs_align_differently_follows_the_nearest_block() {
    let (_fx, repo, revision) = scenario();
    let normal = diff(&repo, &revision);
    let hidden = hiding_whitespace(&repo, &revision);

    // Normal: ` x` (new line 3) is the addition; `-w` sees `x` and ` x` as
    // equal and adds new line 2 instead, which the normal diff kept as context.
    // It's the same edit: the line goes to the block adding the line next to it.
    let before = file(&normal, "src/align.txt");
    assert_eq!(
        changed(&before.hunks[0].lines),
        [(LineKind::Added, None, Some(3), " x", Some(0))]
    );
    let align = file(&hidden, "src/align.txt");
    assert_eq!(
        changed(&align.hunks[0].lines),
        [(LineKind::Added, None, Some(2), "x", Some(0))]
    );
    assert_eq!(align.hunks[0].blocks, [0]);
    assert_eq!(align.blocks[0].hunk, Some(0));
    assert_eq!(align.blocks[0].kind, BlockKind::Text);
}

#[test]
fn files_without_whitespace_changes_are_unchanged() {
    let (_fx, repo, revision) = scenario();
    let normal = diff(&repo, &revision);
    let hidden = hiding_whitespace(&repo, &revision);
    assert_eq!(file(&hidden, "src/real.py"), file(&normal, "src/real.py"));
}
