//! The PR list (R3, R4, R11): filters, stack trees and the offline cache, driven through the core
//! service API against real fixture repositories and the fake GitHub.

mod support;

use reviewer_core::{
    CiState, CoreError, PrFilter, PrStack, PrStackNode, PullRequestList, PullRequestRow,
    RepositoryId,
};
use reviewer_github::{
    CiCounts, CiRollup, CiState as GitHubCiState, Error, OperationId, RequestedReviewer,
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

    s.publish_with(1, |pr| pr.title("Domain model").author("alice"));
    s.publish_with(2, |pr| pr.title("Use cases").author("alice").draft());
    s.publish_with(3, |pr| pr.title("Repository").author("alice"));
    s.publish_with(4, |pr| pr.title("API endpoint").author("alice"));
    s.publish_with(5, |pr| pr.title("Lone fix").author("bob"));
    s.publish_with(6, |pr| pr.title("Typo").author("visitor"));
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

    // One R3 for the list, one R11 for all CI states.
    assert_eq!(
        s.github.read_operations(),
        [OperationId::R2, OperationId::R3, OperationId::R11]
    );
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
