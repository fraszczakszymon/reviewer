//! Publishing a review (ticket 17), driven through the core service API against real fixture
//! repositories and the fake GitHub: the exact writes for every kind of draft, the preview
//! matching them, the refusals made before anything is written (revision moved, drafts waiting
//! for triage after a move, own PR, nothing to send, offline), a pending review from elsewhere
//! replaced, a failure at each step with its retry and rollback, and the audit log. Nothing here
//! reaches the real GitHub.

mod support;

use std::time::Duration;

use reviewer_core::{
    Core, Draft, DraftTarget, NewDraft, PreviewPlacement, PublishError, PublishFailure,
    PublishPreview, PublishProgress, PublishRequest, PublishedReview, RepositoryId, ReviewEvent,
    RevisionInfo, TriageAction,
};
use reviewer_github::fake::NewPullRequest;
use reviewer_github::{
    AddReviewThread, DeleteReview, DiffSide, Error as GitHubError, LineStart, OperationId, PrRef,
    ReviewState, StartReview, SubmitReview, ThreadAnchor, ThreadSubject, WriteRequest,
};
use reviewer_testkit::{numbered_lines, write};
use support::review::sync_new_revision;
use support::scenario::Scenario;

use DiffSide::{Left, Right};
use OperationId::{R1, R5, R10, W1, W2, W4, W5};

const APP: &str = "src/app.py";
const NOTES: &str = "docs/notes.md";
/// A file the PR doesn't change.
const OTHER: &str = "src/other.py";

/// `src/app.py` before the PR: 40 numbered lines.
fn app_before() -> String {
    numbered_lines("line", 1..=40)
}

/// The PR's `src/app.py`: line 20 becomes three lines (new 20–22) and old lines 30–31 go. Two
/// display hunks: old 17–23 / new 17–25, and old 27–34 / new 29–34.
fn app_after() -> String {
    let mut out = String::new();
    for n in 1..=40 {
        match n {
            20 => out.push_str("def fetch(conn):\n    retry(conn)\n    return conn.read()\n"),
            30 | 31 => {}
            _ => out.push_str(&format!("line {n}\n")),
        }
    }
    out
}

/// A followed PR changing `src/app.py` and `docs/notes.md`, on a fixture whose `main` also has
/// `src/other.py`.
struct Review {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
    pr_ref: PrRef,
}

impl Review {
    fn new() -> Self {
        Self::with(|pr| pr)
    }

    fn with(customize: impl FnOnce(NewPullRequest) -> NewPullRequest) -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base files",
            vec![
                write(APP, app_before()),
                write(NOTES, "# Notes\n\nSome notes.\n"),
                write(OTHER, numbered_lines("other", 1..=10)),
            ],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit(
            "feature",
            "fetch with retries",
            vec![
                write(APP, app_after()),
                write(NOTES, "# Notes\n\nBetter notes.\n"),
            ],
        );
        let pr = s.fx.open_pr("feature", "main");
        let pr_ref = s.publish_with(pr, |new| customize(new.title("Fetch with retries")));
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        // Tests look at what publishing asks and sends, not at the setup.
        s.github.clear_log();
        Self {
            s,
            core,
            id,
            pr,
            pr_ref,
        }
    }

    fn draft(&self, path: &str, target: DraftTarget, body: &str) -> Draft {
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

    /// One draft of every kind, in the order they're sent.
    fn every_kind(&self) {
        self.draft(NOTES, DraftTarget::File, "Notes need a heading.");
        self.draft(APP, lines(Left, 2, 3), "Unrelated, but…");
        self.draft(APP, line(Right, 21), "Retry how often?");
        self.draft(
            APP,
            lines(Right, 20, 22),
            "Shorter:\n\n```suggestion\ndef fetch(conn):\n    return retry(conn).read()\n```",
        );
        self.draft(APP, lines(Left, 30, 31), "Why remove these?");
        self.draft(APP, line(Right, 37), "This should move too.");
        self.draft(OTHER, line(Right, 5), "This helper is unused now.");
    }

    /// A couple of drafts, for the failure tests: three threads.
    fn three_threads(&self) {
        self.draft(NOTES, DraftTarget::File, "Notes need a heading.");
        self.draft(APP, line(Right, 21), "Retry how often?");
        self.draft(APP, line(Right, 37), "This should move too.");
    }

    fn drafts(&self) -> Vec<Draft> {
        self.core.pull_request_drafts(self.id, self.pr).unwrap()
    }

    fn pinned(&self) -> RevisionInfo {
        self.core
            .followed_pull_request(self.id, self.pr)
            .unwrap()
            .pinned_revision
    }

    fn preview(&self, event: ReviewEvent, body: &str) -> PublishPreview {
        self.core
            .publish_preview(self.id, self.pr, &request(event, body))
            .expect("preview")
    }

    fn publish(&self, event: ReviewEvent, body: &str) -> Result<PublishedReview, PublishError> {
        self.core
            .publish_review(self.id, self.pr, &request(event, body))
    }

    fn comment(&self) -> Result<PublishedReview, PublishError> {
        self.publish(ReviewEvent::Comment, "Looks good overall.")
    }

    /// The writes since the fake was created (or last cleared), by operation.
    fn writes(&self) -> Vec<OperationId> {
        self.s.github.write_operations()
    }

    /// Nothing of a review is on GitHub: no pending review, no threads, no review at all.
    fn assert_nothing_on_github(&self) {
        assert_eq!(self.s.github.pending_review_of(&self.pr_ref), None);
        assert!(self.s.github.threads_on(&self.pr_ref).is_empty());
        assert!(self.s.github.reviews_on(&self.pr_ref).is_empty());
    }
}

fn request(event: ReviewEvent, body: &str) -> PublishRequest {
    PublishRequest {
        body: body.into(),
        event,
    }
}

fn lines(side: DiffSide, start: u32, end: u32) -> DraftTarget {
    DraftTarget::Lines { side, start, end }
}

fn line(side: DiffSide, line: u32) -> DraftTarget {
    lines(side, line, line)
}

fn line_anchor(side: DiffSide, start: u32, end: u32) -> ThreadAnchor {
    ThreadAnchor::Line {
        line: end,
        side,
        start: (start < end).then_some(LineStart { line: start, side }),
    }
}

fn retryable() -> GitHubError {
    GitHubError::Http {
        status: 502,
        message: "Bad Gateway".into(),
    }
}

fn refused(message: &str) -> GitHubError {
    GitHubError::unprocessable(message)
}

fn lost() -> GitHubError {
    GitHubError::Timeout(Duration::from_secs(30))
}

#[test]
fn a_review_with_every_kind_of_draft_sends_exactly_what_the_preview_shows() {
    let r = Review::new();
    r.every_kind();
    let pinned = r.pinned();
    let (head, merge_base) = (&pinned.head_oid, &pinned.merge_base_oid);
    let blob =
        |commit: &str, path: &str| format!("https://github.com/acme/widgets/blob/{commit}/{path}");

    let preview = r.preview(ReviewEvent::Comment, "Looks good overall.");
    assert_eq!(preview.blocked, None);
    assert!(!preview.own_pull_request);
    assert_eq!(&preview.commit_oid, head);
    assert!(r.s.github.writes().is_empty() && r.s.github.reads().is_empty());

    let mut progress = Vec::new();
    let published = r
        .core
        .publish_review_with_progress(
            r.id,
            r.pr,
            &request(ReviewEvent::Comment, "Looks good overall."),
            &mut |step| progress.push(step),
        )
        .expect("publish");

    // W1 at the pinned head, then one W2 per thread, then W4.
    let writes = r.s.github.writes();
    assert!(writes.iter().all(|w| w.succeeded()), "{writes:#?}");
    let review_id = writes[0].result.clone().unwrap();
    let thread = |path: &str, anchor: ThreadAnchor, body: String| {
        WriteRequest::AddReviewThread(AddReviewThread {
            review_id: review_id.clone(),
            path: path.into(),
            body,
            anchor,
        })
    };
    let summary = format!(
        "Looks good overall.\n\n---\n\n[`{OTHER}`, line 5]({}#L5)\n\n```\nother 5\n```\n\nThis helper is unused now.",
        blob(head, OTHER)
    );
    let expected = vec![
        WriteRequest::StartReview(StartReview {
            pull_request_id: r.s.github.pull_request_id(&r.pr_ref),
            commit_oid: head.clone(),
        }),
        // A file-level draft: a file thread, as written.
        thread(NOTES, ThreadAnchor::File, "Notes need a heading.".into()),
        // Old lines outside the diff: a file thread, linking to them at the merge base.
        thread(
            APP,
            ThreadAnchor::File,
            format!(
                "[`{APP}`, old lines 2–3]({}#L2-L3)\n\n```\nline 2\nline 3\n```\n\nUnrelated, but…",
                blob(merge_base, APP)
            ),
        ),
        // A line, a suggestion and a range inside the diff: line threads.
        thread(APP, line_anchor(Right, 21, 21), "Retry how often?".into()),
        thread(
            APP,
            line_anchor(Right, 20, 22),
            "Shorter:\n\n```suggestion\ndef fetch(conn):\n    return retry(conn).read()\n```"
                .into(),
        ),
        thread(APP, line_anchor(Left, 30, 31), "Why remove these?".into()),
        // A new line outside the diff: a file thread, linking to it at the pinned head.
        thread(
            APP,
            ThreadAnchor::File,
            format!(
                "[`{APP}`, line 37]({}#L37)\n\n```\nline 37\n```\n\nThis should move too.",
                blob(head, APP)
            ),
        ),
        // The file of the last draft isn't in the diff: it goes into the summary.
        WriteRequest::SubmitReview(SubmitReview {
            review_id: review_id.clone(),
            event: reviewer_github::ReviewEvent::Comment,
            body: summary.clone(),
        }),
    ];
    let sent: Vec<WriteRequest> = writes.iter().map(|w| w.request.clone()).collect();
    assert_eq!(sent, expected);

    // The preview listed exactly that.
    assert_eq!(preview.body, summary);
    let previewed: Vec<WriteRequest> = preview
        .comments
        .iter()
        .filter(|c| c.placement != PreviewPlacement::Summary)
        .map(|c| {
            let anchor = match c.placement {
                PreviewPlacement::Line => {
                    line_anchor(c.side.unwrap(), c.start_line.unwrap(), c.end_line.unwrap())
                }
                _ => ThreadAnchor::File,
            };
            thread(&c.path, anchor, c.body.clone())
        })
        .collect();
    assert_eq!(previewed, expected[1..expected.len() - 1]);
    let placements: Vec<(PreviewPlacement, bool)> = preview
        .comments
        .iter()
        .map(|c| (c.placement, c.outside_diff))
        .collect();
    use PreviewPlacement::{File, Line, Summary};
    assert_eq!(
        placements,
        vec![
            (File, false),
            (File, true),
            (Line, false),
            (Line, false),
            (Line, false),
            (File, true),
            // Lines of a file that isn't in the diff are outside it too.
            (Summary, true),
        ]
    );

    // Checked before writing: the head (R5) and that no pending review is in the way (R10).
    assert_eq!(r.s.github.read_operations(), vec![R5, R10]);
    assert_eq!(
        progress,
        vec![
            PublishProgress::Checking,
            PublishProgress::Starting,
            PublishProgress::Posting { index: 1, total: 6 },
            PublishProgress::Posting { index: 2, total: 6 },
            PublishProgress::Posting { index: 3, total: 6 },
            PublishProgress::Posting { index: 4, total: 6 },
            PublishProgress::Posting { index: 5, total: 6 },
            PublishProgress::Posting { index: 6, total: 6 },
            PublishProgress::Submitting,
        ]
    );

    // One submitted review with its threads; the drafts are gone.
    let reviews = r.s.github.reviews_on(&r.pr_ref);
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].state, ReviewState::Commented);
    assert_eq!(reviews[0].body, summary);
    assert_eq!(r.s.github.threads_on(&r.pr_ref).len(), 6);
    assert_eq!(r.s.github.pending_review_of(&r.pr_ref), None);
    assert_eq!(published.review_id, Some(review_id));
    assert_eq!(published.url, Some(reviews[0].url.clone()));
    assert_eq!(
        (
            published.threads,
            published.drafts_deleted,
            published.drafts_kept
        ),
        (6, 7, 0)
    );
    assert!(r.drafts().is_empty());
}

#[test]
fn every_write_is_in_the_audit_log() {
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write(2, retryable());
    r.comment().expect("publish after one retry");

    let log = r.core.audit_log(100).unwrap();
    let ops: Vec<(&str, bool)> = log
        .iter()
        .rev()
        .map(|e| (e.operation.as_str(), e.succeeded))
        .collect();
    assert_eq!(
        ops,
        vec![
            ("W1", true),
            ("W2", false),
            ("W2", true),
            ("W2", true),
            ("W2", true),
            ("W4", true),
        ]
    );
    for entry in &log {
        assert_eq!(entry.repository.as_deref(), Some("acme/widgets"));
        assert_eq!(entry.number, Some(r.pr));
        assert!(!entry.at.is_empty());
    }
    let oldest = log.last().unwrap();
    assert_eq!(
        oldest.summary,
        format!("start a pending review at {}", &r.pinned().head_oid[..7])
    );
    let review_id = &oldest.result;
    let failed = &log[log.len() - 2];
    assert_eq!(
        failed.summary,
        format!("file thread on {NOTES}: Notes need a heading.")
    );
    assert!(failed.result.contains("502"), "{failed:?}");
    assert_eq!(
        log[2].summary,
        format!("line thread on {APP}:21 RIGHT: Retry how often?")
    );
    assert_eq!(
        log[0].summary,
        format!("submit review {review_id} as Comment: Looks good overall.")
    );
    assert_eq!(&log[0].result, review_id);

    // Bodies are cut short.
    let r = Review::new();
    r.draft(APP, line(Right, 21), &"word ".repeat(40));
    r.comment().unwrap();
    let thread = &r.core.audit_log(10).unwrap()[1];
    assert_eq!(thread.operation, "W2");
    assert!(thread.summary.ends_with('…'), "{}", thread.summary);
    assert!(thread.summary.len() < 140, "{}", thread.summary);
}

#[test]
fn a_moved_head_is_refused_until_the_review_moves() {
    let r = Review::new();
    r.three_threads();
    let pinned = r.pinned();
    let pushed =
        r.s.fx
            .push_to_pr(r.pr, "more", vec![write("src/more.py", "more\n")]);
    r.s.github.push(&r.pr_ref, &pushed);

    let failure = match r.comment() {
        Err(error @ PublishError::RevisionMoved { .. }) => PublishFailure::from(&error),
        other => panic!("expected the head check to refuse, got {other:?}"),
    };
    assert_eq!(failure.code, "revision_moved");
    assert_eq!(
        failure.message,
        format!(
            "#{} moved to `{}` since you drafted. Move to it first. Sync to fetch it first.",
            r.pr,
            &pushed[..7]
        )
    );
    let moved = failure.moved_to.unwrap();
    assert!(moved.head_moved);
    assert_eq!(moved.head_oid, pushed);
    assert_eq!(moved.revision, None);
    // Only the poll ran; nothing was written and every draft is still here.
    assert_eq!(r.s.github.read_operations(), vec![R5]);
    assert!(r.writes().is_empty());
    assert_eq!(r.drafts().len(), 3);
    assert_eq!(r.pinned(), pinned);

    // Once a sync fetched it, the refusal names the revision to move to.
    let revision = sync_new_revision(&r.core, r.pr);
    match r.comment() {
        Err(PublishError::RevisionMoved { moved_to, .. }) => {
            assert_eq!(moved_to.revision, Some(revision));
            assert_eq!(moved_to.name, &pushed[..7]);
        }
        other => panic!("expected the head check to refuse, got {other:?}"),
    }
    assert!(r.writes().is_empty());

    // Moving re-anchors the drafts (ticket 16): the push didn't touch their lines, so all three
    // are carried over and publish on the new head, at the same lines.
    let report = r.core.move_to_revision(r.id, r.pr, revision).unwrap();
    assert_eq!((report.drafts.carried, report.drafts.needs_triage), (3, 0));
    let preview = r.preview(ReviewEvent::Comment, "");
    assert_eq!(preview.blocked, None);
    assert_eq!(preview.commit_oid, pushed);
    r.comment().expect("publish on the new revision");
    let writes = r.s.github.writes();
    assert!(
        matches!(&writes[0].request, WriteRequest::StartReview(s) if s.commit_oid == pushed),
        "{:?}",
        writes[0]
    );
    let threads: Vec<(&str, &ThreadAnchor)> = writes
        .iter()
        .filter_map(|write| match &write.request {
            WriteRequest::AddReviewThread(thread) => Some((thread.path.as_str(), &thread.anchor)),
            _ => None,
        })
        .collect();
    assert_eq!(threads.len(), 3);
    assert!(threads.contains(&(
        APP,
        &ThreadAnchor::Line {
            line: 21,
            side: Right,
            start: None
        }
    )));
    assert!(r.drafts().is_empty());
}

#[test]
fn after_a_move_drafts_that_need_triage_block_publishing_until_triaged() {
    let r = Review::new();
    r.three_threads();
    let written_on = r.pinned();
    // The author drops the lines the line draft is on; the other two drafts are untouched.
    let rewritten = app_after().replace(
        "def fetch(conn):\n    retry(conn)\n    return conn.read()\n",
        "line twenty\n",
    );
    let pushed = r.s.fx.amend_pr(r.pr, vec![write(APP, rewritten)]);
    r.s.github.push(&r.pr_ref, &pushed);
    let revision = sync_new_revision(&r.core, r.pr);
    let moved_to = match r.comment() {
        Err(PublishError::RevisionMoved { moved_to, .. }) => moved_to,
        other => panic!("expected the head check to refuse, got {other:?}"),
    };
    assert_eq!(moved_to.revision, Some(revision));

    // The dialog's "Move to …": re-anchoring carries two drafts and leaves one for triage.
    let report = r.core.move_to_revision(r.id, r.pr, revision).unwrap();
    assert_eq!(
        (
            report.drafts.carried,
            report.drafts.orphaned,
            report.drafts.needs_triage
        ),
        (2, 1, 1)
    );
    let preview = r.preview(ReviewEvent::Comment, "Looks good overall.");
    let blocked = preview.blocked.expect("blocked by triage");
    assert_eq!(blocked.code, "drafts_need_triage");
    match r.comment() {
        Err(error @ PublishError::DraftsNeedTriage { .. }) => assert_eq!(
            error.to_string(),
            format!(
                "1 draft needs triage: it couldn't be carried over to revision `{}` on its own. Confirm, move, dismiss or turn it into a PR comment first, then publish.",
                &pushed[..7]
            )
        ),
        other => panic!("expected drafts needing triage to be refused, got {other:?}"),
    }
    assert!(r.writes().is_empty());

    // Triage: the orphaned draft becomes a general PR comment.
    let triage = r.core.draft_triage(r.id, r.pr).unwrap();
    assert_eq!(triage.drafts.len(), 1);
    let orphan = &triage.drafts[0].draft;
    assert_eq!(orphan.body, "Retry how often?");
    r.core
        .resolve_draft(orphan.id, &TriageAction::ConvertToPrComment)
        .unwrap();

    // Now it publishes at the new head: two threads, and the PR comment in the summary, quoted
    // and linked where it was written.
    let preview = r.preview(ReviewEvent::Comment, "Looks good overall.");
    assert_eq!(preview.blocked, None);
    let converted = preview
        .comments
        .iter()
        .find(|comment| comment.draft_id == orphan.id)
        .unwrap();
    assert_eq!(converted.placement, PreviewPlacement::Summary);
    assert!(converted.general);
    r.comment().expect("publish after triage");
    let writes = r.s.github.writes();
    assert!(
        matches!(&writes[0].request, WriteRequest::StartReview(s) if s.commit_oid == pushed),
        "{:?}",
        writes[0]
    );
    let threads: Vec<&AddReviewThread> = writes
        .iter()
        .filter_map(|write| match &write.request {
            WriteRequest::AddReviewThread(thread) => Some(thread),
            _ => None,
        })
        .collect();
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].path, NOTES);
    // "line 37" moved up to new line 35 with the dropped lines, still outside the diff.
    assert!(
        threads[1].body.starts_with(&format!("[`{APP}`, line 35](")),
        "{}",
        threads[1].body
    );
    let summary = match &writes.last().unwrap().request {
        WriteRequest::SubmitReview(submit) => submit.body.clone(),
        other => panic!("expected the submit last, got {other:?}"),
    };
    assert_eq!(
        summary,
        format!(
            "Looks good overall.\n\n---\n\n[`{APP}`, line 21](https://github.com/acme/widgets/blob/{}/{APP}#L21)\n\n```\n    retry(conn)\n```\n\nRetry how often?",
            written_on.head_oid
        )
    );
    assert!(r.drafts().is_empty());
}

#[test]
fn a_moved_base_is_refused_only_when_it_changes_the_diff() {
    let r = Review::new();
    r.three_threads();
    // Something else lands on `main`; the PR's merge base stays where it was.
    let main =
        r.s.fx
            .commit("main", "unrelated", vec![write("README.md", "hi\n")]);
    r.s.github.move_base(&r.pr_ref, &main);

    // The clone doesn't have the new base yet, so whether the diff changed can't be told.
    match r.comment() {
        Err(PublishError::RevisionMoved { moved_to, .. }) => {
            assert!(!moved_to.head_moved);
            assert_eq!(moved_to.base_oid, main);
            assert_eq!(moved_to.revision, None);
        }
        other => panic!("expected the base check to refuse, got {other:?}"),
    }
    assert!(r.writes().is_empty());

    // A sync fetches it: same merge base, so no new revision, and publishing goes ahead.
    let report = r.core.sync_followed_pull_requests().unwrap();
    assert!(
        report.updated.iter().all(|u| u.new_revision.is_none()),
        "{report:?}"
    );
    r.comment().expect("publish: the diff is the same");
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4]);
}

#[test]
fn approve_and_request_changes_are_refused_on_your_own_pr() {
    let r = Review::with(|pr| pr.author(support::VIEWER));
    r.three_threads();

    // Without a stored login, publishing asks GitHub who you are first (R1).
    match r.publish(ReviewEvent::Approve, "") {
        Err(PublishError::OwnPullRequest) => {}
        other => panic!("expected your own PR to be refused, got {other:?}"),
    }
    assert_eq!(r.s.github.read_operations(), vec![R5, R1]);
    assert!(r.writes().is_empty());

    // Now it's known: the preview says so, and nothing reaches GitHub.
    let preview = r.preview(ReviewEvent::Comment, "");
    assert!(preview.own_pull_request);
    assert_eq!(preview.blocked, None);
    let blocked = r
        .preview(ReviewEvent::RequestChanges, "Fix it.")
        .blocked
        .unwrap();
    assert_eq!(blocked.code, "own_pull_request");
    r.s.github.clear_log();
    match r.publish(ReviewEvent::RequestChanges, "Fix it.") {
        Err(PublishError::OwnPullRequest) => {}
        other => panic!("expected your own PR to be refused, got {other:?}"),
    }
    assert!(r.s.github.reads().is_empty() && r.writes().is_empty());
    assert_eq!(r.drafts().len(), 3);

    // Commenting on your own PR is fine.
    r.publish(ReviewEvent::Comment, "Notes to self.").unwrap();
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4]);
}

#[test]
fn others_prs_can_be_approved_with_or_without_comments() {
    let r = Review::new();
    r.core.github_status();
    assert!(!r.preview(ReviewEvent::Approve, "").own_pull_request);
    r.publish(ReviewEvent::Approve, "")
        .expect("an empty approval");
    let reviews = r.s.github.reviews_on(&r.pr_ref);
    assert_eq!(reviews[0].state, ReviewState::Approved);

    let r = Review::new();
    r.draft(APP, line(Right, 21), "Retry how often?");
    r.publish(ReviewEvent::RequestChanges, "")
        .expect("changes requested");
    assert_eq!(
        r.s.github.reviews_on(&r.pr_ref)[0].state,
        ReviewState::ChangesRequested
    );
}

#[test]
fn an_empty_review_is_refused() {
    let r = Review::new();
    let preview = r.preview(ReviewEvent::Comment, "  ");
    assert_eq!(preview.blocked.unwrap().code, "empty_review");
    assert!(preview.comments.is_empty());
    assert!(matches!(
        r.publish(ReviewEvent::Comment, "  "),
        Err(PublishError::EmptyReview)
    ));
    assert!(r.s.github.reads().is_empty() && r.writes().is_empty());

    // A summary alone is a review.
    r.comment().expect("a summary-only review");
    assert_eq!(r.writes(), vec![W1, W4]);
}

#[test]
fn offline_nothing_is_sent_and_the_drafts_stay() {
    let r = Review::new();
    r.three_threads();
    r.s.set_offline(true);
    let error = r.comment().unwrap_err();
    assert!(matches!(error, PublishError::Offline), "{error:?}");
    assert_eq!(
        error.to_string(),
        "You're offline. Drafts stay saved; publish once you're back online."
    );
    assert!(r.writes().is_empty());
    assert_eq!(r.drafts().len(), 3);
    // The preview works offline.
    assert_eq!(r.preview(ReviewEvent::Comment, "").comments.len(), 3);

    r.s.set_offline(false);
    r.comment().expect("publish once back online");
}

#[test]
fn a_pending_review_started_elsewhere_is_replaced() {
    // Adopted (ticket 19, see `tests/adopt.rs`): an empty one is simply deleted before W1.
    let r = Review::new();
    r.three_threads();
    let head = r.pinned().head_oid;
    let web = r.s.github.start_pending_review_on_web(&r.pr_ref, &head, "");

    r.comment().expect("publish");
    assert_eq!(r.writes(), vec![W5, W1, W2, W2, W2, W4]);
    match &r.s.github.writes()[0].request {
        WriteRequest::DeleteReview(DeleteReview { review_id }) => assert_eq!(review_id, &web),
        other => panic!("expected the pending review to be replaced first, got {other:?}"),
    }
    assert!(r.drafts().is_empty());
}

#[test]
fn a_failed_start_is_retried_once_then_rolled_back() {
    // A retryable failure is retried.
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write(1, retryable());
    r.comment().expect("publish after a retried W1");
    assert_eq!(r.writes(), vec![W1, W1, W2, W2, W2, W4]);
    assert_eq!(r.s.github.reviews_on(&r.pr_ref).len(), 1);

    // A start whose answer was lost is found (R10) instead of started twice.
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write_after_applying(1, lost());
    r.comment().expect("publish after a lost W1 answer");
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4]);
    assert_eq!(r.s.github.read_operations(), vec![R5, R10, R10]);
    assert_eq!(r.s.github.reviews_on(&r.pr_ref).len(), 1);
    assert!(r.drafts().is_empty());

    // Refused twice: nothing is left, every draft stays.
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write(1, retryable());
    r.s.github.fail_nth_write(2, retryable());
    let error = r.comment().unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    assert!(
        error.to_string().contains("starting the review failed"),
        "{error}"
    );
    assert!(
        error.to_string().contains("Nothing was left on GitHub"),
        "{error}"
    );
    assert_eq!(r.writes(), vec![W1, W1]);
    r.assert_nothing_on_github();
    assert_eq!(r.drafts().len(), 3);

    // A refusal isn't retried.
    let r = Review::new();
    r.three_threads();
    r.s.github
        .fail_nth_write(1, refused("Something went wrong"));
    assert!(matches!(r.comment(), Err(PublishError::Failed { .. })));
    assert_eq!(r.writes(), vec![W1]);
    r.assert_nothing_on_github();
    assert_eq!(r.drafts().len(), 3);
}

#[test]
fn a_failed_thread_is_retried_once_then_the_review_is_deleted() {
    for nth in 1..=3 {
        // W1 is write 1, so the nth thread is write nth + 1.
        let write = nth + 1;

        // A retryable failure of the nth thread is retried, and the review goes out whole.
        let r = Review::new();
        r.three_threads();
        r.s.github.fail_nth_write(write, retryable());
        r.comment().expect("publish after a retried W2");
        assert_eq!(r.writes(), vec![W1, W2, W2, W2, W2, W4], "thread {nth}");
        assert_eq!(r.s.github.threads_on(&r.pr_ref).len(), 3, "thread {nth}");
        assert!(r.drafts().is_empty());

        // A thread whose answer was lost isn't posted twice.
        let r = Review::new();
        r.three_threads();
        r.s.github.fail_nth_write_after_applying(write, lost());
        r.comment().expect("publish after a lost W2 answer");
        assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4], "thread {nth}");
        assert_eq!(r.s.github.threads_on(&r.pr_ref).len(), 3, "thread {nth}");
        assert!(r.drafts().is_empty());

        // Refused (or failing twice): the pending review is deleted (W5), nothing is visible,
        // and every draft stays for another try.
        for twice in [false, true] {
            let r = Review::new();
            r.three_threads();
            if twice {
                r.s.github.fail_nth_write(write, retryable());
                r.s.github.fail_nth_write(write + 1, retryable());
            } else {
                r.s.github
                    .fail_nth_write(write, refused("line must be part of the diff"));
            }
            let mut progress = Vec::new();
            let error = r
                .core
                .publish_review_with_progress(
                    r.id,
                    r.pr,
                    &request(ReviewEvent::Comment, "Looks good overall."),
                    &mut |step| progress.push(step),
                )
                .unwrap_err();
            assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
            assert!(
                error
                    .to_string()
                    .contains(&format!("posting comment {nth} of 3 failed")),
                "{error}"
            );
            assert!(
                error.to_string().contains("nothing is left on GitHub"),
                "{error}"
            );
            assert_eq!(progress.last(), Some(&PublishProgress::RollingBack));
            let mut expected = vec![W1];
            expected.extend(std::iter::repeat_n(W2, nth + usize::from(twice)));
            expected.push(W5);
            assert_eq!(r.writes(), expected, "thread {nth}, twice: {twice}");
            r.assert_nothing_on_github();
            assert_eq!(r.drafts().len(), 3);

            // And a retry later goes through.
            r.s.github.clear_log();
            r.comment().expect("publish again");
            assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4]);
            assert!(r.drafts().is_empty());
        }
    }
}

#[test]
fn a_failed_submit_is_retried_once_then_the_review_is_deleted() {
    // Retried after checking (R10) that the review is still pending.
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write(5, retryable());
    r.comment().expect("publish after a retried W4");
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4, W4]);
    assert_eq!(r.s.github.reviews_on(&r.pr_ref).len(), 1);
    assert!(r.drafts().is_empty());

    // A submit whose answer was lost went through: confirmed (R10, R8), not sent again.
    let r = Review::new();
    r.three_threads();
    r.s.github.fail_nth_write_after_applying(5, lost());
    let published = r.comment().expect("publish after a lost W4 answer");
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4]);
    let reviews = r.s.github.reviews_on(&r.pr_ref);
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].state, ReviewState::Commented);
    assert_eq!(published.url, Some(reviews[0].url.clone()));
    assert!(r.drafts().is_empty());

    // Refused: the pending review is deleted.
    let r = Review::new();
    r.three_threads();
    r.s.github
        .fail_nth_write(5, refused("Something went wrong"));
    let error = r.comment().unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    assert!(
        error.to_string().contains("submitting the review failed"),
        "{error}"
    );
    assert_eq!(r.writes(), vec![W1, W2, W2, W2, W4, W5]);
    r.assert_nothing_on_github();
    assert_eq!(r.drafts().len(), 3);
}

#[test]
fn a_rollback_whose_answer_was_lost_still_counts() {
    let r = Review::new();
    r.three_threads();
    r.s.github
        .fail_nth_write(3, refused("line must be part of the diff"));
    // The delete goes through but its answer is lost; the retry finds nothing to delete.
    r.s.github.fail_nth_write_after_applying(4, lost());
    let error = r.comment().unwrap_err();
    assert!(matches!(error, PublishError::Failed { .. }), "{error:?}");
    assert_eq!(r.writes(), vec![W1, W2, W2, W5, W5]);
    r.assert_nothing_on_github();
    assert_eq!(r.drafts().len(), 3);
}

#[test]
fn a_failed_rollback_says_a_pending_review_may_be_left() {
    let r = Review::new();
    r.three_threads();
    r.s.github
        .fail_nth_write(3, refused("line must be part of the diff"));
    r.s.github
        .fail_always(OperationId::W5, refused("Could not delete the review"));

    let error = r.comment().unwrap_err();
    assert!(
        matches!(error, PublishError::RollbackFailed { .. }),
        "{error:?}"
    );
    let failure = PublishFailure::from(&error);
    assert_eq!(failure.code, "rollback_failed");
    assert!(failure.pending_review_left);
    assert!(
        failure
            .message
            .contains("a pending review may be left on GitHub; it's invisible to others"),
        "{}",
        failure.message
    );
    assert_eq!(r.writes(), vec![W1, W2, W2, W5]);
    let left =
        r.s.github
            .pending_review_of(&r.pr_ref)
            .expect("a pending review is left");
    assert_eq!(r.drafts().len(), 3);
    let log = r.core.audit_log(10).unwrap();
    assert_eq!((log[0].operation.as_str(), log[0].succeeded), ("W5", false));

    // The next publish removes the leftover (this app started it) and goes through.
    r.s.github.clear_failures();
    r.s.github.clear_log();
    r.comment().expect("publish again");
    assert_eq!(r.writes(), vec![W5, W1, W2, W2, W2, W4]);
    match &r.s.github.writes()[0].request {
        WriteRequest::DeleteReview(DeleteReview { review_id }) => assert_eq!(review_id, &left.id),
        other => panic!("expected the leftover to be deleted first, got {other:?}"),
    }
    let reviews = r.s.github.reviews_on(&r.pr_ref);
    assert_eq!(reviews.len(), 1);
    assert_eq!(r.s.github.threads_on(&r.pr_ref).len(), 3);
    assert!(r.drafts().is_empty());
}

#[test]
fn a_draft_edited_while_publishing_is_kept() {
    let r = Review::new();
    r.three_threads();
    let edited = r.drafts()[1].clone();
    // The fake's write observer runs during the publish: edit a draft right after W1.
    let core = std::sync::Arc::new(r.core);
    let observer = core.audit_observer();
    let editing = std::sync::Arc::clone(&core);
    let target = edited.id;
    let done = std::sync::atomic::AtomicBool::new(false);
    let done = std::sync::Arc::new(done);
    let flag = std::sync::Arc::clone(&done);
    r.s.github.set_write_observer(std::sync::Arc::new(
        move |request: &WriteRequest, outcome: reviewer_github::WriteOutcome<'_>| {
            observer.on_write(request, outcome);
            if request.operation() == W1 && !flag.swap(true, std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
                editing
                    .update_draft(target, "Retry how often, really?")
                    .unwrap();
            }
        },
    ));
    let published = core
        .publish_review(r.id, r.pr, &request(ReviewEvent::Comment, ""))
        .unwrap();
    assert_eq!((published.drafts_deleted, published.drafts_kept), (2, 1));
    let left = core.pull_request_drafts(r.id, r.pr).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, edited.id);
    assert_eq!(left[0].body, "Retry how often, really?");
}

#[test]
fn published_threads_and_review_show_after_the_next_sync() {
    let r = Review::new();
    r.three_threads();
    r.comment().unwrap();
    let report = r.core.sync_followed_pull_requests().unwrap();
    assert!(
        report.updated.iter().any(|u| u.number == r.pr),
        "{report:?}"
    );
    let conversation = r.core.conversation(r.id, r.pr).unwrap();
    let text = format!("{conversation:?}");
    assert!(text.contains("Looks good overall."), "{text}");
    // The threads are GitHub's now (ticket 14 shows them inline).
    let threads = r.s.github.threads_on(&r.pr_ref);
    assert_eq!(
        threads.iter().map(|t| t.subject).collect::<Vec<_>>(),
        vec![
            ThreadSubject::File,
            ThreadSubject::Line,
            ThreadSubject::File
        ]
    );
}
