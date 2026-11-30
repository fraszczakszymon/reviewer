//! `@` suggestions in comment boxes (story 228): the PR's participants first, newest first and
//! offline too, then the repository's assignable users; never you.

mod support;

use reviewer_core::PrFilter;
use reviewer_github::fake::NewThread;
use reviewer_github::{Error as GitHubError, OperationId, ReviewState};
use reviewer_testkit::write;
use support::VIEWER;
use support::scenario::Scenario;

/// PR #1 by alice: bob comments, carol approves, dave writes a thread; erin and VIEWER are
/// assignable too.
fn scenario() -> (Scenario, reviewer_core::Core, reviewer_core::RepositoryId, u64) {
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
    s.github.add_conversation_comment(&r, VIEWER, "my own comment");
    s.github.add_assignable_user(&s.repo, "erin", Some("Erin Example"));
    s.github.add_assignable_user(&s.repo, "bob", Some("Bob Builder"));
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
fn participants_come_first_newest_first_then_everyone_assignable_and_never_you() {
    let (_s, core, id, pr) = scenario();
    let candidates = core.mention_candidates(id, Some(pr)).unwrap();
    // The author, then the most recent participant first; erin only from R12.
    assert_eq!(logins(&candidates), ["alice", "dave", "carol", "bob", "erin"]);
    assert!(candidates[..4].iter().all(|c| c.participant));
    assert!(!candidates[4].participant);
    // A participant who is also assignable gets their name from R12.
    let bob = candidates.iter().find(|c| c.login == "bob").unwrap();
    assert_eq!(bob.name.as_deref(), Some("Bob Builder"));
    assert!(bob.avatar_url.is_some());
}

#[test]
fn offline_the_participants_are_still_there() {
    let (s, core, id, pr) = scenario();
    s.github.set_offline(true);
    let candidates = core.mention_candidates(id, Some(pr)).unwrap();
    assert_eq!(logins(&candidates), ["alice", "dave", "carol", "bob"]);
}

#[test]
fn without_a_pr_or_without_r12_access_it_suggests_what_it_can() {
    let (s, core, id, _pr) = scenario();
    let candidates = core.mention_candidates(id, None).unwrap();
    assert_eq!(logins(&candidates), ["bob", "erin"]);

    let (s2, core2, id2, pr2) = scenario();
    s2.github.fail_always(
        OperationId::R12,
        GitHubError::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: None,
        },
    );
    let candidates = core2.mention_candidates(id2, Some(pr2)).unwrap();
    assert_eq!(logins(&candidates), ["alice", "dave", "carol", "bob"]);
    drop(s);
}
