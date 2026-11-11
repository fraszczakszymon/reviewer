//! Three-dot diffs: file list, display hunks and line numbers, and immunity
//! to the user's git configuration.

mod common;

use common::{assert_blocks_cover_hunks, diff, file, follow, open, paths};
use reviewer_git::{BlockKind, DiffLine, FileStatus, LineKind, NoiseRules, Revision};
use reviewer_testkit::{
    Fixture, binary_content, delete, numbered_lines, rename, write, write_executable,
};

const FROB_OLD: &str = "#include <stdio.h>\n\n// Frobs foo heartily\nint frobnitz(int foo)\n{\n    int i;\n    for(i = 0; i < 10; i++)\n    {\n        printf(\"Your answer is: \");\n        printf(\"%d\\n\", foo);\n    }\n}\n\nint fact(int n)\n{\n    if(n > 1)\n    {\n        return fact(n-1) * n;\n    }\n    return 1;\n}\n\nint main(int argc, char **argv)\n{\n    frobnitz(fact(10));\n}\n";
const FROB_NEW: &str = "#include <stdio.h>\n\nint fib(int n)\n{\n    if(n > 2)\n    {\n        return fib(n-1) + fib(n-2);\n    }\n    return 1;\n}\n\n// Frobs foo heartily\nint frobnitz(int foo)\n{\n    int i;\n    for(i = 0; i < 10; i++)\n    {\n        printf(\"%d\\n\", foo);\n    }\n}\n\nint main(int argc, char **argv)\n{\n    frobnitz(fib(10));\n}\n";

/// A PR with a rename with edits, a pure rename, a binary change, a deleted
/// file, a new file, a mode change and a file whose diff depends on the
/// algorithm. The base moved on after the PR branched.
fn scenario() -> (Fixture, reviewer_git::Repo, Revision) {
    let fx = Fixture::with_initial_files(vec![
        write("src/service.py", numbered_lines("line", 1..=30)),
        write("docs/guide.md", "# Guide\n\nRead me.\n"),
        write("assets/logo.png", binary_content(1, 200)),
        write("old/legacy.txt", numbered_lines("legacy", 1..=5)),
        write("scripts/run.sh", "#!/bin/sh\necho run\n"),
        write("src/frob.c", FROB_OLD),
    ]);
    fx.create_branch("feature", "main");
    let mut edited: Vec<String> = numbered_lines("line", 1..=30)
        .lines()
        .map(str::to_owned)
        .collect();
    edited[9] = "line ten".into();
    edited.insert(20, "inserted".into());
    fx.commit(
        "feature",
        "reorganize",
        vec![
            rename("src/service.py", "src/services/payroll.py"),
            write("src/services/payroll.py", edited.join("\n") + "\n"),
            rename("docs/guide.md", "docs/handbook.md"),
            write("assets/logo.png", binary_content(2, 200)),
            delete("old/legacy.txt"),
            write("src/new_module.py", "def answer():\n    return 42\n"),
            write("notes/spaced name ż.txt", "zażółć\n"),
            write_executable("scripts/run.sh", "#!/bin/sh\necho run\n"),
            write("src/frob.c", FROB_NEW),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    // Base-only changes must not show up (three-dot semantics).
    fx.commit(
        "main",
        "unrelated base work",
        vec![write("base-only.txt", "base\n")],
    );
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    (fx, repo, revision)
}

fn line(
    kind: LineKind,
    old: Option<u32>,
    new: Option<u32>,
    text: &str,
) -> (LineKind, Option<u32>, Option<u32>, String) {
    (kind, old, new, text.to_owned())
}

fn simplify(lines: &[DiffLine]) -> Vec<(LineKind, Option<u32>, Option<u32>, String)> {
    lines
        .iter()
        .map(|l| (l.kind, l.old_line, l.new_line, l.text.clone()))
        .collect()
}

#[test]
fn lists_every_kind_of_file_change() {
    let (_fx, repo, revision) = scenario();
    let diff = diff(&repo, &revision);
    assert_eq!(
        paths(&diff),
        [
            "assets/logo.png",
            "docs/handbook.md",
            "notes/spaced name ż.txt",
            "old/legacy.txt",
            "scripts/run.sh",
            "src/frob.c",
            "src/new_module.py",
            "src/services/payroll.py",
        ],
        "three-dot: base-only.txt is not part of the PR"
    );
    assert_blocks_cover_hunks(&diff);

    let binary = file(&diff, "assets/logo.png");
    assert_eq!(binary.status, FileStatus::Modified);
    assert!(binary.binary);
    assert!(binary.hunks.is_empty());
    assert_eq!(binary.blocks.len(), 1);
    assert_eq!(binary.blocks[0].kind, BlockKind::Binary);

    let pure = file(&diff, "docs/handbook.md");
    assert_eq!(pure.status, FileStatus::Renamed);
    assert_eq!(pure.old_path.as_deref(), Some("docs/guide.md"));
    assert_eq!(pure.similarity, Some(100));
    assert!(pure.pure_rename && !pure.binary);
    assert!(pure.hunks.is_empty());
    assert_eq!(pure.blocks.len(), 1);
    assert_eq!(pure.blocks[0].kind, BlockKind::PureRename);
    assert_eq!(
        pure.blocks[0].normalized,
        "rename from docs/guide.md\nrename to docs/handbook.md\n"
    );

    let deleted = file(&diff, "old/legacy.txt");
    assert_eq!(deleted.status, FileStatus::Deleted);
    assert_eq!(deleted.new_path, None);
    assert_eq!(deleted.new_oid, None);
    assert_eq!((deleted.additions, deleted.deletions), (0, 5));
    assert_eq!(deleted.hunks.len(), 1);
    assert_eq!(deleted.hunks[0].header(), "@@ -1,5 +0,0 @@");
    assert_eq!(
        deleted.hunks[0]
            .lines
            .iter()
            .map(|l| l.old_line)
            .collect::<Vec<_>>(),
        (1..=5).map(Some).collect::<Vec<_>>()
    );
    assert_eq!(deleted.blocks[0].id.path, "old/legacy.txt");

    let added = file(&diff, "src/new_module.py");
    assert_eq!(added.status, FileStatus::Added);
    assert_eq!(added.old_path, None);
    assert_eq!(added.old_mode, None);
    assert_eq!(added.new_mode.as_deref(), Some("100644"));
    assert_eq!(added.hunks[0].header(), "@@ -0,0 +1,2 @@");
    assert_eq!(
        simplify(&added.hunks[0].lines),
        vec![
            line(LineKind::Added, None, Some(1), "def answer():"),
            line(LineKind::Added, None, Some(2), "    return 42"),
        ]
    );

    let unicode = file(&diff, "notes/spaced name ż.txt");
    assert_eq!(unicode.status, FileStatus::Added);
    assert_eq!(unicode.hunks[0].lines[0].text, "zażółć");

    let mode = file(&diff, "scripts/run.sh");
    assert_eq!(mode.status, FileStatus::Modified);
    assert_eq!(
        (mode.old_mode.as_deref(), mode.new_mode.as_deref()),
        (Some("100644"), Some("100755"))
    );
    assert!(mode.hunks.is_empty());
    assert_eq!(mode.blocks[0].kind, BlockKind::Metadata);
    assert_eq!(
        mode.blocks[0].normalized,
        "old mode 100644\nnew mode 100755\n"
    );
}

#[test]
fn rename_with_edits_has_numbered_display_hunks() {
    let (_fx, repo, revision) = scenario();
    let diff = diff(&repo, &revision);
    let renamed = file(&diff, "src/services/payroll.py");
    assert_eq!(renamed.status, FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some("src/service.py"));
    assert!(!renamed.pure_rename);
    assert!(renamed.similarity.is_some_and(|s| (50..100).contains(&s)));
    assert_eq!((renamed.additions, renamed.deletions), (2, 1));

    let headers: Vec<String> = renamed.hunks.iter().map(|h| h.header()).collect();
    assert_eq!(headers, ["@@ -7,7 +7,7 @@", "@@ -18,6 +18,7 @@"]);
    assert_eq!(
        simplify(&renamed.hunks[0].lines),
        vec![
            line(LineKind::Context, Some(7), Some(7), "line 7"),
            line(LineKind::Context, Some(8), Some(8), "line 8"),
            line(LineKind::Context, Some(9), Some(9), "line 9"),
            line(LineKind::Removed, Some(10), None, "line 10"),
            line(LineKind::Added, None, Some(10), "line ten"),
            line(LineKind::Context, Some(11), Some(11), "line 11"),
            line(LineKind::Context, Some(12), Some(12), "line 12"),
            line(LineKind::Context, Some(13), Some(13), "line 13"),
        ]
    );
    assert_eq!(
        simplify(&renamed.hunks[1].lines),
        vec![
            line(LineKind::Context, Some(18), Some(18), "line 18"),
            line(LineKind::Context, Some(19), Some(19), "line 19"),
            line(LineKind::Context, Some(20), Some(20), "line 20"),
            line(LineKind::Added, None, Some(21), "inserted"),
            line(LineKind::Context, Some(21), Some(22), "line 21"),
            line(LineKind::Context, Some(22), Some(23), "line 22"),
            line(LineKind::Context, Some(23), Some(24), "line 23"),
        ]
    );

    // Each hunk holds one change block, keyed on the new path.
    assert_eq!(renamed.blocks.len(), 2);
    assert_eq!(renamed.hunks[0].blocks, [0]);
    assert_eq!(renamed.hunks[1].blocks, [1]);
    assert_eq!(renamed.blocks[0].normalized, "-line 10\n+line ten\n");
    assert_eq!(renamed.blocks[1].normalized, "+inserted\n");
    assert!(
        renamed
            .blocks
            .iter()
            .all(|b| b.id.path == "src/services/payroll.py")
    );
    assert_eq!(
        (
            renamed.blocks[1].old_start,
            renamed.blocks[1].old_lines,
            renamed.blocks[1].new_start,
            renamed.blocks[1].new_lines
        ),
        (21, 0, 21, 1)
    );
}

#[test]
fn user_git_configuration_cannot_change_the_diff() {
    let (fx, repo, revision) = scenario();
    let clean = diff(&repo, &revision);

    let order_file = fx.root().join("order.txt");
    std::fs::write(&order_file, "src/*\nnotes/*\n").unwrap();
    for (key, value) in [
        ("diff.algorithm", "patience"),
        ("diff.indentHeuristic", "false"),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.srcPrefix", "SRC/"),
        ("diff.dstPrefix", "DST/"),
        ("diff.renames", "false"),
        ("diff.renameLimit", "1"),
        ("diff.context", "8"),
        ("diff.interHunkContext", "20"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.orderFile", order_file.to_str().unwrap()),
        ("diff.relative", "true"),
        ("diff.external", "echo"),
        ("diff.submodule", "log"),
        ("diff.ignoreSubmodules", "all"),
        ("diff.upper.textconv", "tr a-z A-Z"),
        ("diff.upper.binary", "true"),
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("core.quotePath", "false"),
        ("core.bigFileThreshold", "10"),
        ("core.pager", "cat -n"),
        ("pager.diff", "true"),
    ] {
        fx.set_user_config(key, value);
    }
    // Global attributes that would route every file through the textconv driver.
    fx.write_user_attributes("* diff=upper\n*.py -diff\n");
    // The clone's own config and working-tree attributes, too.
    fx.clone_git(&["config", "diff.algorithm", "histogram"]);
    std::fs::write(fx.clone_dir().join(".gitattributes"), "* -diff\n").unwrap();

    // The configuration really is hostile to a plain `git diff`…
    let range = format!("{}..{}", revision.merge_base, revision.head);
    let stock = fx.git(fx.clone_dir(), &["diff", &range]);
    let user = fx.user_git(fx.clone_dir(), &["diff", &range]);
    assert_ne!(stock, user);

    // …but not to ours.
    let hostile = open(&fx)
        .diff_revision(&revision, &NoiseRules::default())
        .unwrap();
    assert_eq!(hostile, clean);
}

#[test]
fn the_myers_diff_matches_stock_git() {
    let (fx, repo, revision) = scenario();
    let diff = diff(&repo, &revision);
    let frob = file(&diff, "src/frob.c");
    let range = format!("{}..{}", revision.merge_base, revision.head);
    let stock = fx.git(fx.clone_dir(), &["diff", "-M", &range, "--", "src/frob.c"]);
    let headers: Vec<String> = stock
        .lines()
        .filter(|l| l.starts_with("@@ "))
        .map(|l| l.split(" @@").next().unwrap().to_owned() + " @@")
        .collect();
    assert_eq!(
        frob.hunks.iter().map(|h| h.header()).collect::<Vec<_>>(),
        headers
    );
    let body: Vec<String> = stock
        .lines()
        .skip_while(|l| !l.starts_with("@@ "))
        .filter(|l| !l.starts_with("@@ "))
        .map(str::to_owned)
        .collect();
    let ours: Vec<String> = frob
        .hunks
        .iter()
        .flat_map(|h| &h.lines)
        .map(|l| {
            let prefix = match l.kind {
                LineKind::Context => ' ',
                LineKind::Removed => '-',
                LineKind::Added => '+',
            };
            format!("{prefix}{}", l.text)
        })
        .collect();
    assert_eq!(ours, body);
}

#[test]
fn missing_newline_at_end_of_file_is_tracked() {
    let fx = Fixture::with_initial_files(vec![write("a.txt", "one\ntwo")]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "newline",
        vec![write("a.txt", "one\ntwo\nthree")],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    let diff = diff(&repo, &revision);
    let f = file(&diff, "a.txt");
    let flags: Vec<(LineKind, bool)> = f.hunks[0]
        .lines
        .iter()
        .map(|l| (l.kind, l.no_newline))
        .collect();
    assert_eq!(
        flags,
        [
            (LineKind::Context, false),
            (LineKind::Removed, true),
            (LineKind::Added, false),
            (LineKind::Added, true),
        ]
    );
    assert_eq!(
        f.blocks[0].normalized,
        "-two\n\\ No newline at end of file\n+two\n+three\n\\ No newline at end of file\n"
    );
}

#[test]
fn changed_paths_lists_the_new_side() {
    let (_fx, repo, revision) = scenario();
    let listed = repo
        .changed_paths(&revision.merge_base, &revision.head)
        .unwrap();
    assert_eq!(listed, paths(&diff(&repo, &revision)));
}
