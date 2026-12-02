//! A followed PR's Commits tab: the commits of its pinned revision, and those of your local copy
//! of its head branch beyond it, pushed or not yet, through the core service API (real git via
//! `reviewer-testkit`, `FakeGitHub`, no network).

mod support;

use std::path::Path;

use reviewer_core::{Core, LocalCommits, RepositoryId};
use reviewer_testkit::write;
use support::review::sync_new_revision;
use support::scenario::Scenario;

#[test]
fn lists_the_pinned_revisions_commits_offline() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    let first = s.fx.commit(
        "feature",
        "Add the widget\n\nWidgets need a home.\nThis is it.\n",
        vec![write("widget.py", "class Widget:\n    pass\n")],
    );
    let second = s.fx.commit(
        "feature",
        "Name the widget",
        vec![write("widget.py", "class Widget:\n    name = 'w'\n")],
    );
    let number = s.fx.open_pr("feature", "main");
    // Base work after the PR branched off isn't one of its commits.
    s.fx.commit(
        "main",
        "Unrelated base work",
        vec![write("base.txt", "b\n")],
    );
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");

    // Everything comes from the clone, so it works offline.
    s.set_offline(true);
    let pinned = core.pinned_revision(repository, number).unwrap();
    let commits = core.revision_commits(repository, &pinned).expect("commits");

    let shown: Vec<(&str, &str, &str)> = commits
        .iter()
        .map(|c| (c.oid.as_str(), c.subject.as_str(), c.body.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                first.as_str(),
                "Add the widget",
                "Widgets need a home.\nThis is it."
            ),
            (second.as_str(), "Name the widget", ""),
        ],
        "oldest first, without the base's commits"
    );
    assert_eq!(commits[0].author_name, "Fixture Author");
    assert_eq!(commits[1].parents, [first.as_str()]);
    assert!(commits[0].authored_at < commits[1].authored_at);
}

#[test]
fn a_missing_commit_is_explained() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    s.fx.commit("feature", "Change", vec![write("f.txt", "f\n")]);
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");

    let mut revision = core.pinned_revision(repository, number).unwrap();
    revision.head = reviewer_git::Oid::new(&"1".repeat(40)).unwrap();
    let error = core.revision_commits(repository, &revision).unwrap_err();
    assert!(error.to_string().contains(&"1".repeat(40)), "{error}");
}

/// A commit made in a worktree of the user's clone, as they'd make it; returns its id.
fn commit_in(s: &Scenario, worktree: &Path, file: &str, message: &str) -> String {
    std::fs::write(worktree.join(file), format!("{message}\n")).expect("write");
    s.fx.user_git(worktree, &["add", "--all"]);
    s.fx.user_git(worktree, &["commit", "--quiet", "--message", message]);
    s.fx.user_git(worktree, &["rev-parse", "HEAD"])
}

fn local(core: &Core, repository: RepositoryId, number: u64) -> Option<LocalCommits> {
    core.local_commits(repository, number)
        .expect("local commits")
}

fn subjects(local: &LocalCommits) -> Vec<&str> {
    local
        .commits
        .iter()
        .map(|c| c.commit.subject.as_str())
        .collect()
}

/// Each commit's subject and whether it's pushed.
fn marked(local: &LocalCommits) -> Vec<(&str, bool)> {
    local
        .commits
        .iter()
        .map(|c| (c.commit.subject.as_str(), c.pushed))
        .collect()
}

#[test]
fn lists_the_local_branchs_commits_pushed_or_not() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    let pushed =
        s.fx.commit("feature", "Pushed work", vec![write("a.txt", "a\n")]);
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");
    assert_eq!(
        local(&core, repository, number),
        None,
        "no branch of that name yet"
    );

    let worktree = s.fx.add_worktree_branch("wt", "feature", "origin/feature");
    let even = local(&core, repository, number).expect("the branch");
    assert_eq!(even.branch, "feature");
    assert!(even.commits.is_empty());
    assert!(even.contains_pinned_head);

    let first = commit_in(&s, &worktree, "b.txt", "Local work");
    let second = commit_in(&s, &worktree, "c.txt", "More local work");
    // From the clone only.
    s.set_offline(true);
    let ahead = local(&core, repository, number).expect("the branch");
    let oids: Vec<&str> = ahead
        .commits
        .iter()
        .map(|c| c.commit.oid.as_str())
        .collect();
    assert_eq!(oids, [first.as_str(), second.as_str()], "oldest first");
    assert_eq!(
        marked(&ahead),
        [("Local work", false), ("More local work", false)]
    );
    assert_eq!(ahead.commits[0].commit.parents, [pushed.as_str()]);
    assert!(ahead.contains_pinned_head);

    // A `git push` of the first one moves `origin/feature` (the scenario's remote takes no
    // pushes, so it's moved here as the push would). Reviewer hasn't fetched the new revision
    // yet, and the review is still on the old one: both stay listed, the first one pushed.
    s.fx.clone_git(&["update-ref", "refs/remotes/origin/feature", &first]);
    assert_eq!(
        marked(&local(&core, repository, number).expect("the branch")),
        [("Local work", true), ("More local work", false)]
    );
    s.fx.clone_git(&["update-ref", "refs/remotes/origin/feature", &second]);
    assert_eq!(
        marked(&local(&core, repository, number).expect("the branch")),
        [("Local work", true), ("More local work", true)]
    );
}

#[test]
fn a_pushed_commit_leaves_the_list_once_the_review_has_it() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    s.fx.commit("feature", "First", vec![write("a.txt", "a\n")]);
    let number = s.fx.open_pr("feature", "main");
    let pr = s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");
    let worktree = s.fx.add_worktree_branch("wt", "feature", "origin/feature");

    // Pushed (the scenario's remote takes no pushes from the clone: the commit lands on the
    // remote, and the branch picks it up), and fetched by a sync: a new revision waits.
    let second =
        s.fx.push_to_pr(number, "Second", vec![write("b.txt", "b\n")]);
    s.github.push(&pr, &second);
    let revision = sync_new_revision(&core, number);
    s.fx.user_git(&worktree, &["merge", "--quiet", "--ff-only", &second]);
    assert_eq!(
        marked(&local(&core, repository, number).expect("the branch")),
        [("Second", true)],
        "not in the review yet"
    );

    core.move_to_revision(repository, number, revision)
        .expect("move");
    assert!(
        local(&core, repository, number)
            .expect("the branch")
            .commits
            .is_empty(),
        "in the review now"
    );
}

#[test]
fn a_base_merged_in_locally_is_not_the_prs_work() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    s.fx.commit("feature", "Feature work", vec![write("a.txt", "a\n")]);
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");
    s.fx.commit("main", "Base work", vec![write("base.txt", "b\n")]);

    // Fetched into `origin/main` only (the clone's own `main` stays behind), then merged.
    s.fx.clone_git(&["fetch", "--quiet", "origin"]);
    let worktree = s.fx.add_worktree_branch("wt", "feature", "origin/feature");
    s.fx.user_git(&worktree, &["merge", "--quiet", "--no-edit", "origin/main"]);
    assert_eq!(
        marked(&local(&core, repository, number).expect("the branch")),
        [(
            "Merge remote-tracking branch 'origin/main' into feature",
            false
        )]
    );
}

#[test]
fn a_branch_rewritten_locally_no_longer_holds_the_pinned_head() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    s.fx.commit("feature", "Typo in the mesage", vec![write("a.txt", "a\n")]);
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");

    let worktree = s.fx.add_worktree_branch("wt", "feature", "origin/feature");
    s.fx.user_git(
        &worktree,
        &[
            "commit",
            "--quiet",
            "--amend",
            "--message",
            "No typo in the message",
        ],
    );
    let amended = local(&core, repository, number).expect("the branch");
    assert_eq!(subjects(&amended), ["No typo in the message"]);
    assert!(!amended.contains_pinned_head);
}

#[test]
fn the_base_branchs_commits_are_not_the_prs() {
    let s = Scenario::new();
    s.fx.create_branch("lower", "main");
    s.fx.commit("lower", "Lower work", vec![write("lower.txt", "l\n")]);
    s.fx.create_branch("upper", "lower");
    s.fx.commit("upper", "Upper work", vec![write("upper.txt", "u\n")]);
    let lower = s.fx.open_pr("lower", "main");
    let upper = s.fx.open_pr("upper", "lower");
    s.publish(lower);
    s.publish(upper);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, upper).expect("follow");

    // The stack reworked locally: a commit on the lower branch, the upper one rebased on it.
    let lower_tree =
        s.fx.add_worktree_branch("lower-wt", "lower", "origin/lower");
    commit_in(&s, &lower_tree, "lower2.txt", "Lower fix");
    let upper_tree =
        s.fx.add_worktree_branch("upper-wt", "upper", "origin/upper");
    s.fx.user_git(&upper_tree, &["rebase", "--quiet", "lower"]);

    let rebased = local(&core, repository, upper).expect("the branch");
    assert_eq!(
        subjects(&rebased),
        ["Upper work"],
        "not the lower branch's fix"
    );
    assert!(!rebased.contains_pinned_head);
}

#[test]
fn a_fork_has_no_local_branch() {
    let s = Scenario::new();
    let number =
        s.fx.open_fork_pr("main", "From a fork", vec![write("f.txt", "f\n")]);
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");
    // A branch of the same name here is another one.
    let head = s.fx.pr_head(number);
    s.fx.clone_git(&[
        "fetch",
        "--quiet",
        "origin",
        &format!("refs/pull/{number}/head"),
    ]);
    s.fx.clone_git(&["branch", &format!("patch-{number}"), &head]);
    assert_eq!(local(&core, repository, number), None);
}

#[test]
fn a_commit_shows_as_the_diff_from_its_parent() {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    let first = s.fx.commit("feature", "Add a", vec![write("a.txt", "a\n")]);
    let second = s.fx.commit(
        "feature",
        "Change a, add b",
        vec![write("a.txt", "a2\n"), write("b.txt", "b\n")],
    );
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, repository) = s.core_with_repository();
    core.follow_pull_request(repository, number)
        .expect("follow");

    // The commits view's revision: the parent as base and merge base, the commit as head.
    s.set_offline(true);
    let commit = reviewer_core::DiffCommits {
        head: second.clone(),
        base: first.clone(),
        merge_base: first,
    };
    let view = core
        .diff_revision(repository, &commit.to_revision().unwrap())
        .expect("diff");
    let files: Vec<(&str, u32, u32)> = view
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.additions, f.deletions))
        .collect();
    assert_eq!(files, [("a.txt", 1, 1), ("b.txt", 1, 0)]);
    assert_eq!(view.commits.head, second);
}
