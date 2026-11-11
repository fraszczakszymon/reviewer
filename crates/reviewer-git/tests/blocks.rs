//! Change block normalization and identity.

mod common;

use common::{assert_blocks_cover_hunks, diff, file, follow, ids, open, texts};
use reviewer_git::{AppliedState, BlockKind, DiffOfDiffsChange, NoiseRules, diff_of_diffs};
use reviewer_testkit::{Fixture, binary_content, numbered_lines, rename, write, write_executable};

/// `n` numbered lines with some lines replaced.
fn lines_with(n: u32, replace: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = numbered_lines("line", 1..=n)
        .lines()
        .map(str::to_owned)
        .collect();
    for (index, text) in replace {
        lines[*index - 1] = (*text).to_owned();
    }
    lines.join("\n") + "\n"
}

/// A PR editing lines 20 and 40 of a 60-line file and adding a function to
/// another file; returns the fixture, PR number and its first revision's diff.
fn pr_fixture() -> (Fixture, u64) {
    let fx = Fixture::with_initial_files(vec![
        write("app/models.py", numbered_lines("line", 1..=60)),
        write(
            "app/views.py",
            "import os\n\n\ndef index():\n    return 'index'\n",
        ),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "feature",
        vec![
            write("app/models.py", lines_with(60, &[(20, "line twenty"), (40, "line forty")])),
            write(
                "app/views.py",
                "import os\n\n\ndef index():\n    return 'index'\n\n\ndef detail(pk):\n    return pk\n",
            ),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    (fx, pr)
}

#[test]
fn identity_survives_line_shifts() {
    let (fx, pr) = pr_fixture();
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));

    // The base grows above the change; the PR is rebased.
    let mut shifted = String::from("header 1\nheader 2\nheader 3\n");
    shifted.push_str(&numbered_lines("line", 1..=60));
    fx.commit("main", "header", vec![write("app/models.py", shifted)]);
    fx.rebase_pr(pr);
    let after = diff(&repo, &follow(&fx, &repo, pr));

    assert_eq!(ids(&before), ids(&after));
    let old = &file(&before, "app/models.py").blocks[0];
    let new = &file(&after, "app/models.py").blocks[0];
    assert_eq!(
        (old.old_start, new.old_start),
        (20, 23),
        "only line numbers moved"
    );
}

#[test]
fn identity_survives_context_changes() {
    let (fx, pr) = pr_fixture();
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));

    // The base edits lines right next to the PR's change (inside its context).
    fx.commit(
        "main",
        "neighbours",
        vec![write(
            "app/models.py",
            lines_with(60, &[(18, "line 18 edited"), (22, "line 22 edited")]),
        )],
    );
    fx.rebase_pr(pr);
    let after = diff(&repo, &follow(&fx, &repo, pr));

    assert_eq!(ids(&before), ids(&after));
    let context = |d: &reviewer_git::Diff| -> Vec<String> {
        file(d, "app/models.py").hunks[0]
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect()
    };
    assert_ne!(
        context(&before),
        context(&after),
        "the display hunk's context did change"
    );
}

#[test]
fn identity_survives_index_line_changes() {
    let (fx, pr) = pr_fixture();
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));

    // A far-away base edit changes both blob ids of the file.
    fx.commit(
        "main",
        "far edit",
        vec![write("app/models.py", lines_with(60, &[(1, "first line")]))],
    );
    fx.rebase_pr(pr);
    let after = diff(&repo, &follow(&fx, &repo, pr));

    let (old, new) = (
        file(&before, "app/models.py"),
        file(&after, "app/models.py"),
    );
    assert_ne!(old.old_oid, new.old_oid);
    assert_ne!(old.new_oid, new.new_oid);
    assert_eq!(ids(&before), ids(&after));
}

#[test]
fn whitespace_inside_a_changed_line_changes_identity() {
    let (fx, pr) = pr_fixture();
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));

    fx.amend_pr(
        pr,
        vec![write(
            "app/models.py",
            lines_with(60, &[(20, "line  twenty"), (40, "line forty")]),
        )],
    );
    let after = diff(&repo, &follow(&fx, &repo, pr));
    let delta = before.delta(&after);
    assert_eq!(delta.removed.len(), 1);
    assert_eq!(delta.added.len(), 1);
    assert_eq!(delta.unchanged.len(), ids(&before).len() - 1);

    // Trailing whitespace counts too.
    fx.amend_pr(
        pr,
        vec![write(
            "app/models.py",
            lines_with(60, &[(20, "line twenty "), (40, "line forty")]),
        )],
    );
    let trailing = diff(&repo, &follow(&fx, &repo, pr));
    assert_eq!(before.delta(&trailing).removed.len(), 1);
    assert_eq!(
        texts(&trailing, "app/models.py")[0],
        "-line 20\n+line twenty \n"
    );
}

#[test]
fn identical_blocks_get_distinct_occurrence_indexes() {
    let fx = Fixture::with_initial_files(vec![write("log.py", numbered_lines("step", 1..=30))]);
    fx.create_branch("feature", "main");
    let mut lines: Vec<String> = numbered_lines("step", 1..=30)
        .lines()
        .map(str::to_owned)
        .collect();
    lines.insert(20, "log()".into());
    lines.insert(5, "log()".into());
    fx.commit(
        "feature",
        "logging",
        vec![write("log.py", lines.join("\n") + "\n")],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let diff = diff(&repo, &follow(&fx, &repo, pr));

    let blocks = &file(&diff, "log.py").blocks;
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].id.hash, blocks[1].id.hash);
    assert_eq!((blocks[0].id.occurrence, blocks[1].id.occurrence), (0, 1));
    assert_eq!(ids(&diff).len(), 2);
}

#[test]
fn renamed_files_are_keyed_on_the_new_path() {
    let fx =
        Fixture::with_initial_files(vec![write("old/name.py", numbered_lines("line", 1..=20))]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "move",
        vec![
            rename("old/name.py", "new/name.py"),
            write("new/name.py", lines_with(20, &[(10, "line ten")])),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let diff = diff(&repo, &follow(&fx, &repo, pr));
    let blocks = &file(&diff, "new/name.py").blocks;
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].id.path, "new/name.py");
    assert_eq!(blocks[0].normalized, "-line 10\n+line ten\n");
}

#[test]
fn binary_changes_pure_renames_and_metadata_are_single_blocks() {
    let fx = Fixture::with_initial_files(vec![
        write("img.bin", binary_content(1, 100)),
        write("a.txt", "a\n"),
        write("run.sh", "echo\n"),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "misc",
        vec![
            write("img.bin", binary_content(9, 100)),
            rename("a.txt", "b.txt"),
            write_executable("run.sh", "echo\n"),
            write("empty.txt", ""),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    let diff = diff(&repo, &revision);
    assert_blocks_cover_hunks(&diff);

    let kinds: Vec<(String, BlockKind, usize)> = diff
        .files
        .iter()
        .map(|f| (f.path().to_owned(), f.blocks[0].kind, f.blocks.len()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("b.txt".to_owned(), BlockKind::PureRename, 1),
            ("empty.txt".to_owned(), BlockKind::Metadata, 1),
            ("img.bin".to_owned(), BlockKind::Binary, 1),
            ("run.sh".to_owned(), BlockKind::Metadata, 1),
        ]
    );
    let binary = &file(&diff, "img.bin").blocks[0];
    assert!(binary.normalized.starts_with("-binary ") && binary.normalized.contains("\n+binary "));
    assert_eq!(
        file(&diff, "empty.txt").blocks[0].normalized,
        "new file mode 100644\n"
    );
}

#[test]
fn a_type_change_keeps_its_deletion_and_creation_blocks_apart() {
    let fx = Fixture::with_initial_files(vec![write("link", "content\n")]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "symlink",
        vec![reviewer_testkit::symlink("link", "target")],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let diff = diff(&repo, &follow(&fx, &repo, pr));
    assert_blocks_cover_hunks(&diff);

    let f = file(&diff, "link");
    assert_eq!(f.status, reviewer_git::FileStatus::TypeChanged);
    assert_eq!(f.hunks.len(), 2);
    assert_eq!(
        texts(&diff, "link"),
        ["-content\n", "+target\n\\ No newline at end of file\n"]
    );
    assert_eq!(f.hunks[0].blocks, [0]);
    assert_eq!(f.hunks[1].blocks, [1]);
}

#[test]
fn display_hunks_group_blocks_and_derive_their_state() {
    let fx = Fixture::with_initial_files(vec![write("f.txt", numbered_lines("line", 1..=30))]);
    fx.create_branch("feature", "main");
    // Two changes three lines apart share one display hunk; a third is far away.
    fx.commit(
        "feature",
        "edits",
        vec![write(
            "f.txt",
            lines_with(30, &[(10, "ten"), (14, "fourteen"), (28, "twenty-eight")]),
        )],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let diff = diff(&repo, &follow(&fx, &repo, pr));
    assert_blocks_cover_hunks(&diff);

    let f = file(&diff, "f.txt");
    assert_eq!(f.blocks.len(), 3);
    assert_eq!(f.hunks.len(), 2);
    assert_eq!(f.hunks[0].blocks, [0, 1]);
    assert_eq!(f.hunks[1].blocks, [2]);
    assert_eq!(
        f.blocks.iter().map(|b| b.hunk).collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1)]
    );

    let first = f.blocks[0].id.clone();
    let applied = |id: &reviewer_git::BlockId| *id == first;
    assert_eq!(f.hunk_state(0, applied), AppliedState::PartiallyApplied);
    assert_eq!(f.hunk_state(1, applied), AppliedState::Unapplied);
    assert_eq!(f.state(applied), AppliedState::PartiallyApplied);
    assert_eq!(f.hunk_state(0, |_| true), AppliedState::Applied);
    assert_eq!(f.state(|_| true), AppliedState::Applied);
}

#[test]
fn a_reopened_block_shows_a_diff_of_diffs() {
    let (fx, pr) = pr_fixture();
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));
    fx.amend_pr(
        pr,
        vec![write(
            "app/models.py",
            lines_with(60, &[(20, "line 20, revised"), (40, "line forty")]),
        )],
    );
    let after = diff(&repo, &follow(&fx, &repo, pr));

    let previous = &file(&before, "app/models.py").blocks[0];
    let current = &file(&after, "app/models.py").blocks[0];
    assert_ne!(previous.id, current.id);
    let dod = diff_of_diffs(&previous.normalized, &current.normalized);
    let shown: Vec<(DiffOfDiffsChange, &str)> =
        dod.iter().map(|l| (l.change, l.text.as_str())).collect();
    assert_eq!(
        shown,
        [
            (DiffOfDiffsChange::Unchanged, "-line 20"),
            (DiffOfDiffsChange::Removed, "+line twenty"),
            (DiffOfDiffsChange::Added, "+line 20, revised"),
        ]
    );
}

#[test]
fn noise_files_count_as_one_block() {
    let fx = Fixture::with_initial_files(vec![
        write("package-lock.json", numbered_lines("\"dep\":", 1..=50)),
        write("src/app.ts", "export const a = 1;\n"),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "bump",
        vec![
            write(
                "package-lock.json",
                lines_with_prefix(50, &[(5, "x"), (25, "y"), (45, "z")]),
            ),
            write("src/app.ts", "export const a = 2;\n"),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    let diff = repo
        .diff_revision(&revision, &NoiseRules::default())
        .unwrap();
    assert_blocks_cover_hunks(&diff);

    let lock = file(&diff, "package-lock.json");
    assert!(lock.noise);
    assert_eq!(lock.hunks.len(), 3, "still viewable on demand");
    assert_eq!(lock.blocks.len(), 1);
    assert_eq!(lock.blocks[0].kind, BlockKind::Noise);
    assert!(lock.hunks.iter().all(|h| h.blocks == [0]));
    assert_eq!(lock.blocks[0].normalized.matches("@@\n").count(), 2);
    assert!(!file(&diff, "src/app.ts").noise);

    // Without the noise rule, the same file has one block per change.
    let plain = repo
        .diff(&revision.merge_base, &revision.head, |_| false)
        .unwrap();
    assert_eq!(file(&plain, "package-lock.json").blocks.len(), 3);
}

fn lines_with_prefix(n: u32, replace: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = numbered_lines("\"dep\":", 1..=n)
        .lines()
        .map(str::to_owned)
        .collect();
    for (index, text) in replace {
        lines[*index - 1] = (*text).to_owned();
    }
    lines.join("\n") + "\n"
}
