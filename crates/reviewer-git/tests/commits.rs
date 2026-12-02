//! The commits of a revision (`git log merge-base..head`), for a PR's Commits
//! tab.

mod common;

use common::{follow, open};
use reviewer_git::Oid;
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

#[test]
fn a_local_branch_lists_its_commits_and_whether_a_remote_has_them() {
    let fx = Fixture::new();
    fx.create_branch("feature", "main");
    let pushed = fx.commit("feature", "Pushed work", vec![write("a.txt", "a\n")]);
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    assert_eq!(repo.local_branch("feature").unwrap(), None);
    assert!(repo.local_branch("-bad").is_err());

    let worktree = fx.add_worktree_branch("wt", "feature", "origin/feature");
    std::fs::write(worktree.join("b.txt"), "b\n").unwrap();
    fx.user_git(&worktree, &["add", "--all"]);
    fx.user_git(&worktree, &["commit", "--quiet", "--message", "Local work"]);
    let tip = repo.local_branch("feature").unwrap().expect("the branch");

    let shown = |hidden: &[Oid]| -> Vec<(String, bool)> {
        repo.branch_commits(std::slice::from_ref(&tip), hidden)
            .unwrap()
            .into_iter()
            .map(|c| (c.commit.subject, c.pushed))
            .collect()
    };
    let main = repo.resolve_commit("origin/main").unwrap().unwrap();
    assert_eq!(
        shown(std::slice::from_ref(&main)),
        [
            ("Pushed work".to_owned(), true),
            ("Local work".to_owned(), false)
        ]
    );
    let local = repo
        .branch_commits(
            std::slice::from_ref(&tip),
            std::slice::from_ref(&revision.head),
        )
        .unwrap();
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].commit.oid, tip);
    assert_eq!(local[0].commit.parents[0].as_str(), pushed);
    // Hidden commits and what they reach are left out.
    assert!(shown(std::slice::from_ref(&tip)).is_empty());
    // Several tips list what any of them reaches, each commit once.
    let both = repo
        .branch_commits(
            &[tip.clone(), revision.head.clone()],
            std::slice::from_ref(&main),
        )
        .unwrap();
    assert_eq!(both.len(), 2);
    assert!(repo.branch_commits(&[], &[]).unwrap().is_empty());
    assert!(repo.is_ancestor(&revision.head, &tip).unwrap());
    assert!(!repo.is_ancestor(&tip, &revision.head).unwrap());
    assert!(repo.is_ancestor(&tip, &tip).unwrap());

    assert_eq!(
        repo.remote_branches("feature").unwrap(),
        std::slice::from_ref(&revision.head)
    );
    fx.user_git(&worktree, &["push", "--quiet", "origin", "feature"]);
    assert_eq!(
        shown(std::slice::from_ref(&revision.head)),
        [("Local work".to_owned(), true)]
    );
    assert_eq!(
        repo.remote_branches("feature").unwrap(),
        std::slice::from_ref(&tip)
    );
    assert!(repo.remote_branches("nothing-here").unwrap().is_empty());
    assert!(repo.remote_branches("*").is_err());
}
