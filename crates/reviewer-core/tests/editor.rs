//! Where files open in an editor (ticket 13), driven through the core service API against real
//! fixture repositories: the user's worktree at exactly the pinned head when there is one, else a
//! managed worktree that follows revision moves and goes away on unfollow — never touching the
//! user's own worktrees.

mod support;

use std::path::{Path, PathBuf};

use reviewer_core::{Core, CoreError, EditorLocation, RepositoryId, WorktreeKind};
use reviewer_testkit::write;
use support::review::sync_new_revision;
use support::scenario::Scenario;

/// A followed PR from `feature` that edits `app/models.py` and adds `app/new.py`.
fn followed_pr(s: &Scenario) -> (Core, RepositoryId, u64) {
    s.fx.commit(
        "main",
        "app",
        vec![write("app/models.py", "one\ntwo\nthree\n")],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![
            write("app/models.py", "one\nTWO\nthree\n"),
            write("app/new.py", "new\n"),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    (core, id, pr)
}

fn open(core: &Core, id: RepositoryId, pr: u64) -> EditorLocation {
    core.editor_location(id, pr, "app/models.py", Some(2))
        .unwrap()
}

/// Pushes a commit to the PR, syncs it in and moves the review to it. Returns the new head.
fn push_and_move(s: &Scenario, core: &Core, id: RepositoryId, pr: u64, models: &str) -> String {
    let pushed =
        s.fx.push_to_pr(pr, "more work", vec![write("app/models.py", models)]);
    s.github.push(&s.repo.pr(pr), &pushed);
    let revision = sync_new_revision(core, pr);
    core.move_to_revision(id, pr, revision).unwrap();
    pushed
}

fn head_of(s: &Scenario, folder: &str) -> String {
    s.fx.git(Path::new(folder), &["rev-parse", "HEAD"])
}

fn is_detached(s: &Scenario, folder: &str) -> bool {
    s.fx.try_git(Path::new(folder), &["symbolic-ref", "-q", "HEAD"])
        .is_err()
}

/// The clone's worktrees as git lists them.
fn listed_worktrees(s: &Scenario) -> Vec<PathBuf> {
    s.fx.clone_git(&["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_user_worktree_at_exactly_the_pinned_head_is_preferred() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    let head = s.fx.pr_head(pr);

    // A worktree one commit short of the pinned head doesn't count.
    s.fx.add_worktree("almost", &format!("{head}~1"));
    assert_eq!(open(&core, id, pr).kind, WorktreeKind::Managed);

    let yours = s.fx.add_worktree("feature-review", &head);
    let location = open(&core, id, pr);
    assert_eq!(location.kind, WorktreeKind::Yours);
    assert_eq!(Path::new(&location.folder), yours);
    assert_eq!(
        Path::new(&location.file),
        yours.join("app/models.py").as_path()
    );
    assert_eq!(location.line, Some(2));
    assert_eq!(location.head_oid, head);
}

#[test]
fn otherwise_a_managed_worktree_is_created_at_the_pinned_head_and_reused() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    let head = s.fx.pr_head(pr);

    let location = open(&core, id, pr);
    assert_eq!(location.kind, WorktreeKind::Managed);
    assert_eq!(location.head_oid, head);
    // In Reviewer's own folder, not next to the user's clone.
    assert!(!Path::new(&location.folder).starts_with(s.fx.root()));
    assert!(location.folder.ends_with("/worktrees/acme/widgets/pr-1"));
    assert_eq!(head_of(&s, &location.folder), head);
    assert!(is_detached(&s, &location.folder));
    assert_eq!(
        Path::new(&location.file),
        Path::new(&location.folder).join("app/models.py")
    );
    assert_eq!(read(&location.file), "one\nTWO\nthree\n");

    // Opening again reuses it (an untracked file in it survives), for any file of the PR.
    let marker = Path::new(&location.folder).join("scratch.txt");
    std::fs::write(&marker, "notes").unwrap();
    let again = core.editor_location(id, pr, "app/new.py", None).unwrap();
    assert_eq!(again.folder, location.folder);
    assert_eq!(again.line, None);
    assert_eq!(read(&again.file), "new\n");
    assert!(marker.exists());

    // It's Reviewer's, not one of the repository's folders.
    let folders = core.repository(id).unwrap().folders;
    assert_eq!(folders.len(), 1);
    assert_eq!(Path::new(&folders[0].path), s.fx.clone_dir());
}

#[test]
fn the_managed_worktree_moves_with_the_review() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    let location = open(&core, id, pr);
    let first = location.head_oid.clone();

    let pushed = s.fx.push_to_pr(
        pr,
        "more work",
        vec![write("app/models.py", "one\nTWO\nthree\nfour\n")],
    );
    s.github.push(&s.repo.pr(pr), &pushed);
    let revision = sync_new_revision(&core, pr);
    // A new revision alone doesn't move it: the review is still pinned to the first one.
    assert_eq!(head_of(&s, &location.folder), first);

    core.move_to_revision(id, pr, revision).unwrap();
    assert_eq!(head_of(&s, &location.folder), pushed);
    assert!(is_detached(&s, &location.folder));
    assert_eq!(read(&location.file), "one\nTWO\nthree\nfour\n");

    // Moving back moves it back.
    core.move_to_revision(id, pr, 1).unwrap();
    assert_eq!(head_of(&s, &location.folder), first);
    let reopened = open(&core, id, pr);
    assert_eq!(reopened.folder, location.folder);
    assert_eq!(reopened.head_oid, first);
}

#[test]
fn unfollowing_removes_the_managed_worktree() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    let location = open(&core, id, pr);
    assert!(listed_worktrees(&s).contains(&PathBuf::from(&location.folder)));

    core.unfollow_pull_request(id, pr).unwrap();
    assert!(!Path::new(&location.folder).exists());
    // Its now empty `<owner>/<repo>` folder goes too.
    assert!(!Path::new(&location.folder).parent().unwrap().exists());
    assert_eq!(listed_worktrees(&s), vec![s.fx.clone_dir().to_path_buf()]);

    // Following again starts from scratch.
    core.follow_pull_request(id, pr).unwrap();
    let again = open(&core, id, pr);
    assert_eq!(again.folder, location.folder);
    assert_eq!(head_of(&s, &again.folder), s.fx.pr_head(pr));
}

#[test]
fn removing_the_repository_removes_its_managed_worktrees() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    s.fx.create_branch("other", "main");
    s.fx.commit("other", "other work", vec![write("app/models.py", "1\n")]);
    let other = s.fx.open_pr("other", "main");
    s.publish(other);
    core.follow_pull_request(id, other).unwrap();
    let first = open(&core, id, pr);
    let second = open(&core, id, other);
    assert_ne!(first.folder, second.folder);

    core.remove_repository(id).unwrap();
    assert!(!Path::new(&first.folder).exists());
    assert!(!Path::new(&second.folder).exists());
    assert_eq!(listed_worktrees(&s), vec![s.fx.clone_dir().to_path_buf()]);
}

#[test]
fn a_managed_worktree_whose_folder_was_deleted_is_created_again() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    let location = open(&core, id, pr);
    std::fs::remove_dir_all(&location.folder).unwrap();

    let again = open(&core, id, pr);
    assert_eq!(again.folder, location.folder);
    assert_eq!(head_of(&s, &again.folder), s.fx.pr_head(pr));
    assert_eq!(read(&again.file), "one\nTWO\nthree\n");
}

#[test]
fn the_users_worktrees_are_never_touched() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    // The clone with an uncommitted edit, a worktree on a branch, and a detached one elsewhere.
    std::fs::write(
        s.fx.clone_dir().join("README.md"),
        "# Fixture\nwork in progress\n",
    )
    .unwrap();
    let branch =
        s.fx.add_worktree_branch("topic", "topic", &s.fx.branch_tip("main"));
    let detached = s.fx.add_worktree("elsewhere", &s.fx.branch_tip("main"));
    let users = [s.fx.clone_dir().to_path_buf(), branch, detached];
    let before: Vec<_> = users.iter().map(|path| s.fx.snapshot(path)).collect();

    // Create the managed worktree, move it, then reach a head the user has a worktree at.
    open(&core, id, pr);
    let pushed = push_and_move(&s, &core, id, pr, "one\nTWO\nthree\nfour\n");
    open(&core, id, pr);
    // Added without `git fetch` (which would move the user's remote-tracking refs): Reviewer
    // already brought the commit into the clone.
    let at_head = s.fx.root().join("at-head");
    s.fx.clone_git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        at_head.to_str().unwrap(),
        &pushed,
    ]);
    let at_head_before = s.fx.snapshot(&at_head);
    assert_eq!(open(&core, id, pr).kind, WorktreeKind::Yours);
    core.move_to_revision(id, pr, 1).unwrap();
    open(&core, id, pr);
    core.unfollow_pull_request(id, pr).unwrap();

    let after: Vec<_> = users.iter().map(|path| s.fx.snapshot(path)).collect();
    assert_eq!(before, after);
    assert_eq!(s.fx.snapshot(&at_head), at_head_before);
    let mut expected = users.to_vec();
    expected.push(at_head);
    expected.sort();
    let mut listed = listed_worktrees(&s);
    listed.sort();
    assert_eq!(listed, expected);
}

#[test]
fn paths_outside_the_repository_and_files_not_at_the_head_are_refused() {
    let s = Scenario::new();
    let (core, id, pr) = followed_pr(&s);
    for path in ["../outside.py", "/etc/hosts", "app/missing.py", ""] {
        let error = core.editor_location(id, pr, path, Some(1)).unwrap_err();
        assert!(
            matches!(error, CoreError::Editor { .. }),
            "{path:?}: {error:?}"
        );
    }
    let error = core
        .editor_location(id, pr + 1, "app/models.py", None)
        .unwrap_err();
    assert!(matches!(error, CoreError::NotFollowed { .. }), "{error:?}");
}
