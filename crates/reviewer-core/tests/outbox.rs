//! The outbox (ticket 18), driven through the core service API against a real fixture repository
//! and the fake GitHub: queueing replies, resolve actions and top-level comments offline; sending
//! them with a published review in the exact order (W1, W2…, W3…, W4, then W7…, W8…); a publish
//! with nothing but outbox items; "Send now" (W6 then W7, W7, W8) and its offline refusal;
//! failures before and after the review is submitted; and the audit log. Nothing here reaches
//! the real GitHub.

mod support;

use std::time::Duration;

use reviewer_core::{
    Core, CoreError, DraftTarget, NewDraft, NewOutboxItem, OutboxEdit, OutboxItem, OutboxKind,
    PublishError, PublishProgress, PublishRequest, PublishedReview, RepositoryId, ReviewEvent,
    ThreadAction,
};
use reviewer_github::fake::NewThread;
use reviewer_github::{
    AddPrComment, AddReviewReply, AddReviewThread, Author, DiffSide, Error as GitHubError,
    OperationId, PrRef, ReplyNow, SetThreadResolved, StartReview, SubmitReview, ThreadAnchor,
    WriteRequest,
};
use reviewer_testkit::{numbered_lines, write};
use support::scenario::Scenario;

use OperationId::{R5, R7, R9, R10, W1, W2, W3, W4, W5, W6, W7, W8};

const APP: &str = "src/app.py";

/// The PR's `src/app.py`: line 20 becomes three lines (new 20–22).
fn app_after() -> String {
    let mut out = String::new();
    for n in 1..=40 {
        match n {
            20 => out.push_str("def fetch(conn):\n    retry(conn)\n    return conn.read()\n"),
            _ => out.push_str(&format!("line {n}\n")),
        }
    }
    out
}

/// A followed PR with two review threads written by others: CodeRabbit's (open) on line 21 and
/// bob's (resolved) on line 22.
struct Outbox {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
    pr_ref: PrRef,
    /// CodeRabbit's open thread.
    rabbit: String,
    /// Bob's resolved thread.
    bob: String,
}

impl Outbox {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base",
            vec![write(APP, numbered_lines("line", 1..=40))],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit("feature", "fetch", vec![write(APP, app_after())]);
        let pr = s.fx.open_pr("feature", "main");
        let pr_ref = s.publish_with(pr, |new| new.title("Fetch with retries").author("alice"));
        let rabbit = s
            .github
            .add_thread(
                &pr_ref,
                NewThread::line(APP, 21, "Consider a backoff.").by(Author::bot("coderabbitai")),
            )
            .thread_id;
        let bob = s
            .github
            .add_thread(
                &pr_ref,
                NewThread::line(APP, 22, "Why read here?").by("bob"),
            )
            .thread_id;
        s.github.resolve_thread_as(&bob, "bob", true);
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        // Tests look at what the outbox asks and sends, not at the setup.
        s.github.clear_log();
        Self {
            s,
            core,
            id,
            pr,
            pr_ref,
            rabbit,
            bob,
        }
    }

    fn queue(&self, item: NewOutboxItem) -> OutboxItem {
        self.core
            .queue_outbox_item(self.id, self.pr, &item)
            .expect("queue the item")
    }

    fn outbox(&self) -> Vec<OutboxItem> {
        self.core.pull_request_outbox(self.id, self.pr).unwrap()
    }

    fn draft(&self, line: u32, body: &str) {
        self.core
            .create_draft(
                self.id,
                self.pr,
                &NewDraft {
                    path: APP.into(),
                    target: DraftTarget::Lines {
                        side: DiffSide::Right,
                        start: line,
                        end: line,
                    },
                    body: body.into(),
                },
            )
            .expect("create the draft");
    }

    fn publish(&self, body: &str) -> Result<PublishedReview, PublishError> {
        self.core.publish_review(
            self.id,
            self.pr,
            &PublishRequest {
                body: body.into(),
                event: ReviewEvent::Comment,
            },
        )
    }

    fn writes(&self) -> Vec<OperationId> {
        self.s.github.write_operations()
    }

    /// Your reviews on GitHub (the seeded threads come with their authors' reviews).
    fn my_reviews(&self) -> usize {
        self.s
            .github
            .reviews_on(&self.pr_ref)
            .iter()
            .filter(|r| {
                r.author
                    .as_ref()
                    .is_some_and(|a| a.login == support::VIEWER)
            })
            .count()
    }

    fn thread(&self, id: &str) -> reviewer_github::ReviewThread {
        self.s.github.thread(id).expect("thread on GitHub")
    }
}

fn reply(thread: &str, body: &str, action: Option<ThreadAction>) -> NewOutboxItem {
    NewOutboxItem::Reply {
        thread_id: thread.into(),
        body: body.into(),
        action,
    }
}

fn resolve_action(thread: &str, action: ThreadAction) -> NewOutboxItem {
    NewOutboxItem::ResolveAction {
        thread_id: thread.into(),
        action,
    }
}

fn comment(body: &str) -> NewOutboxItem {
    NewOutboxItem::Comment { body: body.into() }
}

fn refused(message: &str) -> GitHubError {
    GitHubError::unprocessable(message)
}

fn retryable() -> GitHubError {
    GitHubError::Http {
        status: 502,
        message: "Bad Gateway".into(),
    }
}

fn lost() -> GitHubError {
    GitHubError::Timeout(Duration::from_secs(30))
}

use ThreadAction::{Resolve, Unresolve};

#[test]
fn items_queue_offline_and_can_be_edited_and_deleted() {
    let o = Outbox::new();
    o.s.set_offline(true);

    let first = o.queue(reply(&o.rabbit, "Good idea, will do.\n\n", Some(Resolve)));
    assert_eq!(first.kind, OutboxKind::Reply);
    assert_eq!(first.body.as_deref(), Some("Good idea, will do."));
    assert_eq!(first.action, Some(Resolve));
    // The thread it answers, as last synced, for showing it away from the diff.
    let thread = first.thread.as_ref().expect("thread context");
    assert_eq!(thread.origin.path, APP);
    assert_eq!(thread.origin.end_line, Some(21));
    assert_eq!(thread.author.as_deref(), Some("coderabbitai"));
    assert_eq!(thread.body, "Consider a backoff.");
    assert!(!thread.is_resolved);

    let unresolve = o.queue(resolve_action(&o.bob, Unresolve));
    // A second action on the same thread replaces the first.
    let again = o.queue(resolve_action(&o.bob, Resolve));
    assert_eq!(again.id, unresolve.id);
    assert_eq!(again.action, Some(Resolve));
    let note = o.queue(comment("Thanks for the quick turnaround!"));
    assert_eq!(note.thread, None);

    assert_eq!(
        o.outbox().iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![first.id, unresolve.id, note.id]
    );
    assert!(o.s.github.writes().is_empty() && o.s.github.reads().is_empty());

    // Editing a reply replaces its text and its action.
    let edited = o
        .core
        .update_outbox_item(
            first.id,
            &OutboxEdit {
                body: Some("Done, with a backoff.".into()),
                action: None,
            },
        )
        .unwrap();
    assert_eq!(edited.body.as_deref(), Some("Done, with a backoff."));
    assert_eq!(edited.action, None);
    let edited = o
        .core
        .update_outbox_item(
            note.id,
            &OutboxEdit {
                body: Some("Thanks!".into()),
                action: None,
            },
        )
        .unwrap();
    assert_eq!(edited.body.as_deref(), Some("Thanks!"));

    o.core.delete_outbox_item(unresolve.id).unwrap();
    o.core.delete_outbox_item(unresolve.id).unwrap();
    assert_eq!(o.outbox().len(), 2);
    let all = o.core.list_outbox().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].repository, "acme/widgets");
    assert_eq!(all[0].title, "Fetch with retries");
    assert_eq!(all[0].items.len(), 2);

    // What can't be queued.
    for (item, code) in [
        (reply(&o.rabbit, "  \n", None), "invalid_outbox_item"),
        (comment(""), "invalid_outbox_item"),
        (reply("PRRT_nope", "Hello?", None), "invalid_outbox_item"),
        (resolve_action("PRRT_nope", Resolve), "invalid_outbox_item"),
    ] {
        let error = o.core.queue_outbox_item(o.id, o.pr, &item).unwrap_err();
        assert_eq!(error.code(), code, "{item:?}: {error}");
    }
    assert!(matches!(
        o.core.queue_outbox_item(o.id, 999, &comment("Hi")),
        Err(CoreError::NotFollowed { .. })
    ));

    // Unfollowing deletes them.
    o.core.unfollow_pull_request(o.id, o.pr).unwrap();
    assert!(o.core.list_outbox().unwrap().is_empty());
}

#[test]
fn queued_items_go_out_with_the_review_in_order() {
    let o = Outbox::new();
    o.draft(21, "Retry how often?");
    let answer = o.queue(reply(&o.rabbit, "Will add a backoff.", Some(Resolve)));
    let reopen = o.queue(resolve_action(&o.bob, Unresolve));
    let thanks = o.queue(comment("Thanks, almost there."));

    // The preview lists everything, in the order it is sent.
    let preview = o
        .core
        .publish_preview(
            o.id,
            o.pr,
            &PublishRequest {
                body: "A few notes.".into(),
                event: ReviewEvent::Comment,
            },
        )
        .unwrap();
    assert_eq!(preview.blocked, None);
    assert!(preview.starts_review);
    assert_eq!(preview.comments.len(), 1);
    assert_eq!(
        preview.replies.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![answer.id]
    );
    assert_eq!(
        preview
            .resolutions
            .iter()
            .map(|r| (r.item_id, r.thread_id.as_str(), r.action, r.follows_reply))
            .collect::<Vec<_>>(),
        vec![
            (answer.id, o.rabbit.as_str(), Resolve, true),
            (reopen.id, o.bob.as_str(), Unresolve, false),
        ]
    );
    assert_eq!(
        preview
            .top_level_comments
            .iter()
            .map(|i| i.id)
            .collect::<Vec<_>>(),
        vec![thanks.id]
    );
    assert!(o.s.github.writes().is_empty());

    let mut progress = Vec::new();
    let published = o
        .core
        .publish_review_with_progress(
            o.id,
            o.pr,
            &PublishRequest {
                body: "A few notes.".into(),
                event: ReviewEvent::Comment,
            },
            &mut |step| progress.push(step),
        )
        .expect("publish");

    // W1, W2, W3 (inside the review), W4, then W7 for each action and W8.
    let writes = o.s.github.writes();
    assert!(writes.iter().all(|w| w.succeeded()), "{writes:#?}");
    let review_id = writes[0].result.clone().unwrap();
    let head = o.core.followed_pull_request(o.id, o.pr).unwrap();
    let expected = vec![
        WriteRequest::StartReview(StartReview {
            pull_request_id: o.s.github.pull_request_id(&o.pr_ref),
            commit_oid: head.pinned_revision.head_oid.clone(),
        }),
        WriteRequest::AddReviewThread(AddReviewThread {
            review_id: review_id.clone(),
            path: APP.into(),
            body: "Retry how often?".into(),
            anchor: ThreadAnchor::Line {
                line: 21,
                side: DiffSide::Right,
                start: None,
            },
        }),
        WriteRequest::AddReviewReply(AddReviewReply {
            review_id: review_id.clone(),
            thread_id: o.rabbit.clone(),
            body: "Will add a backoff.".into(),
        }),
        WriteRequest::SubmitReview(SubmitReview {
            review_id: review_id.clone(),
            event: reviewer_github::ReviewEvent::Comment,
            body: "A few notes.".into(),
        }),
        WriteRequest::SetThreadResolved(SetThreadResolved {
            thread_id: o.rabbit.clone(),
            resolved: true,
        }),
        WriteRequest::SetThreadResolved(SetThreadResolved {
            thread_id: o.bob.clone(),
            resolved: false,
        }),
        WriteRequest::AddPrComment(AddPrComment {
            pull_request_id: o.s.github.pull_request_id(&o.pr_ref),
            body: "Thanks, almost there.".into(),
        }),
    ];
    assert_eq!(
        writes.iter().map(|w| w.request.clone()).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        progress,
        vec![
            PublishProgress::Checking,
            PublishProgress::Starting,
            PublishProgress::Posting { index: 1, total: 1 },
            PublishProgress::Replying { index: 1, total: 1 },
            PublishProgress::Submitting,
            PublishProgress::Resolving { index: 1, total: 2 },
            PublishProgress::Resolving { index: 2, total: 2 },
            PublishProgress::Commenting { index: 1, total: 1 },
        ]
    );

    assert_eq!(published.review_id, Some(review_id.clone()));
    assert_eq!(
        (
            published.threads,
            published.replies,
            published.resolutions,
            published.top_level_comments,
            published.outbox_sent,
        ),
        (1, 1, 2, 1, 3)
    );
    assert_eq!(published.partial, None);
    assert!(o.outbox().is_empty());

    // On GitHub: the reply is part of the submitted review, the threads changed state, the
    // comment is in the conversation.
    let rabbit = o.thread(&o.rabbit);
    let answer = rabbit.comments.last().unwrap();
    assert_eq!(answer.body, "Will add a backoff.");
    assert_eq!(answer.review_id.as_deref(), Some(review_id.as_str()));
    assert_eq!(answer.state, reviewer_github::CommentState::Submitted);
    assert!(rabbit.is_resolved);
    assert!(!o.thread(&o.bob).is_resolved);
    assert_eq!(
        o.s.github
            .conversation_on(&o.pr_ref)
            .iter()
            .map(|c| c.body.as_str())
            .collect::<Vec<_>>(),
        vec!["Thanks, almost there."]
    );
}

#[test]
fn queued_replies_alone_make_a_review() {
    let o = Outbox::new();
    o.queue(reply(&o.rabbit, "Agreed.", None));
    o.queue(reply(&o.bob, "Because the connection is pooled.", None));
    let published = o.publish("").expect("publish");
    assert_eq!(o.writes(), vec![W1, W3, W3, W4]);
    let review_id = published.review_id.expect("a review");
    for write in &o.s.github.writes()[1..3] {
        match &write.request {
            WriteRequest::AddReviewReply(input) => assert_eq!(input.review_id, review_id),
            other => panic!("expected a reply, got {other:?}"),
        }
    }
    assert_eq!(published.replies, 2);
    assert!(o.outbox().is_empty());
}

#[test]
fn resolve_actions_and_comments_alone_go_out_without_a_review() {
    let o = Outbox::new();
    o.queue(resolve_action(&o.rabbit, Resolve));
    o.queue(comment("Merging once CI is green."));

    let preview = o
        .core
        .publish_preview(
            o.id,
            o.pr,
            &PublishRequest {
                body: String::new(),
                event: ReviewEvent::Comment,
            },
        )
        .unwrap();
    assert_eq!(preview.blocked, None);
    assert!(!preview.starts_review);

    let published = o.publish("").expect("publish");
    assert_eq!(o.writes(), vec![W7, W8]);
    // No review, so no revision or pending-review checks beyond the one poll.
    assert_eq!(o.s.github.read_operations(), vec![R5]);
    assert_eq!(published.review_id, None);
    assert!(published.url.is_some());
    assert_eq!(
        (published.resolutions, published.top_level_comments),
        (1, 1)
    );
    assert_eq!(o.my_reviews(), 0);
    assert!(o.thread(&o.rabbit).is_resolved);
    assert!(o.outbox().is_empty());

    // Nothing at all is still refused, and Request changes needs a review.
    let error = o.publish("").unwrap_err();
    assert!(matches!(error, PublishError::EmptyReview), "{error:?}");
    o.queue(comment("One more thing."));
    let error = o
        .core
        .publish_review(
            o.id,
            o.pr,
            &PublishRequest {
                body: String::new(),
                event: ReviewEvent::RequestChanges,
            },
        )
        .unwrap_err();
    assert!(matches!(error, PublishError::EmptyReview), "{error:?}");
}

#[test]
fn a_failure_after_the_review_is_partial_and_keeps_the_items() {
    let o = Outbox::new();
    o.draft(21, "Retry how often?");
    let answer = o.queue(reply(&o.rabbit, "Will add a backoff.", Some(Resolve)));
    let thanks = o.queue(comment("Thanks!"));
    // GitHub refuses the resolve and the comment (refusals aren't retried).
    o.s.github
        .fail_next(W7, refused("Resource not accessible by integration"));
    o.s.github
        .fail_next(W8, refused("Resource not accessible by integration"));

    let published = o.publish("").expect("the review is posted");
    assert_eq!(o.writes(), vec![W1, W2, W3, W4, W7, W8]);
    assert!(published.review_id.is_some());
    assert_eq!(o.my_reviews(), 1);
    let partial = published.partial.expect("reported as partial");
    assert!(
        partial
            .starts_with("Your review is on GitHub, but resolving or unresolving 1 thread failed"),
        "{partial}"
    );
    assert!(partial.contains("posting 1 comment failed"), "{partial}");
    assert!(partial.contains("They stay in the outbox"), "{partial}");
    assert_eq!(
        (published.resolutions, published.top_level_comments),
        (0, 0)
    );
    assert_eq!(published.outbox_sent, 0);
    assert!(o.core.pull_request_drafts(o.id, o.pr).unwrap().is_empty());

    // The reply went with the review; only its resolve stays, next to the comment.
    let left = o.outbox();
    assert_eq!(
        left.iter()
            .map(|i| (i.id, i.kind, i.action, i.body.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (answer.id, OutboxKind::ResolveAction, Some(Resolve), None),
            (thanks.id, OutboxKind::Comment, None, Some("Thanks!")),
        ]
    );
    assert!(!o.thread(&o.rabbit).is_resolved);

    // Publishing again sends just those, without a review.
    o.s.github.clear_log();
    let again = o.publish("").expect("publish the rest");
    assert_eq!(o.writes(), vec![W7, W8]);
    assert_eq!(again.partial, None);
    assert!(o.outbox().is_empty());
    assert_eq!(
        o.thread(&o.rabbit)
            .comments
            .iter()
            .filter(|c| c.body == "Will add a backoff.")
            .count(),
        1
    );

    // Without a review, a publish where nothing went out is a failure, and the items stay.
    o.queue(comment("Ping."));
    o.s.github.fail_next(W8, refused("Locked"));
    o.s.github.clear_log();
    let error = o.publish("").unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    assert!(
        error.to_string().contains("posting 1 comment failed"),
        "{error}"
    );
    assert_eq!(o.outbox().len(), 1);
}

#[test]
fn a_failed_reply_rolls_the_review_back_and_keeps_everything() {
    let o = Outbox::new();
    o.draft(21, "Retry how often?");
    o.queue(reply(&o.rabbit, "Will add a backoff.", Some(Resolve)));
    o.queue(comment("Thanks!"));
    o.s.github.fail_nth_write(3, retryable());
    o.s.github.fail_nth_write(4, retryable());

    let error = o.publish("").unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    assert!(
        error.to_string().contains("posting reply 1 of 1 failed"),
        "{error}"
    );
    assert_eq!(o.writes(), vec![W1, W2, W3, W3, W5]);
    assert_eq!(o.s.github.pending_review_of(&o.pr_ref), None);
    assert_eq!(o.my_reviews(), 0);
    assert_eq!(o.core.pull_request_drafts(o.id, o.pr).unwrap().len(), 1);
    assert_eq!(o.outbox().len(), 2);
    assert_eq!(o.thread(&o.rabbit).comments.len(), 1);
}

#[test]
fn a_reply_whose_answer_was_lost_is_not_posted_twice() {
    // Inside a review: R10 finds it.
    let o = Outbox::new();
    o.queue(reply(&o.rabbit, "Agreed.", None));
    o.s.github.fail_nth_write_after_applying(2, lost());
    o.publish("").expect("publish");
    assert_eq!(o.writes(), vec![W1, W3, W4]);
    assert_eq!(o.s.github.read_operations(), vec![R5, R10, R10]);
    assert_eq!(o.thread(&o.rabbit).comments.len(), 2);

    // Sent now: R7 finds it.
    let o = Outbox::new();
    o.s.github.fail_nth_write_after_applying(1, lost());
    o.core
        .send_now(o.id, o.pr, &reply(&o.rabbit, "Agreed.", None))
        .expect("send now");
    assert_eq!(o.writes(), vec![W6]);
    assert_eq!(o.thread(&o.rabbit).comments.len(), 2);

    // A comment sent now: R9 finds it.
    let o = Outbox::new();
    o.s.github.fail_nth_write_after_applying(1, lost());
    o.core
        .send_now(o.id, o.pr, &comment("Thanks!"))
        .expect("send now");
    assert_eq!(o.writes(), vec![W8]);
    assert!(o.s.github.read_operations().contains(&R9));
    assert_eq!(o.s.github.conversation_on(&o.pr_ref).len(), 1);
}

#[test]
fn send_now_posts_the_reply_then_its_resolve_and_refreshes_the_thread() {
    let o = Outbox::new();
    let sent = o
        .core
        .send_now(
            o.id,
            o.pr,
            &reply(&o.rabbit, "Fixed in the next push.", Some(Resolve)),
        )
        .expect("send now");

    assert_eq!(
        o.s.github
            .writes()
            .into_iter()
            .map(|w| w.request)
            .collect::<Vec<_>>(),
        vec![
            WriteRequest::ReplyNow(ReplyNow {
                thread_id: o.rabbit.clone(),
                body: "Fixed in the next push.".into(),
            }),
            WriteRequest::SetThreadResolved(SetThreadResolved {
                thread_id: o.rabbit.clone(),
                resolved: true,
            }),
        ]
    );
    // One poll first, then the thread is fetched again.
    assert_eq!(o.s.github.read_operations(), vec![R5, R7]);
    assert!(sent.url.is_some());
    assert_eq!(sent.resolved, Some(true));
    assert_eq!(sent.partial, None);
    assert!(o.outbox().is_empty());

    // The refreshed thread shows the reply and its state without a sync.
    let threads = o.core.pull_request_threads(o.id, o.pr).unwrap();
    let rabbit = threads
        .placed
        .iter()
        .chain(&threads.outdated)
        .find(|t| t.id == o.rabbit)
        .unwrap();
    assert!(rabbit.is_resolved);
    assert_eq!(
        rabbit.comments.last().unwrap().body,
        "Fixed in the next push."
    );
}

#[test]
fn send_now_of_a_queued_item_takes_it_out_of_the_outbox() {
    let o = Outbox::new();
    let queued = o.queue(reply(&o.bob, "Pooled connections.", Some(Unresolve)));
    let keep = o.queue(comment("Later."));
    let sent = o.core.send_outbox_item_now(queued.id).expect("send now");
    assert_eq!(o.writes(), vec![W6, W7]);
    assert_eq!(sent.resolved, Some(false));
    assert!(!o.thread(&o.bob).is_resolved);
    assert_eq!(
        o.outbox().iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![keep.id]
    );
    // Sent already: it's gone.
    assert!(matches!(
        o.core.send_outbox_item_now(queued.id),
        Err(CoreError::OutboxItemNotFound { .. })
    ));
}

#[test]
fn a_reply_sent_now_whose_resolve_fails_leaves_the_resolve_queued() {
    let o = Outbox::new();
    o.s.github
        .fail_next(W7, refused("Resource not accessible by integration"));
    let sent = o
        .core
        .send_now(o.id, o.pr, &reply(&o.rabbit, "Done.", Some(Resolve)))
        .expect("the reply is posted");
    assert_eq!(o.writes(), vec![W6, W7]);
    assert!(sent.partial.as_deref().is_some_and(|p| {
        p.starts_with("Your reply is on GitHub, but resolving the thread failed")
    }));
    let queued = sent.queued.expect("the resolve is queued");
    assert_eq!(
        (queued.kind, queued.thread_id.as_deref(), queued.action),
        (
            OutboxKind::ResolveAction,
            Some(o.rabbit.as_str()),
            Some(Resolve)
        )
    );
    assert_eq!(o.outbox(), vec![queued]);

    // The same from a queued reply: the item keeps only its action.
    let o = Outbox::new();
    let item = o.queue(reply(&o.rabbit, "Done.", Some(Resolve)));
    o.s.github
        .fail_next(W7, refused("Resource not accessible by integration"));
    let sent = o.core.send_outbox_item_now(item.id).unwrap();
    let left = sent.queued.expect("the resolve stays");
    assert_eq!(
        (left.id, left.kind, left.body),
        (item.id, OutboxKind::ResolveAction, None)
    );
    assert_eq!(o.outbox().len(), 1);
}

#[test]
fn a_standalone_resolve_is_queued_or_applied_at_once() {
    let o = Outbox::new();
    // Queued: it waits for the publish.
    o.queue(resolve_action(&o.rabbit, Resolve));
    assert!(o.writes().is_empty());
    assert!(!o.thread(&o.rabbit).is_resolved);

    // At once (⌥-click): W7 only.
    let sent = o
        .core
        .send_now(o.id, o.pr, &resolve_action(&o.bob, Unresolve))
        .expect("unresolve now");
    assert_eq!(o.writes(), vec![W7]);
    assert_eq!(sent.resolved, Some(false));
    assert_eq!(sent.url, None);
    assert!(!o.thread(&o.bob).is_resolved);
    // The cached thread follows.
    let threads = o.core.pull_request_threads(o.id, o.pr).unwrap();
    assert!(
        threads
            .placed
            .iter()
            .chain(&threads.outdated)
            .any(|t| t.id == o.bob && !t.is_resolved)
    );
    // The queued one is still there.
    assert_eq!(o.outbox().len(), 1);
}

#[test]
fn top_level_comments_are_queued_or_sent_now() {
    let o = Outbox::new();
    let sent = o
        .core
        .send_now(o.id, o.pr, &comment("Ready for another look."))
        .expect("send now");
    assert_eq!(
        o.s.github
            .writes()
            .into_iter()
            .map(|w| w.request)
            .collect::<Vec<_>>(),
        vec![WriteRequest::AddPrComment(AddPrComment {
            pull_request_id: o.s.github.pull_request_id(&o.pr_ref),
            body: "Ready for another look.".into(),
        })]
    );
    assert!(sent.url.is_some());
    // The conversation is fetched again, so it shows at once.
    let conversation = o.core.conversation(o.id, o.pr).unwrap();
    assert!(
        conversation
            .items
            .iter()
            .any(|item| item.body == "Ready for another look."),
        "{conversation:#?}"
    );

    // Queued, it goes out with the next publish.
    o.queue(comment("Thanks!"));
    o.s.github.clear_log();
    o.publish("").unwrap();
    assert_eq!(o.writes(), vec![W8]);
    assert_eq!(o.s.github.conversation_on(&o.pr_ref).len(), 2);
}

#[test]
fn send_now_is_refused_offline_with_nothing_written() {
    let o = Outbox::new();
    let queued = o.queue(reply(&o.rabbit, "Agreed.", Some(Resolve)));
    o.s.set_offline(true);

    let error = o
        .core
        .send_now(o.id, o.pr, &reply(&o.rabbit, "Agreed.", None))
        .unwrap_err();
    assert!(matches!(error, CoreError::Offline { .. }), "{error:?}");
    assert_eq!(
        error.to_string(),
        "You're offline, so your reply can't be sent now. Queue it instead: it goes out with your next review."
    );
    let error = o.core.send_outbox_item_now(queued.id).unwrap_err();
    assert_eq!(
        error.to_string(),
        "You're offline, so your reply can't be sent now. It stays in the outbox and goes out with your next review."
    );
    assert!(o.s.github.writes().is_empty());
    assert!(o.core.audit_log(10).unwrap().is_empty());
    assert_eq!(o.outbox(), vec![queued.clone()]);

    // Back online, it goes.
    o.s.set_offline(false);
    o.core.send_outbox_item_now(queued.id).unwrap();
    assert_eq!(o.writes(), vec![W6, W7]);
}

#[test]
fn every_outbox_write_is_in_the_audit_log() {
    let o = Outbox::new();
    o.queue(reply(&o.rabbit, "Will add a backoff.", Some(Resolve)));
    o.queue(comment("Thanks!"));
    o.publish("").unwrap();
    o.core
        .send_now(o.id, o.pr, &reply(&o.bob, "Pooled.", Some(Unresolve)))
        .unwrap();

    let log = o.core.audit_log(100).unwrap();
    let ops: Vec<(&str, bool)> = log
        .iter()
        .rev()
        .map(|e| (e.operation.as_str(), e.succeeded))
        .collect();
    assert_eq!(
        ops,
        vec![
            ("W1", true),
            ("W3", true),
            ("W4", true),
            ("W7", true),
            ("W8", true),
            ("W6", true),
            ("W7", true),
        ]
    );
    for entry in &log {
        assert_eq!(
            entry.repository.as_deref(),
            Some("acme/widgets"),
            "{entry:?}"
        );
        assert_eq!(entry.number, Some(o.pr), "{entry:?}");
    }
    let summaries: Vec<&str> = log.iter().rev().map(|e| e.summary.as_str()).collect();
    assert_eq!(
        summaries[1],
        format!(
            "reply in the review on thread {}: Will add a backoff.",
            o.rabbit
        )
    );
    assert_eq!(summaries[3], format!("resolve thread {}", o.rabbit));
    assert_eq!(summaries[4], "PR comment: Thanks!");
    assert_eq!(
        summaries[5],
        format!("reply now on thread {}: Pooled.", o.bob)
    );
    assert_eq!(summaries[6], format!("unresolve thread {}", o.bob));
}
