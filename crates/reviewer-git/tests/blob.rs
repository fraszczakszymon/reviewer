//! Offline blob reads for context expansion and full-file views.

mod common;

use common::{follow, oid, open};
use reviewer_git::{Error, LineSlice, Oid};
use reviewer_testkit::{Fixture, binary_content, numbered_lines, rename, symlink, write};

#[test]
fn reads_context_at_the_start_and_end_of_a_file() {
    let fx = Fixture::with_initial_files(vec![write("src/a.py", numbered_lines("line", 1..=20))]);
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));

    let start = repo.read_lines(&main, "src/a.py", 1..=3).unwrap().unwrap();
    assert_eq!(
        start,
        LineSlice {
            first_line: 1,
            lines: vec!["line 1".into(), "line 2".into(), "line 3".into()],
            total_lines: 20,
        }
    );
    // Expanding past either end clamps to the file.
    let end = repo
        .read_lines(&main, "src/a.py", 18..=25)
        .unwrap()
        .unwrap();
    assert_eq!((end.first_line, end.lines.len()), (18, 3));
    assert_eq!(end.lines.last().map(String::as_str), Some("line 20"));
    let from_zero = repo.read_lines(&main, "src/a.py", 0..=1).unwrap().unwrap();
    assert_eq!(from_zero.lines, ["line 1"]);
    let past = repo
        .read_lines(&main, "src/a.py", 30..=40)
        .unwrap()
        .unwrap();
    assert!(past.lines.is_empty());
    let whole = repo
        .read_lines(&main, "src/a.py", 1..=u32::MAX)
        .unwrap()
        .unwrap();
    assert_eq!(whole.lines.len(), 20);
}

#[test]
fn reads_a_renamed_file_on_both_sides_of_the_diff() {
    let fx =
        Fixture::with_initial_files(vec![write("old/name.py", numbered_lines("line", 1..=10))]);
    fx.create_branch("feature", "main");
    let mut edited = numbered_lines("line", 1..=10);
    edited.push_str("line 11\n");
    fx.commit(
        "feature",
        "rename",
        vec![
            rename("old/name.py", "new/name.py"),
            write("new/name.py", edited),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);

    let old = repo
        .read_lines(&revision.merge_base, "old/name.py", 9..=12)
        .unwrap()
        .unwrap();
    assert_eq!(old.lines, ["line 9", "line 10"]);
    let new = repo
        .read_lines(&revision.head, "new/name.py", 9..=12)
        .unwrap()
        .unwrap();
    assert_eq!(new.lines, ["line 9", "line 10", "line 11"]);
    assert_eq!(repo.read_file(&revision.head, "old/name.py").unwrap(), None);
    assert_eq!(
        repo.read_file(&revision.merge_base, "new/name.py").unwrap(),
        None
    );
}

#[test]
fn reads_bytes_symlinks_and_reports_what_is_not_a_file() {
    let fx = Fixture::with_initial_files(vec![
        write("bin/data", binary_content(4, 32)),
        symlink("link", "bin/data"),
        write("crlf.txt", "a\r\nb\r\n"),
    ]);
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));

    assert_eq!(
        repo.read_file(&main, "bin/data").unwrap(),
        Some(binary_content(4, 32))
    );
    assert_eq!(
        repo.read_file(&main, "link").unwrap(),
        Some(b"bin/data".to_vec())
    );
    assert_eq!(
        repo.read_lines(&main, "crlf.txt", 1..=2)
            .unwrap()
            .unwrap()
            .lines,
        ["a\r", "b\r"]
    );
    assert!(matches!(
        repo.read_file(&main, "bin"),
        Err(Error::NotAFile { .. })
    ));
    assert!(matches!(
        repo.read_file(&main, ""),
        Err(Error::Invalid { .. })
    ));
    let missing = Oid::new(&"1".repeat(40)).unwrap();
    assert!(matches!(
        repo.read_file(&missing, "bin/data"),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn sees_objects_fetched_after_the_repository_was_opened() {
    let fx = Fixture::new();
    let repo = open(&fx);
    // Prime the object store before the fetch.
    repo.read_file(&oid(&fx.branch_tip("main")), "README.md")
        .unwrap();

    let pr = fx.open_fork_pr("main", "fork", vec![write("new.txt", "fresh\n")]);
    let revision = follow(&fx, &repo, pr);
    assert_eq!(
        repo.read_file(&revision.head, "new.txt").unwrap(),
        Some(b"fresh\n".to_vec())
    );
}
