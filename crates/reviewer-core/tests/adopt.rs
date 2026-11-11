//! Adopting a pending review started on github.com (ticket 19), driven through the core service
//! API against real fixture repositories and the fake GitHub: line, range and file comments
//! imported as drafts and replies as queued outbox replies, comments written on an older commit
//! re-anchored onto the pinned revision (orphans to triage), idempotent checks on sync, comments
//! added on the website later, the review deleted or submitted there, and publishing: the adopted
//! review deleted (W5) right before W1, a rollback after that keeping everything, and the audit
//! log. Nothing here reaches the real GitHub.

mod support;

use std::sync::Arc;

use reviewer_core::{
    Core, Draft, DraftKind, DraftTarget, NewDraft, OutboxItem, OutboxKind, PendingReviewCheck,
    PublishError, PublishFailure, PublishProgress, PublishRequest, PublishedReview, RepositoryId,
    ReviewEvent, TriageOutcome,
};
use reviewer_github::fake::{FakeGitHub, NewPullRequest, NewThread};
use reviewer_github::{
    AddReviewReply, DeleteReview, DiffSide, Error as GitHubError, GitHub, OperationId, PrRef,
    ReviewState, SubmitReview, WriteOutcome, WriteRequest,
};
use reviewer_testkit::{delete, write};
use support::review::sync_new_revision;
use support::scenario::Scenario;

use DiffSide::{Left, Right};
use OperationId::{R5, R10, W1, W2, W3, W4, W5};

const APP: &str = "src/app.py";
const NOTES: &str = "docs/notes.md";
/// Added by the PR's first commit, deleted by its second.
const EXTRA: &str = "src/extra.py";

const FETCH: [&str; 3] = [
    "def fetch(conn):",
    "    retry(conn)",
    "    return conn.read()",
];

/// `line N` for 1..=40, with some lines replaced by several (or none).
fn app(replace: &[(u32, &[&str])]) -> String {
    let mut out = String::new();
    for n in 1..=40 {
        match replace.iter().find(|(at, _)| *at == n) {
            Some((_, lines)) => lines.iter().for_each(|line| {
                out.push_str(line);
                out.push('\n');
            }),
            None => out.push_str(&format!("line {n}\n")),
        }
    }
    out
}

/// The PR's `src/app.py`: line 20 becomes [`FETCH`] (new 20–22), old lines 30–31 go. Display
/// hunks: old 17–23 / new 17–25 and old 27–34 / new 29–34.
fn pr_app() -> String {
    app(&[(20, &FETCH), (30, &[]), (31, &[])])
}

/// The first commit of the PR.
fn first_commit() -> Vec<reviewer_testkit::Change> {
    vec![
        write(APP, pr_app()),
        write(NOTES, "# Notes\n\nBetter notes.\n"),
        write(EXTRA, "def extra():\n    pass\n"),
    ]
}

/// The second commit: the notes change again and the extra file goes.
fn second_commit() -> Vec<reviewer_testkit::Change> {
    vec![
        write(NOTES, "# Notes\n\nEven better notes.\n"),
        delete(EXTRA),
    ]
}

/// A followed PR with alice's thread on it (cached when following), and your pending review on
/// github.com scripted on top.
struct Web {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
    pr_ref: PrRef,
    /// Alice's thread, which the pending review may reply to.
    alice: String,
}

impl Web {
    /// The PR as one commit ([`first_commit`]).
    fn new() -> Self {
        Self::build(false)
    }

    /// The PR as two commits: `first` is the first one's id; the PR is followed at the second.
    fn two_commits() -> (Self, String) {
        let web = Self::build(true);
        let first = web.s.fx.rev_parse("refs/heads/feature^");
        (web, first)
    }

    fn build(two_commits: bool) -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base files",
            vec![
                write(APP, app(&[])),
                write(NOTES, "# Notes\n\nSome notes.\n"),
            ],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit("feature", "fetch with retries", first_commit());
        if two_commits {
            s.fx.commit("feature", "tidy up", second_commit());
        }
        let pr = s.fx.open_pr("feature", "main");
        let pr_ref = s.publish_with(pr, |new: NewPullRequest| new.title("Fetch with retries"));
        let alice = s
            .github
            .add_thread(&pr_ref, NewThread::line(APP, 21, "Why retry?").by("alice"));
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        s.github.clear_log();
        Self {
            s,
            core,
            id,
            pr,
            pr_ref,
            alice: alice.thread_id,
        }
    }

    fn head(&self) -> String {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .pinned_revision
            .head_oid
    }

    fn pinned_number(&self) -> u32 {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .pinned_revision
            .number
    }

    /// You start a pending review on github.com at `commit`; returns its id.
    fn start_on_web(&self, commit: &str) -> String {
        self.s
            .github
            .start_pending_review_on_web(&self.pr_ref, commit, "")
    }

    /// You add a comment starting a thread to your pending review on github.com; returns the
    /// comment's id.
    fn comment_on_web(&self, review: &str, thread: NewThread) -> String {
        self.s
            .github
            .add_thread(&self.pr_ref, thread.in_review(review))
            .comment_id
    }

    /// You reply to alice's thread in your pending review on github.com.
    fn reply_on_web(&self, review: &str, body: &str) -> String {
        self.s.github.add_reply_in_review(review, &self.alice, body)
    }

    /// A pending review at the pinned head with a line, a suggestion on a range, a left-side
    /// range and a file comment, and a reply to alice's thread.
    fn review_of_every_kind(&self) -> String {
        let review = self.start_on_web(&self.head());
        self.comment_on_web(&review, NewThread::line(APP, 21, "Retry how often?"));
        self.comment_on_web(
            &review,
            NewThread::line(
                APP,
                22,
                "Shorter:\n\n```suggestion\ndef fetch(conn):\n    return retry(conn).read()\n```",
            )
            .from_line(20),
        );
        self.comment_on_web(
            &review,
            NewThread::line(APP, 31, "Why remove these?")
                .from_line(30)
                .left(),
        );
        self.comment_on_web(&review, NewThread::file(NOTES, "Notes need a heading."));
        self.reply_on_web(&review, "Three times, then give up.");
        review
    }

    /// Something you do on github.com through the API (deleting or submitting the review): not
    /// recorded in Reviewer's audit log, nor in the fake's log.
    fn on_the_web<T>(&self, act: impl FnOnce(&FakeGitHub) -> T) -> T {
        self.s
            .github
            .set_write_observer(Arc::new(|_: &WriteRequest, _: WriteOutcome<'_>| {}));
        let out = act(&self.s.github);
        self.s.github.set_write_observer(self.core.audit_observer());
        self.s.github.clear_log();
        out
    }

    fn check(&self) -> PendingReviewCheck {
        self.core
            .check_pending_review(self.id, self.pr)
            .expect("check for the pending review")
    }

    fn drafts(&self) -> Vec<Draft> {
        self.core.pull_request_drafts(self.id, self.pr).unwrap()
    }

    fn draft(&self, body_start: &str) -> Draft {
        self.drafts()
            .into_iter()
            .find(|draft| draft.body.starts_with(body_start))
            .unwrap_or_else(|| panic!("no draft {body_start:?}: {:#?}", self.drafts()))
    }

    fn outbox(&self) -> Vec<OutboxItem> {
        self.core.pull_request_outbox(self.id, self.pr).unwrap()
    }

    fn local_draft(&self, path: &str, target: DraftTarget, body: &str) -> Draft {
        self.core
            .create_draft(
                self.id,
                self.pr,
                &NewDraft {
                    path: path.into(),
                    target,
                    body: body.into(),
                },
            )
            .expect("create the draft")
    }

    fn publish(&self) -> Result<PublishedReview, PublishError> {
        self.core
            .publish_review(self.id, self.pr, &comment("Looks good overall."))
    }

    fn writes(&self) -> Vec<OperationId> {
        self.s.github.write_operations()
    }
}

fn comment(body: &str) -> PublishRequest {
    PublishRequest {
        body: body.into(),
        event: ReviewEvent::Comment,
    }
}

fn lines(side: DiffSide, start: u32, end: u32) -> DraftTarget {
    DraftTarget::Lines { side, start, end }
}

fn place(draft: &Draft) -> (Option<DiffSide>, Option<u32>, Option<u32>) {
    (draft.side, draft.start_line, draft.end_line)
}

fn at(side: DiffSide, start: u32, end: u32) -> (Option<DiffSide>, Option<u32>, Option<u32>) {
    (Some(side), Some(start), Some(end))
}

#[test]
fn line_range_and_file_comments_become_imported_drafts_and_replies_queued_replies() {
    let w = Web::new();
    let review = w.review_of_every_kind();

    let check = w.check();
    assert_eq!(
        (
            check.imported_drafts,
            check.imported_replies,
            check.needs_triage,
            check.released,
            check.removed
        ),
        (4, 1, 0, false, 0)
    );
    let adopted = check.adopted.expect("adopted");
    assert_eq!(adopted.review_id, review);
    assert_eq!(adopted.commit_oid.as_deref(), Some(w.head().as_str()));
    assert_eq!(
        (adopted.comments, adopted.drafts, adopted.replies),
        (5, 4, 1)
    );
    assert_eq!(
        w.core.adopted_review(w.id, w.pr).unwrap(),
        Some(adopted.clone())
    );
    // One read, nothing written.
    assert_eq!(w.s.github.read_operations(), vec![R10]);
    assert!(w.writes().is_empty());

    // Every comment starting a thread is a draft on the pinned revision, where it was written.
    let pinned = w.pinned_number();
    let drafts = w.drafts();
    assert_eq!(drafts.len(), 4);
    for draft in &drafts {
        assert!(draft.imported, "{draft:#?}");
        assert!(!draft.needs_triage && !draft.general, "{draft:#?}");
        assert_eq!(draft.revision, pinned);
        assert_eq!(draft.head_oid, w.head());
    }
    let line = w.draft("Retry how often?");
    assert_eq!(
        (line.kind, place(&line)),
        (DraftKind::Line, at(Right, 21, 21))
    );
    assert_eq!(line.quote, vec!["    retry(conn)"]);
    assert!(!line.outside_diff);
    let suggestion = w.draft("Shorter:");
    assert_eq!(
        (suggestion.kind, place(&suggestion)),
        (DraftKind::Suggestion, at(Right, 20, 22))
    );
    assert_eq!(suggestion.quote, FETCH);
    let removed = w.draft("Why remove these?");
    assert_eq!(
        (removed.kind, place(&removed)),
        (DraftKind::Range, at(Left, 30, 31))
    );
    assert_eq!(removed.quote, vec!["line 30", "line 31"]);
    let file = w.draft("Notes need a heading.");
    assert_eq!((file.kind, file.path.as_str()), (DraftKind::File, NOTES));

    // The reply to alice's thread is queued in the outbox, to go out inside the new review.
    let outbox = w.outbox();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].kind, OutboxKind::Reply);
    assert_eq!(outbox[0].thread_id.as_deref(), Some(w.alice.as_str()));
    assert_eq!(
        outbox[0].body.as_deref(),
        Some("Three times, then give up.")
    );
    assert_eq!(outbox[0].action, None);

    // The preview says the pending review is replaced.
    let preview = w.core.publish_preview(w.id, w.pr, &comment("")).unwrap();
    assert_eq!(preview.adopted_review, Some(adopted));
    assert_eq!(preview.comments.len(), 4);
    assert_eq!(preview.replies.len(), 1);
    assert_eq!(preview.blocked, None);
}

#[test]
fn checking_again_never_duplicates_and_never_brings_back_what_you_deleted() {
    let w = Web::new();
    w.review_of_every_kind();
    w.check();
    let drafts = w.drafts();
    let outbox = w.outbox();

    // Again, directly and through a sync of the changed PR.
    let again = w.check();
    assert_eq!((again.imported_drafts, again.imported_replies), (0, 0));
    w.s.github.set_body(&w.pr_ref, "Now with a description.");
    let report = w.core.sync_followed_pull_requests().unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(report.updated.iter().any(|synced| synced.number == w.pr));
    assert!(w.s.github.read_operations().contains(&R10));
    assert_eq!(w.drafts(), drafts);
    assert_eq!(w.outbox(), outbox);

    // A draft and the reply deleted here stay deleted.
    w.core.delete_draft(w.draft("Retry how often?").id).unwrap();
    w.core.delete_outbox_item(outbox[0].id).unwrap();
    let after = w.check();
    assert_eq!((after.imported_drafts, after.imported_replies), (0, 0));
    assert_eq!(w.drafts().len(), 3);
    assert!(w.outbox().is_empty());
    let adopted = after.adopted.unwrap();
    // The review still holds five comments on GitHub; three drafts came from it.
    assert_eq!(
        (adopted.comments, adopted.drafts, adopted.replies),
        (5, 3, 0)
    );
}

#[test]
fn comments_added_on_the_website_later_are_imported_by_the_next_sync() {
    let w = Web::new();
    let review = w.start_on_web(&w.head());
    w.comment_on_web(&review, NewThread::line(APP, 21, "Retry how often?"));
    assert_eq!(w.check().imported_drafts, 1);

    // More comments, then a sync (the PR changed).
    w.comment_on_web(&review, NewThread::file(NOTES, "Notes need a heading."));
    w.reply_on_web(&review, "Three times, then give up.");
    let report = w.core.sync_followed_pull_requests().unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);

    let drafts = w.drafts();
    assert_eq!(drafts.len(), 2);
    assert!(drafts.iter().all(|draft| draft.imported));
    assert_eq!(w.outbox().len(), 1);
    let adopted = w.core.adopted_review(w.id, w.pr).unwrap().unwrap();
    assert_eq!(
        (adopted.comments, adopted.drafts, adopted.replies),
        (3, 2, 1)
    );
}

#[test]
fn comments_written_on_an_older_commit_are_re_anchored_and_orphans_go_to_triage() {
    // The commit isn't a recorded revision (an earlier commit of the PR), or it is one (the
    // review moved on since).
    for recorded in [false, true] {
        let (w, first) = if recorded {
            let w = Web::new();
            let first = w.head();
            w.s.fx.commit("feature", "tidy up", second_commit());
            w.s.github.push(&w.pr_ref, &w.s.fx.pr_head(w.pr));
            let revision = sync_new_revision(&w.core, w.pr);
            w.core.move_to_revision(w.id, w.pr, revision).unwrap();
            (w, first)
        } else {
            Web::two_commits()
        };
        assert_ne!(w.head(), first);

        let review = w.start_on_web(&first);
        w.comment_on_web(&review, NewThread::line(APP, 21, "Retry how often?"));
        w.comment_on_web(
            &review,
            NewThread::line(APP, 22, "Could this be shorter?").from_line(20),
        );
        w.comment_on_web(&review, NewThread::file(NOTES, "Notes need a heading."));
        // The second commit deletes this file.
        w.comment_on_web(&review, NewThread::line(EXTRA, 1, "Is this used?"));

        let check = w.check();
        assert_eq!(
            (check.imported_drafts, check.needs_triage),
            (4, 1),
            "recorded: {recorded}"
        );

        // Carried over onto the pinned revision, where nothing moved.
        let pinned = w.pinned_number();
        for body in [
            "Retry how often?",
            "Could this be shorter?",
            "Notes need a heading.",
        ] {
            let draft = w.draft(body);
            assert!(!draft.needs_triage, "{draft:#?}");
            assert_eq!(draft.revision, pinned);
            assert_eq!(draft.head_oid, w.head());
            assert!(draft.imported);
        }
        assert_eq!(place(&w.draft("Retry how often?")), at(Right, 21, 21));
        assert_eq!(place(&w.draft("Could this be shorter?")), at(Right, 20, 22));

        // The orphan waits for triage, where it was written.
        let orphan = w.draft("Is this used?");
        assert!(orphan.needs_triage && orphan.imported);
        assert_eq!(orphan.head_oid, first);
        let triage = w.core.draft_triage(w.id, w.pr).unwrap();
        assert_eq!(triage.drafts.len(), 1);
        assert_eq!(triage.drafts[0].draft.id, orphan.id);
        assert!(matches!(triage.drafts[0].outcome, TriageOutcome::Orphaned));
        let old = triage.drafts[0].old_code.as_ref().expect("its old code");
        assert!(
            old.lines
                .iter()
                .any(|l| l.commented && l.text == "def extra():")
        );

        // Publishing waits for it.
        let preview = w.core.publish_preview(w.id, w.pr, &comment("")).unwrap();
        assert_eq!(
            preview.blocked.map(|blocked| blocked.code).as_deref(),
            Some("drafts_need_triage")
        );
    }
}

#[test]
fn a_comment_on_a_commit_not_yet_fetched_is_fetched_and_re_anchored() {
    let (w, _) = Web::two_commits();
    // A push the app hasn't synced yet: three lines on top of the file.
    let pushed = w.s.fx.push_to_pr(
        w.pr,
        "imports",
        vec![write(
            APP,
            format!("import a\nimport b\nimport c\n{}", pr_app()),
        )],
    );
    let review = w.start_on_web(&pushed);
    w.comment_on_web(&review, NewThread::line(APP, 24, "Retry how often?"));

    let check = w.check();
    assert_eq!((check.imported_drafts, check.needs_triage), (1, 0));
    let draft = w.draft("Retry how often?");
    // Written three lines lower on the pushed commit; at its place on the pinned revision.
    assert_eq!(place(&draft), at(Right, 21, 21));
    assert_eq!(draft.quote, vec!["    retry(conn)"]);
    assert_eq!(draft.revision, w.pinned_number());
}

#[test]
fn a_review_deleted_on_the_website_leaves_ordinary_drafts_and_replies() {
    let w = Web::new();
    let review = w.review_of_every_kind();
    w.check();
    w.on_the_web(|gh| {
        gh.delete_review(&DeleteReview {
            review_id: review.clone(),
        })
        .unwrap()
    });

    let check = w.check();
    assert!(check.released);
    assert_eq!((check.removed, check.imported_drafts), (0, 0));
    assert_eq!(check.adopted, None);
    assert_eq!(w.core.adopted_review(w.id, w.pr).unwrap(), None);
    let drafts = w.drafts();
    assert_eq!(drafts.len(), 4);
    assert!(drafts.iter().all(|draft| !draft.imported));
    assert_eq!(w.outbox().len(), 1);

    // They publish like any drafts and replies: nothing to replace.
    w.publish().expect("publish");
    assert_eq!(w.writes(), vec![W1, W2, W2, W2, W2, W3, W4]);
}

#[test]
fn a_review_submitted_on_the_website_drops_the_copies_you_didnt_edit() {
    let w = Web::new();
    let review = w.review_of_every_kind();
    w.check();
    let edited = w.draft("Retry how often?");
    w.core
        .update_draft(edited.id, "Retry how often, really?")
        .unwrap();
    w.on_the_web(|gh| {
        gh.submit_review(&SubmitReview {
            review_id: review.clone(),
            event: reviewer_github::ReviewEvent::Comment,
            body: String::new(),
        })
        .unwrap()
    });

    let check = w.check();
    assert!(check.released);
    // Three untouched drafts and the reply are on GitHub now.
    assert_eq!(check.removed, 4);
    let drafts = w.drafts();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].id, edited.id);
    assert!(!drafts[0].imported);
    assert!(w.outbox().is_empty());
}

#[test]
fn publishing_deletes_the_adopted_review_before_starting_its_own() {
    let w = Web::new();
    let review = w.review_of_every_kind();
    w.check();
    w.local_draft(APP, lines(Right, 22, 22), "Read all of it?");
    w.s.github.clear_log();

    let mut progress = Vec::new();
    let published = w
        .core
        .publish_review_with_progress(w.id, w.pr, &comment("Looks good overall."), &mut |step| {
            progress.push(step)
        })
        .expect("publish");

    // R5, R10, then W5 on the adopted review, W1, a thread per draft (imported ones too), the
    // imported reply inside the review, and W4.
    assert_eq!(w.s.github.read_operations(), vec![R5, R10]);
    assert_eq!(w.writes(), vec![W5, W1, W2, W2, W2, W2, W2, W3, W4]);
    let writes = w.s.github.writes();
    assert!(writes.iter().all(|write| write.succeeded()), "{writes:#?}");
    match &writes[0].request {
        WriteRequest::DeleteReview(DeleteReview { review_id }) => assert_eq!(review_id, &review),
        other => panic!("expected the adopted review to be deleted first, got {other:?}"),
    }
    let new_review = writes[1].result.clone().unwrap();
    assert_ne!(new_review, review);
    let bodies: Vec<String> = writes
        .iter()
        .filter_map(|write| match &write.request {
            WriteRequest::AddReviewThread(thread) => Some(thread.body.clone()),
            _ => None,
        })
        .collect();
    for body in [
        "Retry how often?",
        "Why remove these?",
        "Notes need a heading.",
        "Read all of it?",
    ] {
        assert!(
            bodies.iter().any(|sent| sent == body),
            "{body}: {bodies:#?}"
        );
    }
    assert!(bodies.iter().any(|sent| sent.starts_with("Shorter:")));
    match &writes[7].request {
        WriteRequest::AddReviewReply(AddReviewReply {
            review_id,
            thread_id,
            body,
        }) => {
            assert_eq!(review_id, &new_review);
            assert_eq!(thread_id, &w.alice);
            assert_eq!(body, "Three times, then give up.");
        }
        other => panic!("expected the imported reply, got {other:?}"),
    }
    assert_eq!(
        progress[..3],
        [
            PublishProgress::Checking,
            PublishProgress::Replacing,
            PublishProgress::Starting
        ]
    );

    // One review on GitHub holds everything; nothing is left here.
    assert_eq!(w.s.github.pending_review_of(&w.pr_ref), None);
    let reviews: Vec<_> =
        w.s.github
            .reviews_on(&w.pr_ref)
            .into_iter()
            .filter(|r| r.author.as_ref().is_some_and(|a| a.login != "alice"))
            .collect();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].state, ReviewState::Commented);
    assert_eq!(published.review_id, Some(new_review.clone()));
    assert_eq!((published.threads, published.replies), (5, 1));
    assert!(w.drafts().is_empty());
    assert!(w.outbox().is_empty());
    assert_eq!(w.core.adopted_review(w.id, w.pr).unwrap(), None);

    // The audit log has every write, the deletion of the adopted review first, all on the PR.
    let log = w.core.audit_log(20).unwrap();
    let ops: Vec<&str> = log.iter().rev().map(|e| e.operation.as_str()).collect();
    assert_eq!(
        ops,
        vec!["W5", "W1", "W2", "W2", "W2", "W2", "W2", "W3", "W4"]
    );
    let deleted = log.last().unwrap();
    assert_eq!(deleted.summary, format!("delete pending review {review}"));
    assert_eq!(deleted.result, review);
    assert!(deleted.succeeded);
    for entry in &log {
        assert_eq!(entry.repository.as_deref(), Some("acme/widgets"));
        assert_eq!(entry.number, Some(w.pr));
    }
}

#[test]
fn a_rollback_after_replacing_keeps_everything_imported() {
    let w = Web::new();
    w.review_of_every_kind();
    w.check();
    w.s.github.clear_log();
    // W5 (the adopted review) and W1 go through; the first thread is refused.
    w.s.github.fail_nth_write(
        3,
        GitHubError::unprocessable("line must be part of the diff"),
    );

    let error = w.publish().unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    let failure = PublishFailure::from(&error);
    assert!(
        failure.message.contains(
            "Your pending review from github.com was already deleted to make way for this one. Its 5 comments are still here as drafts and queued replies, so nothing is lost."
        ),
        "{}",
        failure.message
    );
    assert_eq!(w.writes(), vec![W5, W1, W2, W5]);
    assert_eq!(w.s.github.pending_review_of(&w.pr_ref), None);

    // Everything imported is here, as ordinary drafts and replies.
    let drafts = w.drafts();
    assert_eq!(drafts.len(), 4);
    assert!(drafts.iter().all(|draft| !draft.imported));
    assert_eq!(w.outbox().len(), 1);
    assert_eq!(w.core.adopted_review(w.id, w.pr).unwrap(), None);

    // Publishing again needs nothing replaced.
    w.s.github.clear_log();
    w.publish().expect("publish again");
    assert_eq!(w.writes(), vec![W1, W2, W2, W2, W2, W3, W4]);
    assert!(w.drafts().is_empty());
}

#[test]
fn comments_added_on_the_website_since_the_last_check_stop_the_publish_once() {
    let w = Web::new();
    let review = w.start_on_web(&w.head());
    w.comment_on_web(&review, NewThread::line(APP, 21, "Retry how often?"));
    w.check();
    w.comment_on_web(&review, NewThread::file(NOTES, "Notes need a heading."));
    w.s.github.clear_log();

    let error = w.publish().unwrap_err();
    let failure = PublishFailure::from(&error);
    assert_eq!(failure.code, "pending_review_changed");
    assert_eq!(
        failure.message,
        format!(
            "Your pending review on #{} on github.com had 1 new comment, imported now. Nothing was sent: look your review over again, then publish.",
            w.pr
        )
    );
    assert!(w.writes().is_empty());
    assert_eq!(w.drafts().len(), 2);

    w.publish().expect("publish once looked at");
    assert_eq!(w.writes(), vec![W5, W1, W2, W2, W4]);
}

#[test]
fn a_leftover_of_a_failed_publish_is_never_adopted() {
    let w = Web::new();
    w.local_draft(APP, lines(Right, 21, 21), "Retry how often?");
    w.s.github.fail_nth_write(
        2,
        GitHubError::unprocessable("line must be part of the diff"),
    );
    w.s.github.fail_always(
        OperationId::W5,
        GitHubError::unprocessable("Could not delete the review"),
    );
    assert!(w.publish().is_err());
    assert!(w.s.github.pending_review_of(&w.pr_ref).is_some());

    let check = w.check();
    assert_eq!(check.adopted, None);
    assert_eq!((check.imported_drafts, check.imported_replies), (0, 0));
    assert_eq!(w.drafts().len(), 1);
    assert!(!w.drafts()[0].imported);
}
