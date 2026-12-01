//! An older git (Apple's 2.39 on macOS 14 and 15): no `git --attr-source` (2.42) and no
//! `check-attr --source` (2.40). Diffs and noise detection still work, reading attributes from
//! the clone's checkout instead of the commit.
//!
//! A shim named `git` stands in for it: it says it's 2.39.5, refuses those two options as an
//! older git does, and passes everything else to the real git.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{diff, file, follow};
use reviewer_git::{Git, Repo};
use reviewer_testkit::{Fixture, write};

/// A directory holding the shim, to put first on PATH.
fn old_git_shim(fx: &Fixture, real_git: &Path) -> PathBuf {
    let dir = fx.scratch_path("old-git");
    std::fs::create_dir_all(&dir).unwrap();
    let shim = dir.join("git");
    let script = format!(
        r#"#!/bin/sh
check_attr=0
for arg in "$@"; do
  case "$arg" in
    version) echo "git version 2.39.5 (Apple Git-154)"; exit 0 ;;
    --attr-source=*) echo "unknown option: $arg" >&2; exit 129 ;;
    check-attr) check_attr=1 ;;
    --source) if [ $check_attr = 1 ]; then echo "error: unknown option \`source'" >&2; exit 129; fi ;;
  esac
done
exec "{}" "$@"
"#,
        real_git.display()
    );
    std::fs::write(&shim, script).unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("git on PATH")
}

#[test]
fn an_older_git_still_diffs_and_finds_noise_from_the_checkout() {
    // `.gitattributes` on main, so the clone's checkout (and its index) has it.
    let fx = Fixture::with_initial_files(vec![
        write(".gitattributes", "generated/** linguist-generated\n"),
        write("README.md", "readme\n"),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "feature",
        vec![
            write("src/app.py", "print('hi')\n"),
            write("generated/client.ts", "export const x = 1;\n"),
        ],
    );
    let pr = fx.open_pr("feature", "main");

    let real = real_git();
    let shim = old_git_shim(&fx, &real);
    let path = std::env::join_paths(
        std::iter::once(shim).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let git = Git::new().with_envs(fx.git_env()).with_path(path);
    assert_eq!(
        git.known_version().map(|v| (v.major, v.minor)),
        Some((2, 39))
    );
    let repo = Repo::open(git, fx.clone_dir()).expect("open clone");

    let revision = follow(&fx, &repo, pr);
    let diff = diff(&repo, &revision);
    assert!(!file(&diff, "src/app.py").noise);
    assert!(file(&diff, "generated/client.ts").noise);
}
