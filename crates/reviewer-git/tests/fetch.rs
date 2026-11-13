//! Git store: fetching PRs into `refs/reviewer/`, revisions and cleanup.

mod common;

use common::{diff, file, follow, git, oid, open};
use reviewer_git::{Error, FileStatus, NoiseRules, Repo, refs};
use reviewer_testkit::{Fixture, numbered_lines, write};

/// A PR from `feature` that edits README.md, opened on a base that moved on.
fn feature_pr(fx: &Fixture) -> u64 {
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "feature work",
        vec![
            write("README.md", "# Fixture\nfeature\n"),
            write("src/lib.py", numbered_lines("line", 1..=10)),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    fx.commit("main", "base moves on", vec![write("CHANGELOG.md", "v1\n")]);
    pr
}

#[test]
fn following_fetches_head_and_base_and_records_revision_one() {
    let fx = Fixture::new();
    let initial = fx.branch_tip("main");
    let pr = feature_pr(&fx);
    let repo = open(&fx);

    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    assert_eq!(revision.head, oid(&fx.pr_head(pr)));
    assert_eq!(revision.base, oid(&fx.branch_tip("main")));
    assert_eq!(revision.merge_base, oid(&initial));

    repo.record_revision(pr, 1, &revision).unwrap();
    let names: Vec<String> = repo
        .pr_refs(pr)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        [refs::base(pr), refs::head(pr), refs::revision(pr, 1)]
    );
    assert_eq!(
        repo.revision_refs(pr).unwrap(),
        vec![(1, revision.head.clone())]
    );

    // Offline: the revision is rebuilt from local refs alone.
    assert_eq!(repo.revision(pr).unwrap(), revision);
    assert_eq!(
        repo.merge_base(&revision.base, &revision.head).unwrap(),
        revision.merge_base
    );
}

#[test]
fn following_never_touches_head_index_working_tree_or_uncommitted_changes() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let clone = fx.clone_dir().to_owned();

    // The user is mid-work in the main clone…
    std::fs::write(clone.join("README.md"), "# Fixture\nlocal edit\n").unwrap();
    std::fs::write(clone.join("staged.txt"), "staged\n").unwrap();
    fx.clone_git(&["add", "staged.txt"]);
    std::fs::write(clone.join("untracked.txt"), "untracked\n").unwrap();
    // …and in a second worktree on a local branch.
    let wt = fx.add_worktree_branch("wt-local", "local-work", "origin/feature");
    std::fs::write(wt.join("src/lib.py"), "rewritten locally\n").unwrap();
    std::fs::write(wt.join("scratch.txt"), "notes\n").unwrap();
    let fetch_head = std::fs::read(clone.join(".git/FETCH_HEAD")).ok();

    let before = (fx.snapshot(&clone), fx.snapshot(&wt));

    // Open the repository through the worktree, as a user might register it.
    let repo = Repo::open(git(&fx), &wt).unwrap();
    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    repo.record_revision(pr, 1, &revision).unwrap();
    let diff = diff(&repo, &revision);
    assert_eq!(file(&diff, "README.md").status, FileStatus::Modified);
    repo.read_file(&revision.head, "README.md").unwrap();
    repo.read_lines(&revision.merge_base, "README.md", 1..=5)
        .unwrap();
    repo.classify_noise(&revision.head, &["README.md"], &NoiseRules::default())
        .unwrap();
    repo.worktrees().unwrap();
    // A later sync after the author pushed again.
    fx.push_to_pr(
        pr,
        "more",
        vec![write("README.md", "# Fixture\nfeature 2\n")],
    );
    let second = repo.fetch_pr("origin", pr, "main").unwrap();
    repo.record_revision(pr, 2, &second).unwrap();
    diff_twice(&repo, &revision, &second);

    assert_eq!((fx.snapshot(&clone), fx.snapshot(&wt)), before);
    assert_eq!(
        std::fs::read(clone.join(".git/FETCH_HEAD")).ok(),
        fetch_head,
        "FETCH_HEAD is not written"
    );
}

fn diff_twice(repo: &Repo, a: &reviewer_git::Revision, b: &reviewer_git::Revision) {
    let first = diff(repo, a);
    let second = diff(repo, b);
    assert!(!first.delta(&second).changed_files.is_empty());
}

#[test]
fn private_refs_stay_out_of_branch_listings_and_survive_prune() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let repo = open(&fx);
    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    repo.record_revision(pr, 1, &revision).unwrap();
    let refs_before = repo.pr_refs(pr).unwrap();

    let clone = fx.clone_dir();
    let branches = fx.user_git(clone, &["branch", "--all", "--list"]);
    assert!(
        !branches.contains("reviewer"),
        "git branch shows: {branches}"
    );

    // The author deletes the PR branch; the user prunes, every way they might.
    fx.delete_branch("feature");
    fx.user_git(clone, &["fetch", "--prune", "--prune-tags", "origin"]);
    fx.user_git(clone, &["remote", "prune", "origin"]);
    fx.set_user_config("fetch.prune", "true");
    fx.user_git(clone, &["fetch", "--all"]);
    fx.user_git(clone, &["gc", "--quiet", "--prune=now"]);

    assert_eq!(repo.pr_refs(pr).unwrap(), refs_before);
    assert!(repo.has_commit(&revision.head).unwrap());
}

#[test]
fn remote_tracking_refs_and_tags_are_never_updated() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    fx.user_fetch();
    let tracking_before = fx.clone_rev_parse("refs/remotes/origin/feature");
    let main_before = fx.clone_rev_parse("refs/remotes/origin/main");

    // Origin moves on: new PR commit, new base commit, a new branch and a tag.
    fx.push_to_pr(pr, "second push", vec![write("src/lib.py", "changed\n")]);
    fx.commit("main", "base again", vec![write("CHANGELOG.md", "v2\n")]);
    fx.create_branch("unrelated", "main");
    fx.origin_git(&["tag", "v1.0", "main"]);

    let repo = open(&fx);
    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    assert_eq!(revision.head, oid(&fx.pr_head(pr)));
    assert_eq!(revision.base, oid(&fx.branch_tip("main")));

    assert_eq!(
        fx.clone_rev_parse("refs/remotes/origin/feature"),
        tracking_before
    );
    assert_eq!(fx.clone_rev_parse("refs/remotes/origin/main"), main_before);
    let user_refs = fx.clone_git(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/remotes",
        "refs/tags",
    ]);
    assert!(!user_refs.contains("unrelated"), "{user_refs}");
    assert!(!user_refs.contains("v1.0"), "{user_refs}");
}

#[test]
fn fork_prs_are_followed_like_branch_prs() {
    let fx = Fixture::new();
    let pr = fx.open_fork_pr(
        "main",
        "fork contribution",
        vec![write("contrib.txt", "from a fork\n")],
    );
    let repo = open(&fx);

    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    assert_eq!(revision.head, oid(&fx.pr_head(pr)));
    assert_eq!(revision.merge_base, oid(&fx.branch_tip("main")));
    let diff = diff(&repo, &revision);
    assert_eq!(file(&diff, "contrib.txt").status, FileStatus::Added);

    // The head exists only through the app's ref, never as a remote-tracking ref.
    let containing = fx.clone_git(&[
        "for-each-ref",
        "--contains",
        revision.head.as_str(),
        "--format=%(refname)",
    ]);
    assert_eq!(containing, refs::head(pr));
}

#[test]
fn force_push_gives_a_new_revision_and_the_old_one_stays_readable() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let repo = open(&fx);
    let first = follow(&fx, &repo, pr);
    repo.record_revision(pr, 1, &first).unwrap();

    fx.amend_pr(pr, vec![write("src/lib.py", "rewritten\n")]);
    let second = follow(&fx, &repo, pr);
    assert_ne!(second.head, first.head);
    repo.record_revision(pr, 2, &second).unwrap();

    // Nothing but revision 1's ref keeps the old head alive now.
    fx.user_git(fx.clone_dir(), &["gc", "--quiet", "--prune=now"]);
    assert_eq!(
        repo.read_file(&first.head, "src/lib.py").unwrap().unwrap(),
        numbered_lines("line", 1..=10).into_bytes()
    );
    assert!(diff(&repo, &first).file("src/lib.py").is_some());
    assert_eq!(
        repo.revision_refs(pr).unwrap(),
        vec![(1, first.head), (2, second.head)]
    );
}

#[test]
fn retargeting_changes_base_and_merge_base() {
    let fx = Fixture::new();
    let prs = fx.stack(
        "main",
        vec![
            ("one", vec![write("one.txt", "1\n")]),
            ("two", vec![write("two.txt", "2\n")]),
        ],
    );
    let repo = open(&fx);
    let first = follow(&fx, &repo, prs[1]);
    assert_eq!(first.base, oid(&fx.branch_tip("one")));
    assert_eq!(first.merge_base, oid(&fx.branch_tip("one")));

    fx.retarget_pr(prs[1], "main");
    let second = follow(&fx, &repo, prs[1]);
    assert_eq!(second.head, first.head);
    assert_eq!(second.base, oid(&fx.branch_tip("main")));
    assert_eq!(second.merge_base, oid(&fx.branch_tip("main")));
}

#[test]
fn a_failed_fetch_leaves_nothing_half_done() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let repo = open(&fx);

    // Unknown PR: nothing is created.
    let err = repo.fetch_pr("origin", 99, "main").unwrap_err();
    assert!(matches!(err, Error::Fetch { .. }), "{err:?}");
    assert!(repo.pr_refs(99).unwrap().is_empty());

    // A known PR whose base branch vanished: the head ref does not move either.
    let revision = follow(&fx, &repo, pr);
    fx.push_to_pr(pr, "new push", vec![write("x.txt", "x\n")]);
    let err = repo.fetch_pr("origin", pr, "gone").unwrap_err();
    assert!(matches!(err, Error::Fetch { .. }), "{err:?}");
    assert_eq!(repo.revision(pr).unwrap(), revision);

    // Offline: the remote URL no longer resolves.
    fx.clone_git(&["remote", "set-url", "origin", "/nonexistent/origin.git"]);
    let err = repo.fetch_pr("origin", pr, "main").unwrap_err();
    assert!(matches!(err, Error::Fetch { .. }), "{err:?}");
    assert_eq!(repo.revision(pr).unwrap(), revision);
}

#[test]
fn rejects_unknown_remotes_and_malformed_branch_names() {
    let fx = Fixture::new();
    let repo = open(&fx);
    assert!(matches!(
        repo.fetch_pr("upstream", 1, "main"),
        Err(Error::UnknownRemote(_))
    ));
    assert!(matches!(
        repo.fetch_pr("--upload-pack=evil", 1, "main"),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        repo.fetch_pr("origin", 1, "main:refs/heads/x"),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        repo.fetch_pr("origin", 1, "-x"),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn deleting_a_pr_removes_exactly_its_refs() {
    let fx = Fixture::new();
    let prs: Vec<u64> = (1..=10)
        .map(|n| fx.open_fork_pr("main", "fork", vec![write(&format!("f{n}.txt"), "x\n")]))
        .collect();
    let repo = open(&fx);
    for &pr in [prs[0], prs[9]].iter() {
        let revision = follow(&fx, &repo, pr);
        repo.record_revision(pr, 1, &revision).unwrap();
    }
    fx.amend_pr(prs[0], vec![write("f1.txt", "y\n")]);
    let second = follow(&fx, &repo, prs[0]);
    repo.record_revision(prs[0], 2, &second).unwrap();

    assert_eq!(repo.delete_pr_refs(1).unwrap(), 4);
    assert!(repo.pr_refs(1).unwrap().is_empty());
    assert_eq!(repo.pr_refs(10).unwrap().len(), 3, "PR 10 is untouched");
    assert_eq!(repo.delete_pr_refs(1).unwrap(), 0);
}

#[test]
fn revision_refs_are_immutable() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let repo = open(&fx);
    let first = follow(&fx, &repo, pr);
    repo.record_revision(pr, 1, &first).unwrap();
    repo.record_revision(pr, 1, &first).unwrap();

    fx.amend_pr(pr, vec![write("src/lib.py", "other\n")]);
    let second = follow(&fx, &repo, pr);
    assert!(matches!(
        repo.record_revision(pr, 1, &second),
        Err(Error::RevisionExists { .. })
    ));
}

#[test]
fn every_folder_of_a_clone_opens_the_same_repository() {
    let fx = Fixture::new();
    let wt = fx.add_worktree("wt-detached", "origin/main");
    std::fs::create_dir_all(fx.clone_dir().join("sub/dir")).unwrap();
    let main = open(&fx);
    let from_worktree = Repo::open(git(&fx), &wt).unwrap();
    let from_subdir = Repo::open(git(&fx), fx.clone_dir().join("sub/dir")).unwrap();
    assert_eq!(main.git_dir(), from_worktree.git_dir());
    assert_eq!(main.git_dir(), from_subdir.git_dir());
    assert_eq!(main.git_dir(), fx.clone_dir().join(".git"));
    assert!(matches!(
        Repo::open(git(&fx), fx.root()),
        Err(Error::NotARepository { .. })
    ));
    assert!(git(&fx).version().unwrap().is_supported());
}

#[test]
fn reviewer_storage_counts_private_refs_and_the_objects_only_they_reach() {
    let fx = Fixture::new();
    let pr = feature_pr(&fx);
    let repo = open(&fx);
    assert_eq!(
        repo.reviewer_storage().unwrap(),
        reviewer_git::ReviewerStorage { refs: 0, bytes: 0 }
    );

    let revision = repo.fetch_pr("origin", pr, "main").unwrap();
    repo.record_revision(pr, 1, &revision).unwrap();
    let kept = repo.reviewer_storage().unwrap();
    assert_eq!(kept.refs, 3);
    // The PR's own commit and blobs are reached only through the private refs.
    assert!(kept.bytes > 0, "{kept:?}");

    repo.delete_pr_refs(pr).unwrap();
    assert_eq!(
        repo.reviewer_storage().unwrap(),
        reviewer_git::ReviewerStorage { refs: 0, bytes: 0 }
    );
}
