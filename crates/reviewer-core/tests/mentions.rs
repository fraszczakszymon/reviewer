//! `@` suggestions in comment boxes (story 228): the PR's participants first, newest first, at
//! once and offline too, then the repository's assignable users, then you.

mod support;

use reviewer_core::PrFilter;
use reviewer_github::fake::NewThread;
use reviewer_github::{Error as GitHubError, OperationId, ReviewState};
use reviewer_testkit::write;
use support::VIEWER;
use support::scenario::Scenario;

/// PR #1 by alice: bob comments, carol approves, dave writes a thread; erin and VIEWER are
/// assignable too.
fn scenario() -> (
    Scenario,
    reviewer_core::Core,
    reviewer_core::RepositoryId,
    u64,
) {
    let s = Scenario::new();
    s.fx.create_branch("feature", "main");
    s.fx.commit("feature", "feature", vec![write("src/lib.py", "x = 1\n")]);
    let pr = s.fx.open_pr("feature", "main");
    s.publish_with(pr, |new| new.title("Feature").author("alice"));
    let r = s.repo.pr(pr);
    s.github.add_conversation_comment(&r, "bob", "a question");
    s.github
        .add_review(&r, "carol", ReviewState::Approved, "Looks good");
    let mut thread = NewThread::line("src/lib.py", 1, "Why 1?");
    thread.author = "dave".into();
    s.github.add_thread(&r, thread);
    s.github
        .add_conversation_comment(&r, VIEWER, "my own comment");
    s.github
        .add_assignable_user(&s.repo, "erin", Some("Erin Example"));
    s.github
        .add_assignable_user(&s.repo, "bob", Some("Bob Builder"));
    s.github.add_assignable_user(&s.repo, VIEWER, Some("Me"));
    let (core, id) = s.core_with_repository();
    // The list's refresh is where Reviewer learns your login.
    core.refresh_pull_request_list(id, PrFilter::AllOpen)
        .unwrap();
    core.follow_pull_request(id, pr).unwrap();
    (s, core, id, pr)
}

fn logins(candidates: &[reviewer_core::MentionCandidate]) -> Vec<&str> {
    candidates.iter().map(|c| c.login.as_str()).collect()
}

#[test]
fn participants_come_first_newest_first_then_everyone_assignable_then_you() {
    let (_s, core, id, pr) = scenario();
    let candidates = core.mention_candidates(id, Some(pr), true).unwrap();
    // The author, then the most recent participant first; erin only from R12; you last.
    assert_eq!(
        logins(&candidates),
        ["alice", "dave", "carol", "bob", "erin", VIEWER]
    );
    assert!(candidates[..4].iter().all(|c| c.participant));
    assert!(!candidates[4].participant);
    let me = candidates.last().unwrap();
    assert!(me.is_viewer && !me.participant);
    assert_eq!(me.name.as_deref(), Some("Me"));
    assert!(candidates[..5].iter().all(|c| !c.is_viewer));
    // A participant who is also assignable gets their name from R12.
    let bob = candidates.iter().find(|c| c.login == "bob").unwrap();
    assert_eq!(bob.name.as_deref(), Some("Bob Builder"));
    assert!(bob.avatar_url.is_some());
}

#[test]
fn offline_the_participants_are_still_there() {
    let (s, core, id, pr) = scenario();
    s.github.set_offline(true);
    let candidates = core.mention_candidates(id, Some(pr), true).unwrap();
    assert_eq!(
        logins(&candidates),
        ["alice", "dave", "carol", "bob", VIEWER]
    );
}

#[test]
fn without_assignable_users_it_never_asks_github() {
    let (s, core, id, pr) = scenario();
    let before = s.github.read_operations().len();
    let candidates = core.mention_candidates(id, Some(pr), false).unwrap();
    assert_eq!(
        logins(&candidates),
        ["alice", "dave", "carol", "bob", VIEWER]
    );
    assert_eq!(s.github.read_operations().len(), before);
}

#[test]
fn without_a_pr_or_without_r12_access_it_suggests_what_it_can() {
    let (s, core, id, _pr) = scenario();
    let candidates = core.mention_candidates(id, None, true).unwrap();
    assert_eq!(logins(&candidates), ["bob", "erin", VIEWER]);

    let (s2, core2, id2, pr2) = scenario();
    s2.github.fail_always(
        OperationId::R12,
        GitHubError::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: None,
        },
    );
    let candidates = core2.mention_candidates(id2, Some(pr2), true).unwrap();
    assert_eq!(
        logins(&candidates),
        ["alice", "dave", "carol", "bob", VIEWER]
    );
    drop(s);
}
