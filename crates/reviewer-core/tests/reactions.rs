//! Reactions (R7–R9 read them, W10 writes them): what people left under conversation comments,
//! reviews and thread comments comes with the cached conversation and threads; reacting (or
//! taking it back) goes to GitHub, is audited, and shows in the cache at once, offline too.
//! Driven through the core service API against a real fixture repository and the fake GitHub.

mod support;

use reviewer_core::{CoreError, Reaction, RepositoryId};
use reviewer_github::fake::NewThread;
use reviewer_github::{OperationId, ReactionContent, ReviewState};
use reviewer_testkit::write;
use support::scenario::Scenario;

/// A followed PR (#1) with a conversation comment by alice, a review by bob and a file thread by
/// carol, each with a ❤️ from someone else. Returns the three node ids.
fn scenario() -> (Scenario, reviewer_core::Core, RepositoryId, [String; 3]) {
    let s = Scenario::new();
    s.fx.create_branch("fix", "main");
    s.fx.commit("fix", "fix", vec![write("fix.txt", "fix\n")]);
    assert_eq!(s.fx.open_pr("fix", "main"), 1);
    s.publish_with(1, |pr| pr.title("Fix").author("dave"));
    let r = s.repo.pr(1);
    let comment = s.github.add_conversation_comment(&r, "alice", "Nice");
    let review = s
        .github
        .add_review(&r, "bob", ReviewState::Commented, "Some notes");
    let thread = s.github.add_thread(
        &r,
        NewThread::file("fix.txt", "Why a new file?").by("carol"),
    );
    for id in [&comment, &review, &thread.comment_id] {
        s.github.add_reaction(id, ReactionContent::Heart);
    }
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, 1).unwrap();
    (s, core, id, [comment, review, thread.comment_id])
}

fn heart(count: u64, viewer: bool) -> Reaction {
    Reaction {
        content: ReactionContent::Heart,
        count,
        viewer_reacted: viewer,
    }
}

fn thumbs_up(viewer: bool) -> Reaction {
    Reaction {
        content: ReactionContent::ThumbsUp,
        count: 1,
        viewer_reacted: viewer,
    }
}

fn conversation_reactions(
    core: &reviewer_core::Core,
    id: RepositoryId,
    item: &str,
) -> Vec<Reaction> {
    let conversation = core.conversation(id, 1).unwrap();
    conversation
        .items
        .into_iter()
        .find(|entry| entry.id == item)
        .unwrap_or_else(|| panic!("no conversation item {item}"))
        .reactions
}

fn thread_reactions(core: &reviewer_core::Core, id: RepositoryId, comment: &str) -> Vec<Reaction> {
    let threads = core.pull_request_threads(id, 1).unwrap();
    threads
        .placed
        .iter()
        .chain(&threads.outdated)
        .flat_map(|thread| &thread.comments)
        .find(|c| c.id == comment)
        .unwrap_or_else(|| panic!("no thread comment {comment}"))
        .reactions
        .clone()
}

#[test]
fn reactions_come_with_the_conversation_and_threads() {
    let (_s, core, id, [comment, review, thread]) = scenario();
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false)]
    );
    assert_eq!(
        conversation_reactions(&core, id, &review),
        [heart(1, false)]
    );
    assert_eq!(thread_reactions(&core, id, &thread), [heart(1, false)]);
}

#[test]
fn reacting_goes_to_github_is_audited_and_shows_at_once_offline_too() {
    let (s, core, id, [comment, review, thread]) = scenario();
    s.github.clear_log();
    let after = core
        .set_reaction(id, 1, &comment, ReactionContent::ThumbsUp, true)
        .unwrap();
    assert_eq!(after, [heart(1, false), thumbs_up(true)]);
    core.set_reaction(id, 1, &review, ReactionContent::Heart, true)
        .unwrap();
    core.set_reaction(id, 1, &thread, ReactionContent::ThumbsUp, true)
        .unwrap();
    assert_eq!(s.github.write_operations(), [OperationId::W10; 3]);
    assert_eq!(
        core.audit_log(10).unwrap()[2].summary,
        format!("react 👍 on {comment}")
    );
    assert_eq!(core.audit_log(10).unwrap()[2].number, Some(1));

    // The cache shows it without another sync, offline too.
    s.set_offline(true);
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false), thumbs_up(true)]
    );
    assert_eq!(conversation_reactions(&core, id, &review), [heart(2, true)]);
    assert_eq!(
        thread_reactions(&core, id, &thread),
        [heart(1, false), thumbs_up(true)]
    );

    // Taking it back needs GitHub.
    let error = core
        .set_reaction(id, 1, &comment, ReactionContent::ThumbsUp, false)
        .unwrap_err();
    assert!(matches!(error, CoreError::Offline { .. }), "{error}");
    s.set_offline(false);
    let after = core
        .set_reaction(id, 1, &comment, ReactionContent::ThumbsUp, false)
        .unwrap();
    assert_eq!(after, [heart(1, false)]);
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false)]
    );
}
