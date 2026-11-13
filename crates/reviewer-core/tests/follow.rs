//! Following and unfollowing PRs, driven through the core service API against real fixture
//! repositories (fetched over a stand-in ssh) and the fake GitHub.

mod support;

use reviewer_core::{CoreError, PrFilter, PrLabel, PrState, RepositoryId};
use reviewer_github::OperationId;
use reviewer_github::fake::NewPullRequest;
use reviewer_testkit::write;
use support::scenario::{FORK_OWNER, GITHUB_URL, NAME, Scenario};

/// A PR from `feature`, opened on a `main` that has moved on since. Returns its number.
fn feature_pr(s: &Scenario) -> u64 {
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![
            write("README.md", "# Fixture\nfeature\n"),
            write("src/lib.py", "print('feature')\n"),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.fx.commit("main", "base moves on", vec![write("CHANGELOG.md", "v1\n")]);
    s.publish_with(pr, |new| {
        new.title("Add the feature")
            .author("alice")
            .body("Adds the feature.\n\nCloses #12.")
    });
    s.github.add_label(&s.repo.pr(pr), "enhancement", "a2eeef");
    pr
}

/// The refs a followed PR should have: base, head and revision 1, as `name oid`.
fn expected_refs(pr: u64, base: &str, head: &str) -> Vec<String> {
    vec![
        format!("refs/reviewer/pr/{pr}/base {base}"),
        format!("refs/reviewer/pr/{pr}/head {head}"),
        format!("refs/reviewer/pr/{pr}/rev/1 {head}"),
    ]
}

fn assert_not_followed(core: &reviewer_core::Core, id: RepositoryId, pr: u64) {
    let error = core.followed_pull_request(id, pr).unwrap_err();
    assert!(
        matches!(error, CoreError::NotFollowed { number, .. } if number == pr),
        "{error:?}"
    );
    assert!(
        core.list_followed_pull_requests()
            .unwrap()
            .iter()
            .all(|followed| followed.number != pr)
    );
}

#[test]
fn following_fetches_into_private_refs_pins_revision_one_and_caches_details() {
    let s = Scenario::new();
    let initial = s.fx.branch_tip("main");
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();

    let followed = core.follow_pull_request(id, pr).unwrap();

    let head = s.fx.pr_head(pr);
    let base = s.fx.branch_tip("main");
    assert_ne!(base, initial, "the base moved on after the PR was opened");
    assert_eq!(s.reviewer_refs(), expected_refs(pr, &base, &head));

    let pinned = &followed.pinned_revision;
    assert_eq!(pinned.number, 1);
    assert_eq!(
        (
            pinned.head_oid.as_str(),
            pinned.base_oid.as_str(),
            pinned.merge_base_oid.as_str()
        ),
        (head.as_str(), base.as_str(), initial.as_str())
    );
    assert_eq!(pinned.base_ref_name, "main");
    assert_eq!(followed.latest_revision, 1);
    let revision = core.pinned_revision(id, pr).unwrap();
    assert_eq!(
        (
            revision.head.as_str(),
            revision.base.as_str(),
            revision.merge_base.as_str()
        ),
        (head.as_str(), base.as_str(), initial.as_str())
    );

    // R6 details, cached.
    assert_eq!(followed.repository_id, id);
    assert_eq!(followed.number, pr);
    assert_eq!(followed.title, "Add the feature");
    assert_eq!(followed.body, "Adds the feature.\n\nCloses #12.");
    assert_eq!(followed.author.as_ref().unwrap().login, "alice");
    assert_eq!(followed.state, PrState::Open);
    assert_eq!(
        followed.labels,
        [PrLabel {
            name: "enhancement".into(),
            color: "a2eeef".into()
        }]
    );
    assert_eq!(
        followed.url,
        format!("https://github.com/acme/{NAME}/pull/{pr}")
    );
    assert_eq!(
        (
            followed.base_ref_name.as_str(),
            followed.head_ref_name.as_str()
        ),
        ("main", "feature")
    );
    assert!(!followed.is_cross_repository);
    assert_eq!(followed.head_repository.as_deref(), Some("acme/widgets"));
    assert!(!followed.last_synced_at.is_empty());
    assert!(s.github.read_operations().contains(&OperationId::R6));
    // Reviewer never writes to GitHub to follow.
    assert!(s.github.writes().is_empty());

    // Listed with the followed PRs, and marked in the PR list.
    assert_eq!(
        core.list_followed_pull_requests().unwrap(),
        std::slice::from_ref(&followed)
    );
    assert_eq!(core.followed_pull_request(id, pr).unwrap(), followed);
    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    assert!(list.pull_requests.iter().all(|row| row.followed));
}

#[test]
fn following_never_touches_any_worktree() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let clone = s.fx.clone_dir().to_owned();
    // The user is mid-work in the main clone: an edit, a staged file and an untracked one…
    std::fs::write(clone.join("README.md"), "# Fixture\nlocal edit\n").unwrap();
    std::fs::write(clone.join("staged.txt"), "staged\n").unwrap();
    s.fx.clone_git(&["add", "staged.txt"]);
    std::fs::write(clone.join("untracked.txt"), "untracked\n").unwrap();
    // …in a worktree on a local branch of the PR's branch, and in a detached one.
    let local =
        s.fx.add_worktree_branch("wt-local", "local-work", "origin/feature");
    std::fs::write(local.join("src/lib.py"), "rewritten locally\n").unwrap();
    let detached = s.fx.add_worktree("wt-detached", "origin/main");
    let worktrees = [clone, local, detached];
    let before: Vec<_> = worktrees.iter().map(|w| s.fx.snapshot(w)).collect();

    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    core.pinned_revision(id, pr).unwrap();
    core.unfollow_pull_request(id, pr).unwrap();
    core.follow_pull_request(id, pr).unwrap();

    let after: Vec<_> = worktrees.iter().map(|w| s.fx.snapshot(w)).collect();
    assert_eq!(after, before);
}

#[test]
fn private_refs_stay_out_of_git_branch_and_survive_fetch_prune() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let refs = s.reviewer_refs();
    let clone = s.fx.clone_dir();

    let branches = s.fx.user_git(clone, &["branch", "--all", "--list"]);
    assert!(
        !branches.contains("reviewer"),
        "git branch shows: {branches}"
    );

    // The author deletes the PR branch; the user prunes, every way they might.
    s.fx.delete_branch("feature");
    s.fx.user_git(clone, &["fetch", "--prune", "--prune-tags", "origin"]);
    s.fx.user_git(clone, &["remote", "prune", "origin"]);
    s.fx.set_user_config("fetch.prune", "true");
    s.fx.user_git(clone, &["fetch", "--all"]);
    s.fx.user_git(clone, &["gc", "--quiet", "--prune=now"]);

    assert_eq!(s.reviewer_refs(), refs);
    let revision = core.pinned_revision(id, pr).unwrap();
    let repo = core.open_git_repo(id).unwrap();
    assert!(repo.has_commit(&revision.head).unwrap());
    assert!(repo.has_commit(&revision.merge_base).unwrap());
}

#[test]
fn fork_prs_are_followed_like_branch_prs() {
    let s = Scenario::new();
    let pr =
        s.fx.open_fork_pr("main", "fork fix", vec![write("fork.txt", "from a fork\n")]);
    s.publish_with(pr, |new| new.title("Fix from a fork").author("visitor"));
    let (core, id) = s.core_with_repository();

    let followed = core.follow_pull_request(id, pr).unwrap();

    let head = s.fx.pr_head(pr);
    let base = s.fx.branch_tip("main");
    assert_eq!(s.reviewer_refs(), expected_refs(pr, &base, &head));
    assert_eq!(followed.pinned_revision.merge_base_oid, base);
    assert!(followed.is_cross_repository);
    assert_eq!(
        followed.head_repository,
        Some(format!("{FORK_OWNER}/{NAME}"))
    );
    assert_eq!(followed.head_ref_name, format!("patch-{pr}"));
}

#[test]
fn each_pr_of_a_stack_is_followed_individually() {
    let s = Scenario::new();
    let stack = s.fx.stack(
        "main",
        vec![
            ("a", vec![write("a.txt", "a\n")]),
            ("b", vec![write("b.txt", "b\n")]),
            ("c", vec![write("c.txt", "c\n")]),
            ("d", vec![write("d.txt", "d\n")]),
        ],
    );
    for &pr in &stack {
        s.publish(pr);
    }
    let (core, id) = s.core_with_repository();

    let third = core.follow_pull_request(id, stack[2]).unwrap();

    // Only #3: its base is `b`, the head of the PR below it.
    let b = s.fx.branch_tip("b");
    assert_eq!(
        s.reviewer_refs(),
        expected_refs(stack[2], &b, &s.fx.branch_tip("c"))
    );
    assert_eq!(third.base_ref_name, "b");
    assert_eq!(third.pinned_revision.merge_base_oid, b);

    core.follow_pull_request(id, stack[0]).unwrap();
    let followed: Vec<u64> = core
        .list_followed_pull_requests()
        .unwrap()
        .iter()
        .map(|followed| followed.number)
        .collect();
    assert_eq!(followed, [stack[0], stack[2]]);
}

#[test]
fn following_a_followed_pr_returns_it_unchanged() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    let first = core.follow_pull_request(id, pr).unwrap();
    s.github.clear_log();

    let again = core.follow_pull_request(id, pr).unwrap();

    assert_eq!(again, first);
    assert!(s.github.reads().is_empty(), "nothing is fetched again");
}

#[test]
fn unfollowing_deletes_the_refs_and_local_data() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let other =
        s.fx.open_fork_pr("main", "other", vec![write("other.txt", "other\n")]);
    s.publish(other);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let kept = core.follow_pull_request(id, other).unwrap();
    let other_refs = expected_refs(other, &s.fx.branch_tip("main"), &s.fx.pr_head(other));

    core.unfollow_pull_request(id, pr).unwrap();

    assert_eq!(s.reviewer_refs(), other_refs);
    assert_not_followed(&core, id, pr);
    assert!(matches!(
        core.pinned_revision(id, pr),
        Err(CoreError::NotFollowed { .. })
    ));
    assert_eq!(core.list_followed_pull_requests().unwrap(), [kept]);
    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    let followed: Vec<u64> = list
        .pull_requests
        .iter()
        .filter(|row| row.followed)
        .map(|row| row.number)
        .collect();
    assert_eq!(followed, [other]);

    // Unfollowing again is harmless; following again starts over at revision 1.
    core.unfollow_pull_request(id, pr).unwrap();
    let refollowed = core.follow_pull_request(id, pr).unwrap();
    assert_eq!(refollowed.pinned_revision.number, 1);
}

#[test]
fn following_offline_explains_why_and_leaves_nothing_behind() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();

    // Fully offline: GitHub can't be reached.
    s.set_offline(true);
    let error = core.follow_pull_request(id, pr).unwrap_err();
    assert_eq!(error.user_message().code, "offline");
    let message = error.to_string();
    assert!(
        message.contains(&format!("follow PR #{pr}")) && message.contains("back online"),
        "{message}"
    );
    assert!(s.reviewer_refs().is_empty());
    assert_not_followed(&core, id, pr);

    // GitHub answers, but the clone's remote can't be reached (say, a VPN dropped).
    s.set_offline(false);
    s.set_remote_offline(true);
    let error = core.follow_pull_request(id, pr).unwrap_err();
    assert_eq!(error.user_message().code, "offline");
    let message = error.to_string();
    assert!(
        message.contains("Couldn't reach `origin`")
            && message.contains(GITHUB_URL)
            && message.contains(&format!("PR #{pr} wasn't followed")),
        "{message}"
    );
    assert!(s.reviewer_refs().is_empty());
    assert_not_followed(&core, id, pr);

    // Back online, it just works.
    s.set_remote_offline(false);
    core.follow_pull_request(id, pr).unwrap();
}

#[test]
fn a_failed_fetch_explains_why_and_leaves_nothing_behind() {
    let s = Scenario::new();
    // GitHub knows #9, but the remote doesn't serve it.
    s.github
        .add_pull_request(&s.repo, NewPullRequest::new(9, "main", "ghost"));
    // #1's base branch was deleted from the remote after GitHub was asked.
    s.fx.create_branch("gone", "main");
    s.fx.create_branch("child", "gone");
    s.fx.commit("child", "child", vec![write("child.txt", "child\n")]);
    let orphan = s.fx.open_pr("child", "gone");
    s.publish(orphan);
    s.fx.delete_branch("gone");
    let (core, id) = s.core_with_repository();

    for pr in [9, orphan] {
        let error = core.follow_pull_request(id, pr).unwrap_err();
        assert_eq!(error.user_message().code, "fetch_failed");
        let message = error.to_string();
        assert!(
            message.contains(&format!("Couldn't fetch PR #{pr} from `origin`")),
            "{message}"
        );
        assert!(
            s.reviewer_refs().is_empty(),
            "#{pr}: {:?}",
            s.reviewer_refs()
        );
        assert_not_followed(&core, id, pr);
    }
}

#[test]
fn refs_left_by_an_interrupted_follow_are_replaced() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    // An earlier follow got as far as recording a revision, at some other commit.
    let elsewhere = s.fx.clone_rev_parse("HEAD");
    s.fx.clone_git(&[
        "update-ref",
        &format!("refs/reviewer/pr/{pr}/rev/1"),
        &elsewhere,
    ]);
    let (core, id) = s.core_with_repository();

    core.follow_pull_request(id, pr).unwrap();

    assert_eq!(
        s.reviewer_refs(),
        expected_refs(pr, &s.fx.branch_tip("main"), &s.fx.pr_head(pr))
    );
}

#[test]
fn a_followed_pr_is_available_offline_and_after_a_restart() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    let followed = core.follow_pull_request(id, pr).unwrap();
    drop(core);

    s.set_offline(true);
    let core = s.open_core();

    assert_eq!(core.followed_pull_request(id, pr).unwrap(), followed);
    assert_eq!(core.list_followed_pull_requests().unwrap(), [followed]);
    let revision = core.pinned_revision(id, pr).unwrap();
    let repo = core.open_git_repo(id).unwrap();
    repo.read_file(&revision.head, "src/lib.py").unwrap();
}

#[test]
fn removing_a_repository_unfollows_its_prs() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();

    core.remove_repository(id).unwrap();

    assert!(s.reviewer_refs().is_empty());
    assert!(core.list_followed_pull_requests().unwrap().is_empty());
    // Registering again starts clean.
    let id = s.register(&core).id;
    assert!(core.list_followed_pull_requests().unwrap().is_empty());
    core.follow_pull_request(id, pr).unwrap();
}

#[test]
fn a_followed_pr_knows_its_authors_name() {
    let s = Scenario::new();
    s.fx.create_branch("named", "main");
    s.fx.commit("named", "named work", vec![write("named.txt", "named\n")]);
    let pr = s.fx.open_pr("named", "main");
    s.publish_with(pr, |new| new.author("alice").author_name("Alice Liddell"));
    let (core, id) = s.core_with_repository();

    let followed = core.follow_pull_request(id, pr).unwrap();
    let author = followed.author.expect("an author");
    assert_eq!(author.login, "alice");
    assert_eq!(author.name.as_deref(), Some("Alice Liddell"));
    // And after a restart, from this machine only.
    let again = core.followed_pull_request(id, pr).unwrap();
    assert_eq!(
        again.author.and_then(|author| author.name).as_deref(),
        Some("Alice Liddell")
    );
}
