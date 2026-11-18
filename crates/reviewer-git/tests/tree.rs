//! Listing a commit's files (for the structure engine), offline.

mod common;

use common::{oid, open};
use reviewer_git::Oid;
use reviewer_testkit::{Fixture, binary_content, symlink, write};

#[test]
fn lists_a_commits_files_without_directories() {
    let fx = Fixture::with_initial_files(vec![
        write("modules/payroll/domain/shift.py", "class Shift: ...\n"),
        write("web/src/components/Button.tsx", "export {};\n"),
        write("bin/data", binary_content(3, 16)),
        symlink("link", "bin/data"),
        write("with space.txt", "x\n"),
    ]);
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));

    let files = repo.list_files(&main).unwrap();
    for path in [
        "bin/data",
        "link",
        "modules/payroll/domain/shift.py",
        "web/src/components/Button.tsx",
        "with space.txt",
    ] {
        assert!(files.iter().any(|p| p == path), "{path} not in {files:?}");
    }
    assert!(
        !files
            .iter()
            .any(|p| p == "modules" || p == "web/src" || p.ends_with('/')),
        "directories listed: {files:?}"
    );

    let missing = Oid::new(&"1".repeat(40)).unwrap();
    assert!(repo.list_files(&missing).is_err());
}

#[test]
fn lists_a_commits_regular_files_with_their_blobs() {
    let fx = Fixture::with_initial_files(vec![
        write("modules/payroll/domain/shift.py", "class Shift: ...\n"),
        write("same.py", "class Shift: ...\n"),
        symlink("link", "same.py"),
    ]);
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));

    let blobs = repo.list_blobs(&main).unwrap();
    let paths: Vec<&str> = blobs.iter().map(|blob| blob.path.as_str()).collect();
    assert!(paths.contains(&"modules/payroll/domain/shift.py"));
    assert!(!paths.contains(&"link"), "symlinks are left out");
    let shift = blobs.iter().find(|blob| blob.path == "same.py").unwrap();
    assert_eq!(shift.size, 17);
    // The same content is the same blob, read directly.
    assert!(blobs.iter().filter(|blob| blob.oid == shift.oid).count() == 2);
    assert_eq!(repo.read_blob(&shift.oid).unwrap(), b"class Shift: ...\n");
    assert!(repo.read_blob(&Oid::new(&"1".repeat(40)).unwrap()).is_err());
}
