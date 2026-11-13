//! GitHub access (ticket 31): the access mode, read-only mode and "Test connection", driven
//! through the core service API with the fake GitHub. Nothing here reaches the real GitHub.

mod support;

use std::sync::Arc;

use reviewer_core::{
    AccessMode, Core, CoreError, DraftTarget, NewDraft, NewOutboxItem, PublishError,
    PublishRequest, RepositoryId, ReviewEvent,
};
use reviewer_github::{DiffSide, Error as GitHubError, OperationId};
use reviewer_testkit::{numbered_lines, write};
use support::scenario::Scenario;

const APP: &str = "src/app.py";

fn scenario() -> (Scenario, Core, RepositoryId, u64) {
    let s = Scenario::new();
    s.fx.commit(
        "main",
        "base",
        vec![write(APP, numbered_lines("line", 1..=40))],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "change",
        vec![write(APP, numbered_lines("new", 1..=40))],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish_with(pr, |new| new.title("Change").author("alice"));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).expect("follow");
    s.github.clear_log();
    (s, core, id, pr)
}

fn draft(core: &Core, id: RepositoryId, pr: u64) {
    core.create_draft(
        id,
        pr,
        &NewDraft {
            path: APP.into(),
            target: DraftTarget::Lines {
                side: DiffSide::Right,
                start: 3,
                end: 3,
            },
            body: "Hm".into(),
        },
    )
    .expect("a draft saves");
}

fn comment() -> NewOutboxItem {
    NewOutboxItem::Comment {
        body: "Thanks".into(),
    }
}

#[test]
fn read_only_mode_refuses_publish_send_now_and_comments_but_drafts_still_save() {
    let (s, core, id, pr) = scenario();
    assert!(!core.github_access().read_only);
    core.set_github_read_only(true);
    assert!(core.github_access().read_only);

    draft(&core, id, pr);
    let queued = core.queue_outbox_item(id, pr, &comment()).expect("queues");

    let request = PublishRequest {
        body: "LGTM".into(),
        event: ReviewEvent::Comment,
    };
    let error = core.publish_review(id, pr, &request).unwrap_err();
    assert!(
        matches!(error, PublishError::Core(CoreError::ReadOnly)),
        "{error:?}"
    );
    assert_eq!(error.code(), "read_only");
    assert!(matches!(
        core.send_now(id, pr, &comment()),
        Err(CoreError::ReadOnly)
    ));
    assert!(matches!(
        core.send_outbox_item_now(queued.id),
        Err(CoreError::ReadOnly)
    ));

    // The preview says why, and nothing reached GitHub; the draft and item are still there.
    let preview = core.publish_preview(id, pr, &request).unwrap();
    assert_eq!(preview.blocked.unwrap().code, "read_only");
    assert!(s.github.write_operations().is_empty());
    assert_eq!(core.pull_request_outbox(id, pr).unwrap().len(), 1);

    // Writable again: the same publish goes through.
    core.set_github_read_only(false);
    core.publish_review(id, pr, &request).expect("publishes");
    assert!(!s.github.write_operations().is_empty());
}

#[test]
fn read_only_survives_a_restart_and_switching_clears_it() {
    let (s, core, _, _) = scenario();
    core.set_github(Arc::new(s.github.clone()), AccessMode::Pat)
        .unwrap();
    core.set_github_read_only(true);
    drop(core);

    let core = s.open_core();
    let access = core.github_access();
    assert_eq!(access.mode, AccessMode::Pat);
    assert!(access.read_only);

    core.set_github(Arc::new(s.github.clone()), AccessMode::Gh)
        .unwrap();
    let access = core.github_access();
    assert_eq!(access.mode, AccessMode::Gh);
    assert!(!access.read_only);
}

#[test]
fn a_forbidden_write_through_a_token_turns_read_only_on() {
    let (s, core, id, pr) = scenario();
    core.set_github(Arc::new(s.github.clone()), AccessMode::Pat)
        .unwrap();
    s.github.fail_next(
        OperationId::W8,
        GitHubError::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: Some("pull_requests=write".into()),
        },
    );
    assert!(core.send_now(id, pr, &comment()).is_err());
    assert!(core.github_access().read_only);
    assert!(matches!(
        core.send_now(id, pr, &comment()),
        Err(CoreError::ReadOnly)
    ));
}

#[test]
fn a_forbidden_write_through_gh_does_not() {
    let (s, core, id, pr) = scenario();
    s.github.fail_next(
        OperationId::W8,
        GitHubError::Forbidden {
            message: "no access".into(),
            accepted_permissions: None,
        },
    );
    assert!(core.send_now(id, pr, &comment()).is_err());
    assert!(!core.github_access().read_only);
}

#[test]
fn test_connection_runs_every_read_and_never_a_write() {
    let (s, core, id, pr) = scenario();
    let test = core.test_github_connection(id, pr).unwrap();
    let operations: Vec<_> = test.checks.iter().map(|c| c.operation.as_str()).collect();
    assert_eq!(
        operations,
        [
            "R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8", "R9", "R10", "R11", "R12", "R13"
        ]
    );
    assert!(test.all_passed, "{test:?}");
    assert!(s.github.write_operations().is_empty());
}

#[test]
fn test_connection_names_the_missing_permission() {
    let (s, core, id, pr) = scenario();
    s.github.fail_always(
        OperationId::R11,
        GitHubError::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: None,
        },
    );
    s.github.fail_always(
        OperationId::R7,
        GitHubError::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: Some("pull_requests=read".into()),
        },
    );
    let test = core.test_github_connection(id, pr).unwrap();
    assert!(!test.all_passed);
    let failed: Vec<_> = test.checks.iter().filter(|c| !c.passed).collect();
    assert_eq!(failed.len(), 2);
    assert_eq!(failed[0].operation, "R7");
    assert_eq!(
        failed[0].missing_permission.as_deref(),
        Some("pull_requests=read")
    );
    assert_eq!(failed[1].operation, "R11");
    assert_eq!(
        failed[1].missing_permission.as_deref(),
        Some("Checks: read, Commit statuses: read")
    );
    assert_eq!(test.checks.iter().filter(|c| c.passed).count(), 11);
}
