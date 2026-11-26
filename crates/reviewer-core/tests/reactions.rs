//! Reactions (R7–R9 read them, W10 writes them; story 209): what people left under conversation
//! comments, reviews and thread comments comes with the cached conversation and threads. Reacting
//! (or taking it back) is queued in the outbox like a reply, offline too, and shows at once marked
//! pending; toggling it back before it's sent drops it; "Send now" and publishing send it (W10,
//! audited) and cache what GitHub answers. Driven through the core service API against a real
//! fixture repository and the fake GitHub.

mod support;

use reviewer_core::{
    CoreError, NewOutboxItem, OutboxKind, PublishRequest, Reaction, ReactionSubjectKind,
    RepositoryId, ReviewEvent,
};
use reviewer_github::fake::NewThread;
use reviewer_github::{OperationId, ReactionContent, ReviewState};
use reviewer_testkit::write;
use support::scenario::Scenario;

use OperationId::{W1, W4, W10};
use ReactionContent::{Heart, ThumbsUp};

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
        s.github.add_reaction(id, Heart);
    }
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, 1).unwrap();
    s.github.clear_log();
    (s, core, id, [comment, review, thread.comment_id])
}

fn reaction(content: ReactionContent, count: u64, viewer: bool, pending: bool) -> Reaction {
    Reaction {
        content,
        count,
        viewer_reacted: viewer,
        pending,
    }
}

fn heart(count: u64, viewer: bool) -> Reaction {
    reaction(Heart, count, viewer, false)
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

fn publish(
    core: &reviewer_core::Core,
    id: RepositoryId,
    body: &str,
) -> reviewer_core::PublishedReview {
    core.publish_review(
        id,
        1,
        &PublishRequest {
            body: body.into(),
            event: ReviewEvent::Comment,
        },
    )
    .expect("publish")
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
fn reacting_is_queued_offline_and_shows_at_once_marked_pending() {
    let (s, core, id, [comment, review, thread]) = scenario();
    s.set_offline(true);

    let shown = core
        .queue_reaction(id, 1, &comment, ThumbsUp, true)
        .unwrap();
    assert_eq!(shown, [heart(1, false), reaction(ThumbsUp, 1, true, true)]);
    core.queue_reaction(id, 1, &review, Heart, true).unwrap();
    core.queue_reaction(id, 1, &thread, ThumbsUp, true).unwrap();

    // Nothing reached GitHub: it waits in the outbox, where it counts like a reply.
    assert!(s.github.write_operations().is_empty());
    assert!(core.audit_log(10).unwrap().is_empty());
    let outbox = core.pull_request_outbox(id, 1).unwrap();
    assert_eq!(outbox.len(), 3);
    assert!(outbox.iter().all(|item| item.kind == OutboxKind::Reaction));
    let first = &outbox[0];
    assert_eq!(first.subject_id.as_deref(), Some(comment.as_str()));
    assert_eq!(
        (first.reaction, first.reacted),
        (Some(ThumbsUp), Some(true))
    );
    let subject = first.subject.as_ref().expect("the comment it's on");
    assert_eq!(subject.kind, ReactionSubjectKind::Comment);
    assert_eq!(subject.author.as_deref(), Some("alice"));
    assert_eq!(subject.body, "Nice");
    let on_thread = outbox[2].subject.as_ref().unwrap();
    assert_eq!(on_thread.kind, ReactionSubjectKind::ThreadComment);
    assert_eq!(on_thread.thread.as_ref().unwrap().origin.path, "fix.txt");
    assert_eq!(
        outbox[1].subject.as_ref().unwrap().kind,
        ReactionSubjectKind::Review
    );
    assert_eq!(core.review_data(id, 1).unwrap().outbox, 3);

    // Wherever the comment shows, offline: counted in, marked pending.
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false), reaction(ThumbsUp, 1, true, true)]
    );
    assert_eq!(
        conversation_reactions(&core, id, &review),
        [reaction(Heart, 2, true, true)]
    );
    assert_eq!(
        thread_reactions(&core, id, &thread),
        [heart(1, false), reaction(ThumbsUp, 1, true, true)]
    );
}

#[test]
fn toggling_a_queued_reaction_back_drops_it_without_asking_github() {
    let (s, core, id, [comment, review, _]) = scenario();

    core.queue_reaction(id, 1, &comment, ThumbsUp, true)
        .unwrap();
    // Reacting again with the same emoji keeps one item.
    core.queue_reaction(id, 1, &comment, ThumbsUp, true)
        .unwrap();
    assert_eq!(core.pull_request_outbox(id, 1).unwrap().len(), 1);
    let shown = core
        .queue_reaction(id, 1, &comment, ThumbsUp, false)
        .unwrap();
    assert_eq!(shown, [heart(1, false)]);
    assert!(core.pull_request_outbox(id, 1).unwrap().is_empty());
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false)]
    );

    // Taking back a heart you never left queues nothing.
    core.queue_reaction(id, 1, &review, Heart, false).unwrap();
    assert!(core.pull_request_outbox(id, 1).unwrap().is_empty());

    // Deleting it from the outbox drops it too.
    core.queue_reaction(id, 1, &review, Heart, true).unwrap();
    let item = core.pull_request_outbox(id, 1).unwrap().remove(0);
    core.delete_outbox_item(item.id).unwrap();
    assert_eq!(
        conversation_reactions(&core, id, &review),
        [heart(1, false)]
    );

    // Queued through the outbox's own entry point, the same emoji on the same comment replaces
    // what's there.
    for reacted in [true, false] {
        core.queue_outbox_item(
            id,
            1,
            &NewOutboxItem::Reaction {
                subject_id: comment.clone(),
                content: Heart,
                reacted,
            },
        )
        .unwrap();
    }
    let outbox = core.pull_request_outbox(id, 1).unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].reacted, Some(false));
    // A reaction has nothing to edit.
    let error = core
        .update_outbox_item(outbox[0].id, &Default::default())
        .unwrap_err();
    assert!(
        matches!(error, CoreError::InvalidOutboxItem { .. }),
        "{error}"
    );

    assert!(s.github.write_operations().is_empty());
}

#[test]
fn reacting_to_a_comment_the_pr_doesnt_have_is_refused() {
    let (s, core, id, _) = scenario();
    let error = core
        .queue_reaction(id, 1, "IC_nowhere", ThumbsUp, true)
        .unwrap_err();
    assert!(
        matches!(error, CoreError::InvalidOutboxItem { .. }),
        "{error}"
    );
    assert!(core.pull_request_outbox(id, 1).unwrap().is_empty());
    assert!(s.github.write_operations().is_empty());
}

#[test]
fn send_now_sends_a_queued_reaction_audited_and_caches_what_github_answers() {
    let (s, core, id, [comment, _, thread]) = scenario();
    core.queue_reaction(id, 1, &comment, ThumbsUp, true)
        .unwrap();
    let item = core.pull_request_outbox(id, 1).unwrap().remove(0);

    // Offline it stays queued, with nothing written.
    s.set_offline(true);
    let error = core.send_outbox_item_now(item.id).unwrap_err();
    assert!(matches!(error, CoreError::Offline { .. }), "{error}");
    assert_eq!(core.pull_request_outbox(id, 1).unwrap().len(), 1);
    s.set_offline(false);

    let sent = core.send_outbox_item_now(item.id).unwrap();
    assert_eq!(
        sent.reactions,
        Some(vec![heart(1, false), reaction(ThumbsUp, 1, true, false)])
    );
    assert_eq!(s.github.write_operations(), [W10]);
    let audit = &core.audit_log(10).unwrap()[0];
    assert_eq!(audit.summary, format!("react 👍 on {comment}"));
    assert_eq!(audit.number, Some(1));
    assert!(core.pull_request_outbox(id, 1).unwrap().is_empty());
    // On GitHub now, and cached: no longer pending, offline too.
    s.set_offline(true);
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false), reaction(ThumbsUp, 1, true, false)]
    );
    s.set_offline(false);

    // Taking it back goes the same way.
    core.queue_reaction(id, 1, &comment, ThumbsUp, false)
        .unwrap();
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false)]
    );
    let item = core.pull_request_outbox(id, 1).unwrap().remove(0);
    core.send_outbox_item_now(item.id).unwrap();
    assert_eq!(s.github.write_operations(), [W10, W10]);
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false)]
    );
    // A thread comment's reaction is cached in its thread.
    core.queue_reaction(id, 1, &thread, Heart, true).unwrap();
    let item = core.pull_request_outbox(id, 1).unwrap().remove(0);
    core.send_outbox_item_now(item.id).unwrap();
    assert_eq!(thread_reactions(&core, id, &thread), [heart(2, true)]);
}

#[test]
fn publishing_sends_queued_reactions_with_or_without_a_review() {
    let (s, core, id, [comment, review, thread]) = scenario();
    core.queue_reaction(id, 1, &comment, ThumbsUp, true)
        .unwrap();
    core.queue_reaction(id, 1, &thread, Heart, true).unwrap();

    // Only reactions: no review, as for queued comments and resolve actions.
    let preview = core
        .publish_preview(
            id,
            1,
            &PublishRequest {
                body: String::new(),
                event: ReviewEvent::Comment,
            },
        )
        .unwrap();
    assert!(!preview.starts_review);
    assert_eq!(preview.reactions.len(), 2);
    assert!(preview.blocked.is_none());
    let published = publish(&core, id, "");
    assert_eq!(published.review_id, None);
    assert_eq!(published.reactions, 2);
    assert_eq!(published.outbox_sent, 2);
    assert_eq!(s.github.write_operations(), [W10, W10]);
    assert!(core.pull_request_outbox(id, 1).unwrap().is_empty());
    assert_eq!(
        conversation_reactions(&core, id, &comment),
        [heart(1, false), reaction(ThumbsUp, 1, true, false)]
    );
    assert_eq!(thread_reactions(&core, id, &thread), [heart(2, true)]);

    // With a review: once it's submitted.
    s.github.clear_log();
    core.queue_reaction(id, 1, &review, Heart, true).unwrap();
    let published = publish(&core, id, "Thanks for the notes.");
    assert!(published.review_id.is_some());
    assert_eq!(published.reactions, 1);
    assert_eq!(s.github.write_operations(), [W1, W4, W10]);
    assert_eq!(conversation_reactions(&core, id, &review), [heart(2, true)]);
}
