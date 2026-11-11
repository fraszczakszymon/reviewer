//! The conversation panel's data, driven through the core service API against fixture
//! repositories and the fake GitHub.

mod support;

use reviewer_core::{ConversationItem, ItemKind};
use reviewer_github::{Author, OperationId, ReviewState};
use reviewer_testkit::write;
use support::scenario::Scenario;

fn feature_pr(s: &Scenario) -> u64 {
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![write("src/lib.py", "print('feature')\n")],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish_with(pr, |new| {
        new.title("Add the feature")
            .author("alice")
            .body("Adds the feature.")
    });
    pr
}

fn kinds(items: &[ConversationItem]) -> Vec<(ItemKind, Option<&str>)> {
    items
        .iter()
        .map(|item| (item.kind, item.author.as_deref()))
        .collect()
}

fn conversation_reads(s: &Scenario) -> Vec<OperationId> {
    s.github
        .read_operations()
        .into_iter()
        .filter(|op| matches!(op, OperationId::R8 | OperationId::R9))
        .collect()
}

#[test]
fn following_fetches_the_conversation_and_orders_it_by_time() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    s.github
        .add_conversation_comment(&r, "bob", "first comment");
    s.github
        .add_review(&r, "carol", ReviewState::Approved, "Looks good");
    s.github
        .add_conversation_comment(&r, "bob", "second comment");
    let (core, id) = s.core_with_repository();

    core.follow_pull_request(id, pr).unwrap();

    assert_eq!(
        conversation_reads(&s),
        vec![OperationId::R8, OperationId::R9]
    );
    let conversation = core.conversation(id, pr).unwrap();
    assert!(conversation.fetched_at.is_some());
    assert_eq!(
        kinds(&conversation.items),
        vec![
            (ItemKind::Description, Some("alice")),
            (ItemKind::Comment, Some("bob")),
            (ItemKind::Review, Some("carol")),
            (ItemKind::Comment, Some("bob")),
        ]
    );
    assert_eq!(conversation.items[0].body, "Adds the feature.");
    assert_eq!(conversation.items[2].state.as_deref(), Some("APPROVED"));
    assert!(conversation.items.windows(2).all(|w| w[0].at <= w[1].at));
}

#[test]
fn bots_are_flagged_and_empty_commented_reviews_are_skipped() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    s.github.add_review(
        &r,
        Author::bot("coderabbitai"),
        ReviewState::Commented,
        "**Actionable comments posted: 2**",
    );
    // Only carries inline threads: skipped.
    s.github.add_review(&r, "carol", ReviewState::Commented, "");
    // Empty body, but the state matters: kept.
    s.github.add_review(&r, "dave", ReviewState::Approved, "");
    s.github.add_conversation_comment(
        &r,
        Author::bot("coderabbitai"),
        "<details>walkthrough</details>",
    );
    let (core, id) = s.core_with_repository();

    core.follow_pull_request(id, pr).unwrap();
    let items = core.conversation(id, pr).unwrap().items;

    assert_eq!(
        kinds(&items),
        vec![
            (ItemKind::Description, Some("alice")),
            (ItemKind::Review, Some("coderabbitai")),
            (ItemKind::Review, Some("dave")),
            (ItemKind::Comment, Some("coderabbitai")),
        ]
    );
    assert!(!items[0].is_bot);
    assert!(items[1].is_bot);
    assert!(!items[2].is_bot);
    assert_eq!(items[2].state.as_deref(), Some("APPROVED"));
    assert!(items[3].is_bot);
}

#[test]
fn sync_refreshes_the_conversation_only_when_the_pr_changed() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();

    // Nothing changed: the poll is the only read.
    s.github.clear_log();
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(conversation_reads(&s), vec![]);

    // A new comment changes the PR.
    s.github.add_conversation_comment(&r, "bob", "late comment");
    s.github.clear_log();
    let report = core.sync_followed_pull_requests().unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(
        conversation_reads(&s),
        vec![OperationId::R8, OperationId::R9]
    );
    let items = core.conversation(id, pr).unwrap().items;
    assert_eq!(items.last().unwrap().body, "late comment");

    // And back to quiet.
    s.github.clear_log();
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(conversation_reads(&s), vec![]);
}

#[test]
fn the_conversation_reads_from_the_cache_offline_and_after_a_restart() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    s.github
        .add_conversation_comment(&s.repo.pr(pr), "bob", "hello");
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    drop(core);

    s.set_offline(true);
    let core = s.open_core();
    s.github.clear_log();
    let conversation = core.conversation(id, pr).unwrap();

    assert_eq!(conversation.items.len(), 2);
    assert_eq!(conversation.items[1].body, "hello");
    assert!(s.github.reads().is_empty());
}

#[test]
fn a_conversation_that_cannot_be_fetched_leaves_the_pr_unfollowed() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    s.github.fail_next(
        OperationId::R8,
        reviewer_github::Error::Offline {
            message: "no network".into(),
        },
    );

    assert!(core.follow_pull_request(id, pr).is_err());
    assert!(core.list_followed_pull_requests().unwrap().is_empty());
    assert!(s.reviewer_refs().is_empty());
}
