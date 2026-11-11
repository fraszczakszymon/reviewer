//! The commits of a revision (`git log merge-base..head`), for a PR's Commits
//! tab.

mod common;

use common::{follow, open};
use reviewer_testkit::{Fixture, write};

#[test]
fn lists_a_revisions_own_commits_oldest_first() {
    let fx = Fixture::new();
    fx.create_branch("feature", "main");
    let first = fx.commit(
        "feature",
        "Add the parser\n\nIt reads the input\nline by line.\n",
        vec![write("parser.py", "def parse():\n    pass\n")],
    );
    let second = fx.commit(
        "feature",
        "Fix a typo",
        vec![write("parser.py", "def parse():\n    return None\n")],
    );
    let pr = fx.open_pr("feature", "main");
    // Work on the base after the PR branched off is not part of it.
    fx.commit(
        "main",
        "Unrelated base work",
        vec![write("base.txt", "b\n")],
    );
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);

    let commits = repo
        .commits_between(&revision.merge_base, &revision.head)
        .expect("list commits");

    let summary: Vec<(&str, &str, &str)> = commits
        .iter()
        .map(|c| (c.oid.as_str(), c.subject.as_str(), c.body.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            (
                first.as_str(),
                "Add the parser",
                "It reads the input\nline by line."
            ),
            (second.as_str(), "Fix a typo", ""),
        ]
    );
    assert_eq!(commits[1].parents, [commits[0].oid.clone()]);
    assert_eq!(commits[0].parents[0].as_str(), revision.merge_base.as_str());
    assert_eq!(commits[0].author_name, "Fixture Author");
    assert_eq!(commits[0].author_email, "author@fixture.invalid");
    // The fixture clock: one minute per commit from 2023-11-14 22:13:20 UTC.
    assert_eq!(commits[0].authored_at, "2023-11-14T22:15:20Z");
    assert_eq!(commits[1].committed_at, "2023-11-14T22:16:20Z");
}

#[test]
fn an_empty_range_has_no_commits() {
    let fx = Fixture::new();
    let repo = open(&fx);
    let main = repo.resolve_commit("origin/main").unwrap().unwrap();
    assert!(repo.commits_between(&main, &main).unwrap().is_empty());
}
