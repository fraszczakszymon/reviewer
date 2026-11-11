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
