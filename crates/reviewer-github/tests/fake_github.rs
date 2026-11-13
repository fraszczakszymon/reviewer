//! `FakeGitHub` behaves like GitHub at the typed-operation level: these tests pin the rules
//! other crates' behaviour tests rely on.

use std::sync::{Arc, Mutex};

use reviewer_github::fake::{FakeGitHub, NewPullRequest, NewThread};
use reviewer_github::*;

use OperationId::*;

const HEAD1: &str = "1111111111111111111111111111111111111111";
const HEAD2: &str = "2222222222222222222222222222222222222222";

fn setup() -> (FakeGitHub, PrRef) {
    let gh = FakeGitHub::new("me");
    let repo = RepoRef::new("acme", "widgets");
    gh.add_repository(&repo, "main");
    let pr = gh.add_pull_request(
        &repo,
        NewPullRequest::new(7, "main", "feature")
            .author("alice")
            .head_oid(HEAD1),
    );
    (gh, pr)
}

fn start(gh: &FakeGitHub, pr: &PrRef) -> Result<StartedReview> {
    gh.start_review(&StartReview {
        pull_request_id: gh.pull_request_id(pr),
        commit_oid: gh.head_oid(pr),
    })
}

fn line(review: &str, path: &str, line: u32, body: &str) -> AddReviewThread {
    AddReviewThread {
        review_id: review.into(),
        path: path.into(),
        body: body.into(),
        anchor: ThreadAnchor::Line {
            line,
            side: DiffSide::Right,
            start: None,
        },
    }
}

#[test]
fn staged_publish_records_exact_sequence_and_anchors() {
    let (gh, pr) = setup();
    let existing = gh.add_thread(
        &pr,
        NewThread::line("src/a.rs", 3, "Why?").by(Author::bot("review-bot")),
    );

    let review = start(&gh, &pr).unwrap();
    gh.add_review_thread(&line(&review.review_id, "src/a.rs", 10, "Single line"))
        .unwrap();
    gh.add_review_thread(&AddReviewThread {
        review_id: review.review_id.clone(),
        path: "src/b.rs".into(),
        body: "Range".into(),
        anchor: ThreadAnchor::Line {
            line: 20,
            side: DiffSide::Left,
            start: Some(LineStart {
                line: 18,
                side: DiffSide::Left,
            }),
        },
    })
    .unwrap();
    gh.add_review_thread(&AddReviewThread {
        review_id: review.review_id.clone(),
        path: "README.md".into(),
        body: "File-level".into(),
        anchor: ThreadAnchor::File,
    })
    .unwrap();
    gh.add_review_reply(&AddReviewReply {
        review_id: review.review_id.clone(),
        thread_id: existing.thread_id.clone(),
        body: "Queued reply".into(),
    })
    .unwrap();

    // Before submitting, everything is pending and only the viewer sees it.
    let pending = gh.pending_review(&pr).unwrap().unwrap();
    assert_eq!(pending.new_threads().count(), 3);
    assert_eq!(pending.replies().count(), 1);
    assert_eq!(pending.commit_oid.as_deref(), Some(HEAD1));

    let submitted = gh
        .submit_review(&SubmitReview {
            review_id: review.review_id.clone(),
            event: ReviewEvent::Approve,
            body: "LGTM".into(),
        })
        .unwrap();
    assert_eq!(submitted.state, ReviewState::Approved);
    gh.set_thread_resolved(&SetThreadResolved {
        thread_id: existing.thread_id.clone(),
        resolved: true,
    })
    .unwrap();

    assert_eq!(gh.write_operations(), [W1, W2, W2, W2, W3, W4, W7]);
    let writes = gh.successful_writes();
    assert_eq!(
        writes[2],
        WriteRequest::AddReviewThread(AddReviewThread {
            review_id: review.review_id.clone(),
            path: "src/b.rs".into(),
            body: "Range".into(),
            anchor: ThreadAnchor::Line {
                line: 20,
                side: DiffSide::Left,
                start: Some(LineStart {
                    line: 18,
                    side: DiffSide::Left
                }),
            },
        })
    );

    // After submit: threads are visible, submitted, anchored where they were sent.
    let threads = gh.review_threads(&pr).unwrap();
    assert_eq!(threads.len(), 4);
    let range = threads.iter().find(|t| t.path == "src/b.rs").unwrap();
    assert_eq!(
        (range.start_line, range.line, range.diff_side),
        (Some(18), Some(20), DiffSide::Left)
    );
    assert_eq!(
        range.comments[0].original_commit_oid.as_deref(),
        Some(HEAD1)
    );
    let file = threads.iter().find(|t| t.path == "README.md").unwrap();
    assert_eq!((file.subject, file.line), (ThreadSubject::File, None));
    assert!(
        threads
            .iter()
            .flat_map(|t| &t.comments)
            .all(|c| c.state == CommentState::Submitted)
    );
    let replied = threads.iter().find(|t| t.id == existing.thread_id).unwrap();
    assert_eq!(replied.comments.len(), 2);
    assert!(replied.comments[0].author.as_ref().unwrap().is_bot);
    assert!(replied.is_resolved);
    assert_eq!(replied.resolved_by.as_deref(), Some("me"));
    assert_eq!(gh.pending_review(&pr).unwrap(), None);
}

#[test]
fn one_pending_review_per_user_per_pr() {
    let (gh, pr) = setup();
    start(&gh, &pr).unwrap();
    let err = start(&gh, &pr).unwrap_err();
    assert!(
        matches!(&err, Error::GraphQl { errors, .. } if errors[0].message.contains("one pending review")),
        "{err:?}"
    );
    assert_eq!(gh.write_operations(), [W1, W1]);
    assert!(!gh.writes()[1].succeeded());
}

#[test]
fn review_must_start_at_a_commit_of_the_pr() {
    let (gh, pr) = setup();
    let err = gh
        .start_review(&StartReview {
            pull_request_id: gh.pull_request_id(&pr),
            commit_oid: HEAD2.into(),
        })
        .unwrap_err();
    assert!(matches!(err, Error::GraphQl { .. }));
    gh.push(&pr, HEAD2);
    // Both the old and the new head are commits of the PR.
    gh.start_review(&StartReview {
        pull_request_id: gh.pull_request_id(&pr),
        commit_oid: HEAD1.into(),
    })
    .unwrap();
}

#[test]
fn nth_write_failure_leaves_nothing_then_retry_and_rollback() {
    let (gh, pr) = setup();
    gh.fail_nth_write(
        2,
        Error::Offline {
            message: "flaky".into(),
        },
    );
    let review = start(&gh, &pr).unwrap();
    let err = gh
        .add_review_thread(&line(&review.review_id, "a.rs", 1, "x"))
        .unwrap_err();
    assert!(err.is_offline());
    assert!(
        gh.threads_on(&pr).is_empty(),
        "a failed write changes nothing"
    );

    gh.add_review_thread(&line(&review.review_id, "a.rs", 1, "x"))
        .unwrap();
    gh.delete_review(&DeleteReview {
        review_id: review.review_id.clone(),
    })
    .unwrap();

    assert_eq!(gh.write_operations(), [W1, W2, W2, W5]);
    assert_eq!(
        gh.writes()
            .iter()
            .map(|w| w.succeeded())
            .collect::<Vec<_>>(),
        [true, false, true, true]
    );
    assert!(
        gh.threads_on(&pr).is_empty(),
        "deleting the pending review removes its threads"
    );
    assert_eq!(gh.pending_review(&pr).unwrap(), None);
    assert!(gh.reviews(&pr).unwrap().is_empty());
}

#[test]
fn lost_response_still_applies_the_write() {
    let (gh, pr) = setup();
    gh.fail_nth_write_after_applying(1, Error::Timeout(std::time::Duration::from_secs(60)));
    assert!(start(&gh, &pr).is_err());
    assert!(
        gh.pending_review_of(&pr).is_some(),
        "GitHub created the review even though we saw an error"
    );
    assert!(
        start(&gh, &pr).is_err(),
        "so a blind retry hits the one-pending-review rule"
    );
}

#[test]
fn per_operation_failures_and_offline_mode() {
    let (gh, pr) = setup();
    gh.fail_next(
        R5,
        Error::RateLimited {
            message: "slow down".into(),
            retry_after_secs: Some(1),
            reset_at: None,
        },
    );
    assert!(matches!(
        gh.poll_pull_requests(std::slice::from_ref(&pr)),
        Err(Error::RateLimited { .. })
    ));
    assert!(gh.poll_pull_requests(std::slice::from_ref(&pr)).is_ok());

    gh.fail_always(
        W6,
        Error::Forbidden {
            message: "read-only token".into(),
            accepted_permissions: None,
        },
    );
    let t = gh.add_thread(&pr, NewThread::line("a.rs", 1, "hi"));
    for _ in 0..2 {
        assert!(
            gh.reply_now(&ReplyNow {
                thread_id: t.thread_id.clone(),
                body: "x".into()
            })
            .is_err()
        );
    }
    gh.clear_failures();
    gh.reply_now(&ReplyNow {
        thread_id: t.thread_id.clone(),
        body: "x".into(),
    })
    .unwrap();

    gh.set_offline(true);
    assert!(gh.viewer().unwrap_err().is_offline());
    assert!(start(&gh, &pr).unwrap_err().is_offline());
    gh.set_offline(false);
    assert_eq!(gh.viewer().unwrap().login, "me");

    assert_eq!(gh.read_operations(), [R5, R5, R1, R1]);
    assert_eq!(gh.reads()[0].target, "acme/widgets#7");
    assert_eq!(gh.write_operations(), [W6, W6, W6, W1]);
}

#[test]
fn own_pr_cannot_be_approved_or_blocked() {
    let gh = FakeGitHub::new("me");
    let repo = RepoRef::new("acme", "widgets");
    gh.add_repository(&repo, "main");
    let mine = gh.add_pull_request(&repo, NewPullRequest::new(1, "main", "mine").author("me"));
    let review = start(&gh, &mine).unwrap();
    for event in [ReviewEvent::Approve, ReviewEvent::RequestChanges] {
        let err = gh.submit_review(&SubmitReview {
            review_id: review.review_id.clone(),
            event,
            body: "x".into(),
        });
        assert!(err.is_err(), "{event:?}");
    }
    gh.submit_review(&SubmitReview {
        review_id: review.review_id,
        event: ReviewEvent::Comment,
        body: "note".into(),
    })
    .unwrap();
}

#[test]
fn empty_comment_review_is_rejected() {
    let (gh, pr) = setup();
    let review = start(&gh, &pr).unwrap();
    let submit = |event| {
        gh.submit_review(&SubmitReview {
            review_id: review.review_id.clone(),
            event,
            body: String::new(),
        })
    };
    assert!(submit(ReviewEvent::Comment).is_err());
    assert!(submit(ReviewEvent::RequestChanges).is_err());
    assert_eq!(
        submit(ReviewEvent::Approve).unwrap().state,
        ReviewState::Approved
    );
}

#[test]
fn adopting_a_pending_review_started_on_the_website() {
    let (gh, pr) = setup();
    let existing = gh.add_thread(&pr, NewThread::line("src/a.rs", 5, "Old").by("bob"));
    let web = gh.start_pending_review_on_web(&pr, HEAD1, "draft summary");
    gh.add_thread(
        &pr,
        NewThread::line("src/c.rs", 9, "From the web")
            .from_line(7)
            .in_review(&web),
    );
    gh.add_reply_in_review(&web, &existing.thread_id, "Web reply");
    gh.push(&pr, HEAD2);

    let pending = gh.pending_review(&pr).unwrap().unwrap();
    assert_eq!(
        (pending.id.as_str(), pending.body.as_str()),
        (web.as_str(), "draft summary")
    );
    let new: Vec<_> = pending.new_threads().collect();
    assert_eq!(
        (new[0].path.as_str(), new[0].start_line, new[0].line),
        ("src/c.rs", Some(7), Some(9))
    );
    assert_eq!(new[0].original_commit_oid(), Some(HEAD1));
    let (thread, reply) = pending.replies().next().unwrap();
    assert_eq!(
        (thread.id.as_str(), reply.body.as_str()),
        (existing.thread_id.as_str(), "Web reply")
    );
    assert!(
        gh.write_operations().is_empty(),
        "scripted website activity isn't an app write"
    );

    // Replace it: delete, then start ours at the new head.
    gh.delete_review(&DeleteReview { review_id: web }).unwrap();
    start(&gh, &pr).unwrap();
    assert_eq!(gh.write_operations(), [W5, W1]);
    assert_eq!(
        gh.threads_on(&pr).len(),
        1,
        "only the pre-existing thread is left"
    );
    assert_eq!(gh.threads_on(&pr)[0].comments.len(), 1);
}

#[test]
fn poll_reflects_pushes_retargets_replies_and_merges() {
    let (gh, pr) = setup();
    let missing = pr.repo.pr(404);
    let before = gh
        .poll_pull_requests(&[pr.clone(), missing.clone()])
        .unwrap();
    assert_eq!(
        before[1],
        PrPoll {
            pr: missing,
            snapshot: None
        }
    );
    let s0 = before[0].snapshot.clone().unwrap();

    gh.push(&pr, HEAD2);
    let s1 = gh.snapshot_of(&pr);
    assert_eq!(s1.head_ref_oid, HEAD2);
    assert!(s1.updated_at > s0.updated_at);

    let t = gh.add_thread(
        &pr,
        NewThread::line("a.rs", 1, "Question").by(Author::bot("review-bot")),
    );
    gh.add_reply(&t.thread_id, "alice", "Answer");
    let s2 = gh.snapshot_of(&pr);
    assert_eq!((s2.counts.review_threads, s2.counts.total_comments), (1, 2));
    assert_eq!(
        s2.counts.reviews, 2,
        "each scripted comment comes with its own review"
    );

    gh.retarget(&pr, "release", HEAD1);
    assert_eq!(gh.snapshot_of(&pr).base_ref_name, "release");

    gh.merge(&pr);
    let merged = gh.poll_pull_requests(std::slice::from_ref(&pr)).unwrap()[0]
        .snapshot
        .clone()
        .unwrap();
    assert_eq!(merged.state, PrState::Merged);
    assert!(merged.merged_at.is_some() && merged.closed_at.is_some());
    assert!(gh.open_pull_requests(&pr.repo).unwrap().is_empty());
}

#[test]
fn outdated_threads_lose_their_current_line() {
    let (gh, pr) = setup();
    let t = gh.add_thread(&pr, NewThread::line("a.rs", 12, "x"));
    gh.set_outdated(&t.thread_id, true);
    let thread = gh.thread(&t.thread_id).unwrap();
    assert!(thread.is_outdated);
    assert_eq!((thread.line, thread.original_line), (None, Some(12)));
}

#[test]
fn search_filters_include_team_requests() {
    let gh = FakeGitHub::new("me");
    let repo = RepoRef::new("acme", "widgets");
    gh.add_repository(&repo, "main");
    gh.set_viewer_teams(&[("acme", "backend")]);
    let direct = gh.add_pull_request(&repo, NewPullRequest::new(1, "main", "a"));
    let team = gh.add_pull_request(&repo, NewPullRequest::new(2, "main", "b"));
    let other_team = gh.add_pull_request(&repo, NewPullRequest::new(3, "main", "c"));
    let mine = gh.add_pull_request(&repo, NewPullRequest::new(4, "main", "d").author("me"));
    let commented = gh.add_pull_request(&repo, NewPullRequest::new(5, "main", "e"));
    gh.request_review(&direct, RequestedReviewer::User { login: "me".into() });
    gh.request_review(
        &team,
        RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "backend".into(),
        },
    );
    gh.request_review(
        &other_team,
        RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "frontend".into(),
        },
    );
    gh.add_conversation_comment(&commented, "me", "+1");

    let numbers = |filter| {
        let mut n: Vec<_> = gh
            .search_pull_requests(&repo, filter)
            .unwrap()
            .iter()
            .map(|p| p.number)
            .collect();
        n.sort();
        n
    };
    assert_eq!(numbers(SearchFilter::ReviewRequested), [1, 2]);
    assert_eq!(numbers(SearchFilter::Mine), [4]);
    assert_eq!(numbers(SearchFilter::InvolvesMe), [1, 2, 4, 5]);
    let _ = mine;
}

#[test]
fn stacks_from_the_fake_pr_list() {
    let gh = FakeGitHub::new("me");
    let repo = RepoRef::new("acme", "widgets");
    gh.add_repository(&repo, "main");
    gh.add_pull_request(&repo, NewPullRequest::new(1960, "main", "s1"));
    gh.add_pull_request(&repo, NewPullRequest::new(1961, "s1", "s2"));
    gh.add_pull_request(&repo, NewPullRequest::new(1962, "s2", "s3"));
    gh.add_pull_request(&repo, NewPullRequest::new(1963, "s3", "s4"));
    gh.add_pull_request(&repo, NewPullRequest::new(1970, "merged-parent", "t1"));
    let trees = build_stack_trees(&gh.open_pull_requests(&repo).unwrap());
    let depths: Vec<_> = trees
        .iter()
        .map(|t| (t.root.number, t.base_ref_name.as_str(), t.depth()))
        .collect();
    assert_eq!(depths, [(1970, "merged-parent", 1), (1960, "main", 4)]);
    assert_eq!(stack_path(&trees, 1963), Some(vec![1960, 1961, 1962, 1963]));
}

#[test]
fn immediate_reply_and_top_level_comment() {
    let (gh, pr) = setup();
    let t = gh.add_thread(
        &pr,
        NewThread::line("a.rs", 1, "Bot says").by(Author::bot("review-bot")),
    );
    gh.reply_now(&ReplyNow {
        thread_id: t.thread_id.clone(),
        body: "Done".into(),
    })
    .unwrap();
    let thread = gh.thread(&t.thread_id).unwrap();
    assert_eq!(thread.comments[1].state, CommentState::Submitted);
    assert_eq!(thread.comments[1].author, Some(Author::user("me")));

    gh.add_pr_comment(&AddPrComment {
        pull_request_id: gh.pull_request_id(&pr),
        body: "Thanks all".into(),
    })
    .unwrap();
    let conv = gh.conversation_comments(&pr).unwrap();
    assert_eq!(
        (
            conv[0].body.as_str(),
            conv[0].author.as_ref().unwrap().login.as_str()
        ),
        ("Thanks all", "me")
    );
    assert_eq!(gh.write_operations(), [W6, W8]);
}

#[test]
fn writes_reach_the_observer_and_invalid_ones_do_not() {
    let (gh, pr) = setup();
    let seen: Arc<Mutex<Vec<(OperationId, bool)>>> = Arc::default();
    let sink = seen.clone();
    gh.set_write_observer(Arc::new(
        move |req: &WriteRequest, outcome: WriteOutcome<'_>| {
            sink.lock()
                .unwrap()
                .push((req.operation(), outcome.is_ok()));
        },
    ));
    let review = start(&gh, &pr).unwrap();
    assert!(
        gh.add_review_thread(&line(&review.review_id, "a.rs", 0, "zero line"))
            .is_err()
    );
    assert!(start(&gh, &pr).is_err());
    assert_eq!(*seen.lock().unwrap(), [(W1, true), (W1, false)]);
    assert_eq!(gh.write_operations(), [W1, W1]);
}

#[test]
fn shared_handles_see_the_same_state() {
    let (gh, pr) = setup();
    let handle = gh.clone();
    start(&handle, &pr).unwrap();
    assert_eq!(gh.write_operations(), [W1]);
    gh.clear_log();
    assert!(handle.writes().is_empty());
}

#[test]
fn both_implementations_fit_behind_one_shared_trait_object() {
    fn shared(gh: Box<dyn GitHub + Send + Sync>) -> Arc<dyn GitHub + Send + Sync> {
        Arc::from(gh)
    }
    let fake = shared(Box::new(FakeGitHub::new("me")));
    let _real = shared(Box::new(Client::gh(None)));
    let handle = fake.clone();
    std::thread::spawn(move || handle.viewer().unwrap())
        .join()
        .unwrap();
}

#[test]
fn assignees_are_set_by_user_id_at_most_ten() {
    let (gh, pr) = setup();
    let repo = pr.repo.clone();
    let bob = gh.add_assignable_user(&repo, "bob", Some("Bob"));
    gh.add_assignable_user(&repo, "alice", None);
    let listed: Vec<_> = gh
        .assignable_users(&repo)
        .unwrap()
        .into_iter()
        .map(|u| u.login)
        .collect();
    assert_eq!(listed, ["alice", "bob"]);

    let set = |user_id: &str, assigned| {
        gh.set_assigned(&SetAssigned {
            pull_request_id: gh.pull_request_id(&pr),
            user_id: user_id.into(),
            login: String::new(),
            assigned,
        })
    };
    // Assigning twice keeps one; the PR list shows it.
    set(&bob.id, true).unwrap();
    let assignment = set(&bob.id, true).unwrap();
    assert_eq!(assignment.assignees.len(), 1);
    let open = gh.open_pull_requests(&repo).unwrap();
    assert_eq!(open[0].assignees[0].login, "bob");
    assert!(set(&bob.id, false).unwrap().assignees.is_empty());

    assert!(matches!(set("U_nobody", true), Err(Error::NotFound { .. })));
    for n in 0..10 {
        let user = gh.add_assignable_user(&repo, &format!("dev-{n}"), None);
        set(&user.id, true).unwrap();
    }
    assert!(matches!(
        set(&bob.id, true),
        Err(Error::Http { status: 422, .. })
    ));
    assert_eq!(gh.write_operations().len(), 15);
}

#[test]
fn attachment_links_point_at_uploaded_files_in_the_bodies_asked_about() {
    const SHOT: &str = "5E1F0C2A-7B3D-4C8E-9A6F-0D2B4E6A8C10";
    const CLIP: &str = "9c8b7a6f-5e4d-4c3b-8a29-1f0e9d8c7b6a";
    const MISSING: &str = "00000000-0000-4000-8000-000000000000";
    let (gh, pr) = setup();
    gh.add_attachment(SHOT, "png", b"\x89PNG fake");
    gh.add_attachment(CLIP, "mp4", b"fake mp4");
    gh.set_body(
        &pr,
        &format!("<img src=\"https://github.com/user-attachments/assets/{SHOT}\" />"),
    );
    let comment = gh.add_conversation_comment(
        &pr,
        "alice",
        &format!(
            "https://github.com/user-attachments/assets/{CLIP}\n\n\
             ![again](https://github.com/user-attachments/assets/{SHOT})\n\
             ![never uploaded](https://github.com/user-attachments/assets/{MISSING})"
        ),
    );
    let thread = gh.add_thread(&pr, NewThread::line("a.rs", 1, "No pictures here"));

    let subjects = vec![
        gh.pull_request_id(&pr),
        comment.clone(),
        thread.comment_id,
        "IC_deleted".to_owned(),
    ];
    let links = gh.attachment_links(&subjects).unwrap();
    let found: Vec<_> = links
        .iter()
        .map(|l| (l.subject.clone(), l.key.clone(), l.kind))
        .collect();
    assert_eq!(
        found,
        [
            (
                gh.pull_request_id(&pr),
                SHOT.to_lowercase(),
                AttachmentKind::Image
            ),
            (comment, CLIP.to_owned(), AttachmentKind::Video),
        ]
    );
    // The links work, until the next read hands out new ones.
    assert!(links.iter().all(|l| {
        l.url
            .starts_with("https://private-user-images.githubusercontent.com/")
    }));
    assert_eq!(
        gh.attachment_file(&links[1].url).as_deref(),
        Some(&b"fake mp4"[..])
    );
    assert_eq!(gh.attachment_file("https://example.com/x.png"), None);
    let again = gh.attachment_links(&subjects).unwrap();
    assert_ne!(again[0].url, links[0].url);
    assert_eq!(gh.read_operations(), [R13, R13]);

    gh.set_offline(true);
    assert!(matches!(
        gh.attachment_links(&subjects),
        Err(Error::Offline { .. })
    ));
}
