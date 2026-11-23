//! The PR list (R1, R3, R4, R11): filters, "Mine", assignees, stack trees and the offline cache,
//! driven through the core service API against real fixture repositories and the fake GitHub.

mod support;

use reviewer_core::{
    CiState, CoreError, PrFilter, PrSize, PrStack, PrStackNode, PullRequestList, PullRequestRow,
    RepositoryId,
};
use reviewer_github::{
    CiCounts, CiRollup, CiState as GitHubCiState, Error, Mergeable, OperationId, RequestedReviewer,
    ReviewState, ReviewStatus, fake,
};
use reviewer_testkit::write;
use support::VIEWER;
use support::scenario::{FORK_OWNER, Scenario};

/// `base ← #1 ← #2`, with siblings in brackets: one line per stack.
fn stacks(list: &PullRequestList) -> Vec<String> {
    fn node(n: &PrStackNode) -> String {
        match n.children.as_slice() {
            [] => format!("#{}", n.number),
            [only] => format!("#{} ← {}", n.number, node(only)),
            many => format!(
                "#{} ← [{}]",
                n.number,
                many.iter().map(node).collect::<Vec<_>>().join(", ")
            ),
        }
    }
    list.stacks
        .iter()
        .map(
            |PrStack {
                 base_ref_name,
                 root,
             }| format!("{base_ref_name} ← {}", node(root)),
        )
        .collect()
}

fn numbers(list: &PullRequestList) -> Vec<u64> {
    list.pull_requests.iter().map(|pr| pr.number).collect()
}

fn row(list: &PullRequestList, number: u64) -> &PullRequestRow {
    list.pull_requests
        .iter()
        .find(|pr| pr.number == number)
        .unwrap_or_else(|| panic!("#{number} isn't listed: {:?}", numbers(list)))
}

fn rollup(state: GitHubCiState, succeeded: u64, failed: u64, pending: u64) -> Option<CiRollup> {
    Some(CiRollup {
        state,
        counts: CiCounts {
            total: succeeded + failed + pending,
            succeeded,
            failed,
            pending,
            neutral: 0,
        },
    })
}

/// A four-deep stack `main ← a ← b ← c ← d` (#1–#4), a lone PR (#5) and a fork PR (#6), all
/// published on GitHub.
fn repository_with_prs(s: &Scenario) {
    repository_with_prs_by(s, |number| match number {
        1..=4 => "alice",
        5 => "bob",
        _ => "visitor",
    });
}

/// [`repository_with_prs`], with each PR's author chosen by `author_of`.
fn repository_with_prs_by(s: &Scenario, author_of: impl Fn(u64) -> &'static str) {
    let stack = s.fx.stack(
        "main",
        vec![
            ("a", vec![write("a.txt", "a\n")]),
            ("b", vec![write("b.txt", "b\n")]),
            ("c", vec![write("c.txt", "c\n")]),
            ("d", vec![write("d.txt", "d\n")]),
        ],
    );
    assert_eq!(stack, [1, 2, 3, 4]);
    s.fx.create_branch("lone", "main");
    s.fx.commit("lone", "lone", vec![write("lone.txt", "lone\n")]);
    assert_eq!(s.fx.open_pr("lone", "main"), 5);
    assert_eq!(
        s.fx.open_fork_pr("main", "fork", vec![write("fork.txt", "fork\n")]),
        6
    );

    s.publish_with(1, |pr| pr.title("Domain model").author(author_of(1)));
    s.publish_with(2, |pr| pr.title("Use cases").author(author_of(2)).draft());
    s.publish_with(3, |pr| pr.title("Repository").author(author_of(3)));
    s.publish_with(4, |pr| pr.title("API endpoint").author(author_of(4)));
    s.publish_with(5, |pr| pr.title("Lone fix").author(author_of(5)));
    s.publish_with(6, |pr| pr.title("Typo").author(author_of(6)));
}

#[test]
fn lists_every_open_pr_with_its_details_ci_and_stacks() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github
        .set_ci(&s.repo.pr(1), rollup(GitHubCiState::Success, 3, 0, 0));
    s.github
        .set_ci(&s.repo.pr(4), rollup(GitHubCiState::Failure, 1, 2, 0));
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert!(list.loaded_at.is_some());
    assert_eq!(list.warning, None);
    // Most recently updated first; on the fake, later PRs were updated later.
    assert_eq!(numbers(&list), [6, 5, 4, 3, 2, 1]);
    assert_eq!(
        stacks(&list),
        ["main ← #6", "main ← #5", "main ← #1 ← #2 ← #3 ← #4"]
    );

    let use_cases = row(&list, 2);
    assert_eq!(use_cases.title, "Use cases");
    assert_eq!(use_cases.author.as_ref().unwrap().login, "alice");
    assert!(use_cases.is_draft);
    assert_eq!(
        (
            use_cases.base_ref_name.as_str(),
            use_cases.head_ref_name.as_str()
        ),
        ("a", "b")
    );
    assert_eq!(use_cases.head_ref_oid, s.fx.pr_head(2));
    assert!(!use_cases.updated_at.is_empty());
    assert!(use_cases.matches_filter);
    assert!(!use_cases.followed);
    assert_eq!(use_cases.ci, None);

    let domain = row(&list, 1).ci.as_ref().expect("CI on #1");
    assert_eq!(
        (domain.state, domain.total, domain.succeeded),
        (CiState::Success, 3, 3)
    );
    let api = row(&list, 4).ci.as_ref().expect("CI on #4");
    assert_eq!((api.state, api.failed), (CiState::Failure, 2));

    let fork = row(&list, 6);
    assert!(fork.is_cross_repository);
    assert_eq!(fork.head_repository_owner.as_deref(), Some(FORK_OWNER));
    assert!(!row(&list, 5).is_draft);

    // One R3 for the list, one R11 for all CI states, and R1 once, since your login wasn't known
    // yet (the app usually learns it on launch, through `github_status`).
    assert_eq!(
        s.github.read_operations(),
        [
            OperationId::R2,
            OperationId::R3,
            OperationId::R1,
            OperationId::R11
        ]
    );
    s.github.clear_log();
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    assert_eq!(
        s.github.read_operations(),
        [OperationId::R3, OperationId::R11]
    );
}

#[test]
fn mine_is_split_off_the_open_list_with_the_stack_below_your_prs() {
    let s = Scenario::new();
    // #3 (in the middle of `main ← #1 ← #2 ← #3 ← #4`) and #5 are yours: GitHub logins are
    // case-insensitive. Alice stacked #4 on top of #3.
    repository_with_prs_by(&s, |number| match number {
        3 | 5 => "Reviewer-Tester",
        6 => "visitor",
        _ => "alice",
    });
    assert!(VIEWER.eq_ignore_ascii_case("Reviewer-Tester"));
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert_eq!(list.viewer_login.as_deref(), Some(VIEWER));
    // Every open PR, as before.
    assert_eq!(
        stacks(&list),
        ["main ← #6", "main ← #5", "main ← #1 ← #2 ← #3 ← #4"]
    );
    // Yours, with the PRs yours are stacked on, but not the ones stacked on top of yours.
    let mine = PullRequestList {
        stacks: list.mine.clone(),
        ..list.clone()
    };
    assert_eq!(stacks(&mine), ["main ← #5", "main ← #1 ← #2 ← #3"]);
    let by_viewer: Vec<u64> = list
        .pull_requests
        .iter()
        .filter(|pr| pr.by_viewer)
        .map(|pr| pr.number)
        .collect();
    assert_eq!(by_viewer, [5, 3]);
    // The split needs no GitHub search (R4): the open list (R3) serves both sections.
    assert!(!s.github.read_operations().contains(&OperationId::R4));

    // Offline, and after a restart, your login and PRs are still known.
    s.set_offline(true);
    drop(core);
    let core = s.open_core();
    let cached = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(cached.viewer_login.as_deref(), Some(VIEWER));
    assert_eq!(cached.mine, list.mine);
}

#[test]
fn mine_is_empty_until_your_login_is_known() {
    let s = Scenario::new();
    repository_with_prs_by(&s, |_| VIEWER);
    let (core, id) = s.core_with_repository();
    // R1 fails, R3 doesn't: the list loads, without your PRs split off.
    s.github.fail_next(
        OperationId::R1,
        Error::Forbidden {
            message: "Resource not accessible".into(),
            accepted_permissions: None,
        },
    );

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert_eq!(numbers(&list), [6, 5, 4, 3, 2, 1]);
    assert_eq!(list.viewer_login, None);
    assert!(list.mine.is_empty());
    assert!(list.pull_requests.iter().all(|pr| !pr.by_viewer));

    // Checking your login (the app does on launch) is enough: no reload from GitHub needed.
    core.github_status();
    let list = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(list.mine.len(), 3);
}

#[test]
fn assignees_and_avatar_urls_are_listed_and_kept_offline() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github.set_assignees(&s.repo.pr(1), &["carol", "dave"]);
    s.github.set_assignees(&s.repo.pr(5), &["bob"]);
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    let assignees = |list: &PullRequestList, number| -> Vec<(String, Option<String>)> {
        row(list, number)
            .assignees
            .iter()
            .map(|a| (a.login.clone(), a.avatar_url.clone()))
            .collect()
    };
    assert_eq!(
        assignees(&list, 1),
        [
            ("carol".to_owned(), Some(fake::avatar_url("carol"))),
            ("dave".to_owned(), Some(fake::avatar_url("dave"))),
        ]
    );
    assert_eq!(
        assignees(&list, 5),
        [("bob".to_owned(), Some(fake::avatar_url("bob")))]
    );
    assert!(assignees(&list, 2).is_empty());
    assert_eq!(
        row(&list, 1).author_avatar_url,
        Some(fake::avatar_url("alice"))
    );

    s.set_offline(true);
    drop(core);
    let core = s.open_core();
    let cached = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(assignees(&cached, 1), assignees(&list, 1));
    assert_eq!(cached, list);
}

#[test]
fn rows_mark_your_direct_review_requests() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github.request_review(
        &s.repo.pr(5),
        RequestedReviewer::User {
            login: VIEWER.to_uppercase(),
        },
    );
    s.github.request_review(
        &s.repo.pr(1),
        RequestedReviewer::User {
            login: "someone-else".into(),
        },
    );
    // Team membership isn't known without R4, so team requests aren't marked.
    s.github.set_viewer_teams(&[("acme", "backend")]);
    s.github.request_review(
        &s.repo.pr(3),
        RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "backend".into(),
        },
    );
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    let requested: Vec<u64> = list
        .pull_requests
        .iter()
        .filter(|pr| pr.review_requested)
        .map(|pr| pr.number)
        .collect();
    assert_eq!(requested, [5]);
    assert_eq!(row(&list, 3).requested_reviewers, ["acme/backend"]);
}

#[test]
fn review_requested_includes_team_requests_and_keeps_the_stack_below() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github.set_viewer_teams(&[("acme", "backend")]);
    s.github.request_review(
        &s.repo.pr(3),
        RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "backend".into(),
        },
    );
    s.github.request_review(
        &s.repo.pr(5),
        RequestedReviewer::User {
            login: VIEWER.into(),
        },
    );
    // Not for me: another team, another person.
    s.github.request_review(
        &s.repo.pr(6),
        RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "frontend".into(),
        },
    );
    s.github.request_review(
        &s.repo.pr(1),
        RequestedReviewer::User {
            login: "someone-else".into(),
        },
    );
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::ReviewRequested)
        .unwrap();

    let matching: Vec<u64> = list
        .pull_requests
        .iter()
        .filter(|pr| pr.matches_filter)
        .map(|pr| pr.number)
        .collect();
    assert_eq!(matching, [5, 3]);
    // #3 is shown on top of the PRs it's stacked on, which are listed but don't match. (The
    // request to someone else made #1 the most recently updated PR, so its stack comes first.)
    assert_eq!(stacks(&list), ["main ← #1 ← #2 ← #3", "main ← #5"]);
    assert!(!row(&list, 1).matches_filter && !row(&list, 2).matches_filter);
    assert_eq!(row(&list, 3).requested_reviewers, ["acme/backend"]);
    assert_eq!(row(&list, 5).requested_reviewers, [VIEWER]);
}

#[test]
fn mine_and_involves_me_filter_on_github() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.fx.create_branch("mine", "main");
    s.fx.commit("mine", "mine", vec![write("mine.txt", "mine\n")]);
    let mine = s.fx.open_pr("mine", "main");
    s.publish_with(mine, |pr| pr.title("My change").author(VIEWER));
    s.github
        .add_conversation_comment(&s.repo.pr(4), VIEWER, "Looks close!");
    let (core, id) = s.core_with_repository();

    let list = core.refresh_pull_request_list(id, PrFilter::Mine).unwrap();
    assert_eq!(numbers(&list), [mine]);

    let list = core
        .refresh_pull_request_list(id, PrFilter::InvolvesMe)
        .unwrap();
    let matching: Vec<u64> = list
        .pull_requests
        .iter()
        .filter(|pr| pr.matches_filter)
        .map(|pr| pr.number)
        .collect();
    assert_eq!(matching, [4, mine]);
    assert_eq!(
        stacks(&list),
        [
            "main ← #1 ← #2 ← #3 ← #4",
            format!("main ← #{mine}").as_str()
        ]
    );
}

#[test]
fn a_pr_whose_base_branch_has_no_open_pr_is_the_root_of_its_stack() {
    let s = Scenario::new();
    repository_with_prs(&s);
    // #1 was merged into main without deleting its branch; #2 still targets `a`.
    s.github.merge(&s.repo.pr(1));
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert!(!numbers(&list).contains(&1));
    assert_eq!(
        stacks(&list),
        ["main ← #6", "main ← #5", "a ← #2 ← #3 ← #4"]
    );
}

#[test]
fn the_last_loaded_list_stays_available_offline_with_its_load_time() {
    let s = Scenario::new();
    repository_with_prs(&s);
    let (core, id) = s.core_with_repository();
    let loaded = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    s.set_offline(true);
    let error = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap_err();

    assert!(matches!(error, CoreError::Offline { .. }), "{error:?}");
    assert_eq!(error.user_message().code, "offline");
    assert!(error.to_string().contains("can't be reached"), "{error}");
    let cached = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(cached, loaded);
    // Also after a restart.
    drop(core);
    let core = s.open_core();
    assert_eq!(
        core.pull_request_list(id, PrFilter::AllOpen).unwrap(),
        loaded
    );
    // A filter that was never loaded is empty, with no load time.
    let never = core.pull_request_list(id, PrFilter::Mine).unwrap();
    assert_eq!(never.loaded_at, None);
    assert!(never.pull_requests.is_empty() && never.stacks.is_empty());
}

#[test]
fn refreshing_replaces_the_last_loaded_list() {
    let s = Scenario::new();
    repository_with_prs(&s);
    let (core, id) = s.core_with_repository();
    let first = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    s.github.close(&s.repo.pr(5));
    s.github.set_draft(&s.repo.pr(4), true);
    let second = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert!(!numbers(&second).contains(&5));
    assert!(row(&second, 4).is_draft);
    assert!(second.loaded_at >= first.loaded_at);
    assert_eq!(
        core.pull_request_list(id, PrFilter::AllOpen).unwrap(),
        second
    );
}

#[test]
fn ci_that_cannot_be_loaded_does_not_hide_the_list() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github
        .set_ci(&s.repo.pr(1), rollup(GitHubCiState::Success, 1, 0, 0));
    s.github.fail_next(
        OperationId::R11,
        Error::Forbidden {
            message: "Resource not accessible".into(),
            accepted_permissions: Some("checks=read".into()),
        },
    );
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    assert_eq!(list.pull_requests.len(), 6);
    assert!(list.pull_requests.iter().all(|pr| pr.ci.is_none()));
    let warning = list.warning.expect("a warning");
    assert!(warning.contains("CI status"), "{warning}");
}

#[test]
fn github_errors_are_explained() {
    let s = Scenario::new();
    let (core, id) = s.core_with_repository();

    s.github.fail_next(
        OperationId::R3,
        Error::NotAuthenticated {
            message: "no token".into(),
        },
    );
    let error = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap_err();
    assert_eq!(error.user_message().code, "github");
    assert!(error.to_string().contains("gh auth login"), "{error}");

    s.github.fail_next(
        OperationId::R4,
        Error::RateLimited {
            message: "API rate limit exceeded".into(),
            retry_after_secs: None,
            reset_at: None,
        },
    );
    let error = core
        .refresh_pull_request_list(id, PrFilter::ReviewRequested)
        .unwrap_err();
    assert!(error.to_string().contains("rate limit"), "{error}");
    // Nothing was stored for the failed loads.
    assert_eq!(
        core.pull_request_list(id, PrFilter::AllOpen)
            .unwrap()
            .loaded_at,
        None
    );
}

#[test]
fn the_repository_counts_its_open_prs_from_the_last_loaded_list() {
    let s = Scenario::new();
    repository_with_prs(&s);
    let (core, id) = s.core_with_repository();
    assert_eq!(core.repository(id).unwrap().open_pull_request_count, None);

    // Any filter counts every open PR, not only the listed ones.
    core.refresh_pull_request_list(id, PrFilter::Mine).unwrap();
    assert_eq!(
        core.repository(id).unwrap().open_pull_request_count,
        Some(6)
    );

    s.github.close(&s.repo.pr(6));
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    assert_eq!(
        core.list_repositories().unwrap()[0].open_pull_request_count,
        Some(5)
    );

    // Offline, the last known count stays.
    s.set_offline(true);
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap_err();
    assert_eq!(
        core.repository(id).unwrap().open_pull_request_count,
        Some(5)
    );
}

#[test]
fn an_unknown_repository_is_reported() {
    let s = Scenario::new();
    let core = s.open_core();

    let error = core
        .pull_request_list(RepositoryId(42), PrFilter::AllOpen)
        .unwrap_err();

    assert!(matches!(error, CoreError::RepositoryNotFound { .. }));
}

#[test]
fn rows_say_where_each_pr_stands_with_its_reviewers() {
    let s = Scenario::new();
    repository_with_prs(&s);
    s.github
        .add_review(&s.repo.pr(1), "carol", ReviewState::Approved, "Looks good");
    s.github.add_review(
        &s.repo.pr(3),
        "dave",
        ReviewState::ChangesRequested,
        "Not yet",
    );
    let (core, id) = s.core_with_repository();
    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    assert_eq!(row(&list, 1).review_status, Some(ReviewStatus::Approved));
    assert_eq!(
        row(&list, 3).review_status,
        Some(ReviewStatus::ChangesRequested)
    );
    assert_eq!(row(&list, 4).review_status, Some(ReviewStatus::Waiting));
    // The cached list says the same, offline.
    s.set_offline(true);
    let cached = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(row(&cached, 1).review_status, Some(ReviewStatus::Approved));
}

#[test]
fn rows_carry_each_reviewers_verdict_the_size_and_conflicts() {
    let s = Scenario::new();
    repository_with_prs(&s);
    // Carol approves after asking for changes: only her latest verdict counts. Dave comments,
    // which isn't a verdict.
    s.github.add_review(
        &s.repo.pr(1),
        "carol",
        ReviewState::ChangesRequested,
        "Not yet",
    );
    s.github
        .add_review(&s.repo.pr(1), "carol", ReviewState::Approved, "Now yes");
    s.github
        .add_review(&s.repo.pr(1), "dave", ReviewState::Commented, "Hm");
    s.github.add_review(
        &s.repo.pr(1),
        "erin",
        ReviewState::ChangesRequested,
        "Please split",
    );
    s.github.set_size(&s.repo.pr(1), 120, 14, 5);
    s.github
        .set_mergeable(&s.repo.pr(1), Mergeable::Conflicting);
    s.github.set_mergeable(&s.repo.pr(5), Mergeable::Mergeable);
    let (core, id) = s.core_with_repository();

    let list = core
        .refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();

    let first = row(&list, 1);
    let verdicts: Vec<(&str, bool)> = first
        .latest_reviews
        .iter()
        .map(|review| (review.login.as_str(), review.approved))
        .collect();
    assert_eq!(verdicts, [("carol", true), ("erin", false)]);
    assert!(first.latest_reviews[0].avatar_url.is_some());
    assert_eq!(
        first.size,
        Some(PrSize {
            additions: 120,
            deletions: 14,
            changed_files: 5
        })
    );
    assert_eq!(first.has_conflicts, Some(true));
    assert_eq!(row(&list, 5).has_conflicts, Some(false));
    // GitHub hasn't worked it out yet.
    assert_eq!(row(&list, 4).has_conflicts, None);
    assert!(row(&list, 4).latest_reviews.is_empty());

    // The cached list says the same, offline.
    s.set_offline(true);
    let cached = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    assert_eq!(row(&cached, 1), first);
}
