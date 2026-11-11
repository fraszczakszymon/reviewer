//! A followed PR's Commits tab: the commits of its pinned revision, through the core service API
//! (real git via `reviewer-testkit`, `FakeGitHub`, no network).

mod support;

use reviewer_testkit::write;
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
