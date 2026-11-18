//! Finding a phrase in a commit's files with `git grep` on its tree: offline, no checkout.

mod common;

use common::{oid, open};
use reviewer_git::{GrepLine, GrepOptions, Oid};
use reviewer_testkit::{Fixture, binary_content, write};

fn line(number: u32, occurrences: u32) -> GrepLine {
    GrepLine {
        number,
        occurrences,
    }
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| p.to_string()).collect()
}

fn fixture() -> (Fixture, Oid) {
    let fx = Fixture::with_initial_files(vec![
        write("src/a.py", "first\nHello world\nnothing\nhello Hello\n"),
        write("src/b.py", "HELLO\n"),
        write("docs/with space.md", "say hello\n"),
        write("odd/[brackets]*.txt", "hello there\n"),
        write("data.bin", binary_content(5, 64)),
        write("dash.txt", "-v flag\nhello\n"),
    ]);
    // A commit on a branch that is never checked out: grep reads the tree, not a worktree.
    fx.create_branch("feature", "main");
    let tip = fx.commit(
        "feature",
        "more",
        vec![
            write("src/b.py", "HELLO\nhello again\n"),
            write(
                "data.bin",
                [binary_content(6, 64), b"hello".to_vec()].concat(),
            ),
        ],
    );
    fx.user_fetch();
    (fx, oid(&tip))
}

#[test]
fn finds_lines_in_the_given_paths_in_their_order() {
    let (fx, commit) = fixture();
    let repo = open(&fx);
    let before = fx.snapshot(fx.clone_dir());

    let found = repo
        .grep(
            &commit,
            &paths(&[
                "src/b.py",
                "src/a.py",
                "docs/with space.md",
                "odd/[brackets]*.txt",
                "data.bin",
                "missing.py",
            ]),
            "hello",
            &GrepOptions {
                ignore_case: true,
                ..GrepOptions::default()
            },
        )
        .unwrap();

    let summary: Vec<(&str, &[GrepLine])> = found
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.lines.as_slice()))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("src/b.py", &[line(1, 1), line(2, 1)][..]),
            ("src/a.py", &[line(2, 1), line(4, 2)][..]),
            ("docs/with space.md", &[line(1, 1)][..]),
            // A literal path, not a glob.
            ("odd/[brackets]*.txt", &[line(1, 1)][..]),
        ],
        "binary files and missing paths are skipped; the branch's version is read"
    );
    assert!(!found.truncated);
    assert_eq!(
        fx.snapshot(fx.clone_dir()),
        before,
        "the worktree is untouched"
    );
}

#[test]
fn matches_case_when_asked_and_takes_any_phrase_literally() {
    let (fx, commit) = fixture();
    let repo = open(&fx);
    let all = paths(&["src/a.py", "src/b.py", "dash.txt"]);

    let exact = repo
        .grep(&commit, &all, "Hello", &GrepOptions::default())
        .unwrap();
    assert_eq!(exact.files.len(), 1);
    assert_eq!(exact.files[0].path, "src/a.py");
    assert_eq!(exact.files[0].lines, vec![line(2, 1), line(4, 1)]);

    let dash = repo
        .grep(&commit, &all, "-v", &GrepOptions::default())
        .unwrap();
    assert_eq!(dash.files.len(), 1);
    assert_eq!(dash.files[0].path, "dash.txt");

    let regex = repo
        .grep(&commit, &all, "h.llo", &GrepOptions::default())
        .unwrap();
    assert!(regex.files.is_empty(), "a fixed string, not a pattern");

    for nothing in ["", "two\nlines", "absent phrase"] {
        let found = repo
            .grep(&commit, &all, nothing, &GrepOptions::default())
            .unwrap();
        assert!(found.files.is_empty(), "{nothing:?}");
    }
}

#[test]
fn stops_at_the_bounds() {
    let (fx, commit) = fixture();
    let repo = open(&fx);
    let all = paths(&["src/a.py", "src/b.py", "docs/with space.md"]);

    let two = repo
        .grep(
            &commit,
            &all,
            "hello",
            &GrepOptions {
                ignore_case: true,
                max_files: 2,
                ..GrepOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        two.files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        ["src/a.py", "src/b.py"]
    );
    assert!(two.truncated);

    let one_line = repo
        .grep(
            &commit,
            &paths(&["src/a.py"]),
            "hello",
            &GrepOptions {
                ignore_case: true,
                max_lines_per_file: 1,
                ..GrepOptions::default()
            },
        )
        .unwrap();
    assert_eq!(one_line.files[0].lines, vec![line(2, 1)]);
    assert!(one_line.truncated);
}

#[test]
fn searches_many_paths_in_batches() {
    let fx = Fixture::with_initial_files(
        (0..250)
            .map(|n| write(&format!("files/f{n:03}.txt"), format!("file {n} end\n")))
            .collect(),
    );
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));
    let all: Vec<String> = (0..250)
        .rev()
        .map(|n| format!("files/f{n:03}.txt"))
        .collect();

    let found = repo
        .grep(&main, &all, "file", &GrepOptions::default())
        .unwrap();
    assert_eq!(found.files.len(), 100);
    assert_eq!(found.files[0].path, "files/f249.txt", "in the given order");
    assert!(found.truncated);

    let deep = repo
        .grep(&main, &all, "file 7 end", &GrepOptions::default())
        .unwrap();
    assert_eq!(deep.files.len(), 1, "found past the first batch");
    assert!(!deep.truncated);

    let missing = Oid::new(&"1".repeat(40)).unwrap();
    assert!(
        repo.grep(&missing, &all, "file", &GrepOptions::default())
            .is_err()
    );
}

#[test]
fn greps_the_whole_tree_with_each_lines_text() {
    let (fx, tip) = fixture();
    let repo = open(&fx);
    let options = reviewer_git::TreeGrepOptions {
        ignore_case: true,
        max_lines_per_file: 10,
        max_lines: 100,
    };
    let found = repo.grep_tree(&tip, "hello", &options).unwrap();
    let lines: Vec<(&str, u32, &str)> = found
        .lines
        .iter()
        .map(|line| (line.path.as_str(), line.number, line.text.as_str()))
        .collect();
    assert!(lines.contains(&("src/b.py", 2, "hello again")));
    assert!(lines.contains(&("docs/with space.md", 1, "say hello")));
    assert!(
        !lines.iter().any(|(path, ..)| *path == "data.bin"),
        "binary files are skipped"
    );
    assert!(!found.truncated);

    // Case matters without ignore_case; bounds cut the result short.
    let exact = reviewer_git::TreeGrepOptions {
        ignore_case: false,
        max_lines_per_file: 10,
        max_lines: 1,
    };
    let found = repo.grep_tree(&tip, "HELLO", &exact).unwrap();
    assert_eq!(found.lines.len(), 1);
    assert_eq!(found.lines[0].path, "src/b.py");
    assert!(repo.grep_tree(&tip, "Hello", &exact).unwrap().truncated);
    assert!(repo.grep_tree(&tip, "", &options).unwrap().lines.is_empty());
    assert!(
        repo.grep_tree(&tip, "nowhere to be found", &options)
            .unwrap()
            .lines
            .is_empty()
    );
}
