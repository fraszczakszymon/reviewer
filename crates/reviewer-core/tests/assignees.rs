//! Assigning people from the PR list (R12, W9): who can be assigned, assigning and unassigning,
//! the PR list cache following along, the audit log, and assigning yourself following the PR.
//! Driven through the core service API against a real fixture repository and the fake GitHub.

mod support;

use reviewer_core::{CoreError, PrFilter, RepositoryId};
use reviewer_github::{OperationId, WriteRequest};
use reviewer_testkit::write;
use support::VIEWER;
use support::scenario::Scenario;

/// One open PR (#1) on GitHub, with you, alice and bob assignable.
fn scenario() -> (Scenario, reviewer_core::Core, RepositoryId) {
    let s = Scenario::new();
    s.fx.create_branch("fix", "main");
    s.fx.commit("fix", "fix", vec![write("fix.txt", "fix\n")]);
    assert_eq!(s.fx.open_pr("fix", "main"), 1);
    s.publish_with(1, |pr| pr.title("Fix").author("alice"));
    s.github
        .add_assignable_user(&s.repo, "bob", Some("Bob Builder"));
    s.github.add_assignable_user(&s.repo, "alice", None);
    s.github.add_assignable_user(&s.repo, VIEWER, Some("Me"));
    let (core, id) = s.core_with_repository();
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .expect("load the PR list");
    (s, core, id)
}

fn listed_assignees(core: &reviewer_core::Core, id: RepositoryId) -> Vec<String> {
    let list = core.pull_request_list(id, PrFilter::AllOpen).unwrap();
    let row = list.pull_requests.iter().find(|r| r.number == 1).unwrap();
    row.assignees.iter().map(|a| a.login.clone()).collect()
}

#[test]
fn lists_everyone_assignable_with_you_first_and_loads_them_once() {
    let (s, core, id) = scenario();
    let people = core.assignable_users(id, false).unwrap();
    let logins: Vec<_> = people.iter().map(|p| p.login.as_str()).collect();
    assert_eq!(logins, [VIEWER, "alice", "bob"]);
    assert!(people[0].is_viewer);
    assert_eq!(people[2].name.as_deref(), Some("Bob Builder"));
    assert!(people[2].avatar_url.is_some());

    // Cached for the session; `refresh` asks again.
    core.assignable_users(id, false).unwrap();
    let r12 = |s: &Scenario| {
        s.github
            .read_operations()
            .iter()
            .filter(|op| **op == OperationId::R12)
            .count()
    };
    assert_eq!(r12(&s), 1);
    core.assignable_users(id, true).unwrap();
    assert_eq!(r12(&s), 2);
}

#[test]
fn assigning_a_teammate_writes_once_updates_the_list_and_is_audited() {
    let (s, core, id) = scenario();
    let change = core.set_pull_request_assignee(id, 1, "bob", true).unwrap();
    assert_eq!(
        change
            .assignees
            .iter()
            .map(|a| a.login.as_str())
            .collect::<Vec<_>>(),
        ["bob"]
    );
    // With their profile name, for the list's hover card.
    assert_eq!(change.assignees[0].name.as_deref(), Some("Bob Builder"));
    assert!(change.followed.is_none());
    assert_eq!(s.github.write_operations(), [OperationId::W9]);
    let WriteRequest::SetAssigned(sent) = &s.github.successful_writes()[0] else {
        panic!("not a W9");
    };
    assert!(sent.assigned);
    assert_eq!(sent.login, "bob");

    // The cached list shows it at once, and so does GitHub on the next refresh.
    assert_eq!(listed_assignees(&core, id), ["bob"]);
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    assert_eq!(listed_assignees(&core, id), ["bob"]);

    let audit = core.audit_log(10).unwrap();
    assert_eq!(audit[0].operation, "W9");
    assert_eq!(audit[0].number, Some(1));
    assert_eq!(audit[0].summary, "assign bob");
    assert!(core.list_followed_pull_requests().unwrap().is_empty());

    let change = core.set_pull_request_assignee(id, 1, "bob", false).unwrap();
    assert!(change.assignees.is_empty());
    assert!(listed_assignees(&core, id).is_empty());
    assert_eq!(core.audit_log(10).unwrap()[0].summary, "unassign bob");
}

#[test]
fn assigning_yourself_follows_the_pr() {
    let (s, core, id) = scenario();
    let change = core.set_pull_request_assignee(id, 1, VIEWER, true).unwrap();
    let followed = change.followed.expect("the PR is followed");
    assert_eq!(followed.number, 1);
    let followed: Vec<_> = core
        .list_followed_pull_requests()
        .unwrap()
        .iter()
        .map(|pr| pr.number)
        .collect();
    assert_eq!(followed, [1]);
    assert_eq!(listed_assignees(&core, id), [VIEWER]);

    // Already followed: unassigning and assigning again don't follow twice.
    core.set_pull_request_assignee(id, 1, VIEWER, false)
        .unwrap();
    let again = core.set_pull_request_assignee(id, 1, VIEWER, true).unwrap();
    assert!(again.followed.is_none());
    assert_eq!(s.github.write_operations(), [OperationId::W9; 3]);
}

#[test]
fn someone_not_assignable_is_refused_before_anything_is_sent() {
    let (s, core, id) = scenario();
    let error = core
        .set_pull_request_assignee(id, 1, "stranger", true)
        .unwrap_err();
    assert!(
        matches!(error, CoreError::InvalidAssignee { ref message } if message.contains("stranger")),
        "{error}"
    );
    assert!(s.github.write_operations().is_empty());
}

#[test]
fn offline_assigning_fails_with_an_offline_error() {
    let (s, core, id) = scenario();
    core.assignable_users(id, false).unwrap();
    s.set_offline(true);
    let error = core
        .set_pull_request_assignee(id, 1, "bob", true)
        .unwrap_err();
    assert!(matches!(error, CoreError::Offline { .. }), "{error}");
    assert!(listed_assignees(&core, id).is_empty());
}
