//! Worktrees for the editor launcher: the user's own, and managed ones.

mod common;

use common::{follow, oid, open};
use reviewer_git::Error;
use reviewer_testkit::{Fixture, write};

fn pr_with_two_revisions(fx: &Fixture) -> (u64, String, String) {
    fx.create_branch("feature", "main");
    let first = fx.commit("feature", "first", vec![write("app.py", "v1\n")]);
    let pr = fx.open_pr("feature", "main");
    let second = fx.commit("feature", "second", vec![write("app.py", "v2\n")]);
    (pr, first, second)
}

#[test]
fn lists_worktrees_with_their_heads() {
    let fx = Fixture::new();
    let (_, first, _) = pr_with_two_revisions(&fx);
    let wt = fx.add_worktree_branch("wt-feature", "local-feature", &first);
    let repo = open(&fx);

    let worktrees = repo.worktrees().unwrap();
    assert_eq!(worktrees.len(), 2);
    assert_eq!(worktrees[0].path, fx.clone_dir());
    assert_eq!(worktrees[0].head, Some(oid(&fx.branch_tip("main"))));
    assert_eq!(worktrees[0].branch.as_deref(), Some("refs/heads/main"));
    assert_eq!(worktrees[1].path, wt);
    assert_eq!(worktrees[1].head, Some(oid(&first)));
    assert!(!worktrees[1].detached);

    // The user's worktree is preferred when it sits exactly at the pinned head.
    assert_eq!(
        repo.worktree_at(&oid(&first)).unwrap().map(|w| w.path),
        Some(wt)
    );
    assert_eq!(repo.worktree_at(&oid(&fx.pr_head(1))).unwrap(), None);
}

#[test]
fn managed_worktree_lifecycle() {
    let fx = Fixture::new();
    let (pr, _, _) = pr_with_two_revisions(&fx);
    let repo = open(&fx);
    let rev1 = follow(&fx, &repo, pr);
    let user_before = fx.snapshot(fx.clone_dir());
    let path = fx.scratch_path("managed/pr-1");

    // Create at the pinned head.
    repo.add_managed_worktree(&path, &rev1.head).unwrap();
    assert_eq!(
        std::fs::read_to_string(path.join("app.py")).unwrap(),
        "v2\n"
    );
    let managed = repo.worktree_at(&rev1.head).unwrap().expect("listed");
    assert_eq!(managed.path, path);
    assert!(managed.detached && managed.branch.is_none());

    // Move it when the review moves to a newer revision; stray edits are dropped.
    std::fs::write(path.join("app.py"), "scribbles\n").unwrap();
    std::fs::write(path.join("notes.txt"), "kept\n").unwrap();
    fx.push_to_pr(
        pr,
        "third",
        vec![write("app.py", "v3\n"), write("extra.py", "x\n")],
    );
    let rev2 = follow(&fx, &repo, pr);
    repo.move_managed_worktree(&path, &rev2.head).unwrap();
    assert_eq!(
        std::fs::read_to_string(path.join("app.py")).unwrap(),
        "v3\n"
    );
    assert!(path.join("extra.py").exists());
    assert_eq!(
        repo.worktree_at(&rev2.head).unwrap().map(|w| w.path),
        Some(path.clone())
    );

    // Remove it on unfollow; removing again is fine.
    repo.remove_managed_worktree(&path).unwrap();
    assert!(!path.exists());
    assert_eq!(repo.worktrees().unwrap().len(), 1);
    repo.remove_managed_worktree(&path).unwrap();

    assert_eq!(
        fx.snapshot(fx.clone_dir()),
        user_before,
        "the user's clone is untouched"
    );
}

#[test]
fn removing_a_managed_worktree_whose_folder_is_gone_prunes_it() {
    let fx = Fixture::new();
    let repo = open(&fx);
    let path = fx.scratch_path("managed/gone");
    repo.add_managed_worktree(&path, &oid(&fx.branch_tip("main")))
        .unwrap();
    std::fs::remove_dir_all(&path).unwrap();
    assert!(repo.worktrees().unwrap()[1].prunable);
    repo.remove_managed_worktree(&path).unwrap();
    assert_eq!(repo.worktrees().unwrap().len(), 1);
}

#[test]
fn refuses_to_move_or_remove_the_users_worktrees() {
    let fx = Fixture::new();
    let (_, first, second) = pr_with_two_revisions(&fx);
    let wt = fx.add_worktree_branch("wt-user", "mine", &first);
    let repo = open(&fx);
    let before = fx.snapshot(&wt);

    for path in [wt.as_path(), fx.clone_dir()] {
        assert!(matches!(
            repo.move_managed_worktree(path, &oid(&second)),
            Err(Error::NotManagedWorktree(_))
        ));
        assert!(matches!(
            repo.remove_managed_worktree(path),
            Err(Error::NotManagedWorktree(_))
        ));
    }
    let not_a_worktree = fx.root().join("home");
    assert!(matches!(
        repo.remove_managed_worktree(&not_a_worktree),
        Err(Error::NotManagedWorktree(_))
    ));
    assert_eq!(fx.snapshot(&wt), before);
}

#[test]
fn managed_checkouts_do_not_run_hooks() {
    let fx = Fixture::new();
    let hooks = fx.clone_dir().join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let marker = fx.root().join("hook-ran");
    let hook = hooks.join("post-checkout");
    std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = open(&fx);
    let path = fx.scratch_path("managed/hooks");
    repo.add_managed_worktree(&path, &oid(&fx.branch_tip("main")))
        .unwrap();
    repo.move_managed_worktree(&path, &oid(&fx.branch_tip("main")))
        .unwrap();
    assert!(!marker.exists());

    // The hook is live: a plain `git worktree add` runs it.
    let plain = fx.scratch_path("plain").to_string_lossy().into_owned();
    fx.clone_git(&["worktree", "add", "--quiet", "--detach", &plain, "main"]);
    assert!(marker.exists());
}
