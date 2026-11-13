//! Existing review threads (ticket 14), driven through the core service API against fixture
//! repositories and the fake GitHub: fetching (R7) on follow and on sync, placing threads on the
//! pinned revision (carried, probable, outdated), offline reads, and the new-replies badge.

mod support;

use reviewer_core::{
    Core, MovedReason, OutdatedReason, PullRequestThreads, RepositoryId, Thread, ThreadFit,
    ThreadPosition,
};
use reviewer_github::fake::NewThread;
use reviewer_github::{Author, DiffSide, OperationId, PrRef};
use reviewer_testkit::{delete, numbered_lines, write};
use support::VIEWER;
use support::review::sync_new_revision;
use support::scenario::Scenario;

const SERVICE: &str = "app/service.py";
const LEGACY: &str = "app/legacy.py";
const OLD: &str = "app/old.py";

/// `line 1..=60` with some lines replaced by several.
fn service(replace: &[(u32, &[&str])]) -> String {
    let mut out = String::new();
    for i in 1..=60 {
        match replace.iter().find(|(at, _)| *at == i) {
            Some((_, lines)) => lines.iter().for_each(|line| {
                out.push_str(line);
                out.push('\n');
            }),
            None => out.push_str(&format!("line {i}\n")),
        }
    }
    out
}

const TEN: &[&str] = &["ten = 10"];
const FETCH: &[&str] = &[
    "def fetch(conn):",
    "    retry(conn)",
    "    return conn.read()",
];
const TIMEOUT: &[&str] = &["    raise TimeoutError('upstream is slow')"];

/// The PR's first revision of `app/service.py`: line 10 (block A), line 30 becomes three lines
/// (block B, RIGHT 30–32) and line 50 (block C, RIGHT 52).
fn service_rev1() -> String {
    service(&[(10, TEN), (30, FETCH), (50, TIMEOUT)])
}

/// A PR on `main` that edits `app/service.py` (see [`service_rev1`]), edits `app/legacy.py` and
/// deletes `app/old.py`. Published on the fake GitHub.
fn feature_pr(s: &Scenario) -> u64 {
    s.fx.commit(
        "main",
        "base",
        vec![
            write(SERVICE, service(&[])),
            write(LEGACY, numbered_lines("legacy", 1..=20)),
            write(OLD, numbered_lines("old", 1..=10)),
        ],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![
            write(SERVICE, service_rev1()),
            write(
                LEGACY,
                numbered_lines("legacy", 1..=20).replace("legacy 5\n", "legacy five\n"),
            ),
            delete(OLD),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish_with(pr, |new| new.title("Fetch with retries").author("alice"));
    pr
}

fn thread_reads(s: &Scenario) -> usize {
    s.github
        .read_operations()
        .into_iter()
        .filter(|op| *op == OperationId::R7)
        .count()
}

fn threads(core: &Core, id: RepositoryId, pr: u64) -> PullRequestThreads {
    core.pull_request_threads(id, pr).expect("threads")
}

/// The thread whose first comment says `body`, inline or outdated.
fn find<'a>(threads: &'a PullRequestThreads, body: &str) -> &'a Thread {
    threads
        .placed
        .iter()
        .chain(&threads.outdated)
        .find(|t| t.comments[0].body == body)
        .unwrap_or_else(|| panic!("no thread {body:?} in {threads:#?}"))
}

/// Where a placed thread shows: path, side, start and end line, and fit.
fn placed(thread: &Thread) -> (&str, Option<DiffSide>, Option<u32>, Option<u32>, ThreadFit) {
    match &thread.position {
        ThreadPosition::Placed {
            path,
            side,
            start_line,
            end_line,
            fit,
        } => (path, *side, *start_line, *end_line, *fit),
        other => panic!(
            "expected {:?} placed, got {other:?}",
            thread.comments[0].body
        ),
    }
}

fn outdated(thread: &Thread) -> OutdatedReason {
    match &thread.position {
        ThreadPosition::Outdated { reason } => *reason,
        other => panic!(
            "expected {:?} outdated, got {other:?}",
            thread.comments[0].body
        ),
    }
}

fn line(path: &str, line: u32, body: &str) -> NewThread {
    NewThread::line(path, line, body)
}

#[test]
fn following_fetches_the_threads_and_places_them_on_the_pinned_revision() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    let retry = s
        .github
        .add_thread(&r, line(SERVICE, 31, "Why retry here?").by("bob"));
    s.github.add_reply(
        &retry.thread_id,
        Author::bot("coderabbitai"),
        "Retries smooth over flaky connections.",
    );
    s.github.resolve_thread_as(&retry.thread_id, "bob", true);
    s.github
        .add_thread(&r, line(SERVICE, 32, "Whole function?").from_line(30));
    s.github
        .add_thread(&r, NewThread::file(SERVICE, "Split this file?"));
    s.github
        .add_thread(&r, line(OLD, 5, "Who still imports this?").left());
    // The viewer's own pending review is a draft on GitHub, not a thread to show.
    let pending = s
        .github
        .start_pending_review_on_web(&r, &s.fx.pr_head(pr), "");
    s.github.add_thread(
        &r,
        line(SERVICE, 10, "Unsent").by(VIEWER).in_review(&pending),
    );
    let (core, id) = s.core_with_repository();

    s.github.clear_log();
    core.follow_pull_request(id, pr).unwrap();
    assert_eq!(thread_reads(&s), 1);

    let threads = threads(&core, id, pr);
    let pinned = core.followed_pull_request(id, pr).unwrap().pinned_revision;
    assert_eq!(threads.revision, pinned.number);
    assert_eq!(threads.head_oid, pinned.head_oid);
    assert!(threads.fetched_at.is_some());
    assert!(threads.outdated.is_empty(), "{:#?}", threads.outdated);
    // By path, file-level first, then by line.
    let bodies: Vec<&str> = threads
        .placed
        .iter()
        .map(|t| t.comments[0].body.as_str())
        .collect();
    assert_eq!(
        bodies,
        [
            "Who still imports this?",
            "Split this file?",
            "Why retry here?",
            "Whole function?",
        ]
    );

    let retry = find(&threads, "Why retry here?");
    assert_eq!(
        placed(retry),
        (
            SERVICE,
            Some(DiffSide::Right),
            Some(31),
            Some(31),
            ThreadFit::Carried
        )
    );
    assert!(retry.is_resolved);
    assert_eq!(retry.resolved_by.as_deref(), Some("bob"));
    assert!(!retry.is_outdated);
    assert!(retry.viewer_can_reply);
    assert!(retry.id.starts_with("PRRT"));
    let comments: Vec<(Option<&str>, bool)> = retry
        .comments
        .iter()
        .map(|c| (c.author.as_deref(), c.is_bot))
        .collect();
    assert_eq!(
        comments,
        [(Some("bob"), false), (Some("coderabbitai"), true)]
    );
    assert!(
        retry
            .comments
            .iter()
            .all(|c| !c.url.is_empty() && !c.is_new)
    );
    assert_eq!(
        retry.comments[1].avatar_url.as_deref(),
        Some("https://avatars.githubusercontent.com/coderabbitai?s=64")
    );
    // Each comment names the review it came with (the Discussions tab groups threads under the
    // review of their first comment): a reply comes with a review of its own.
    let reviews: Vec<Option<&str>> = retry
        .comments
        .iter()
        .map(|c| c.review_id.as_deref())
        .collect();
    assert!(reviews.iter().all(Option::is_some), "{reviews:?}");
    assert_ne!(reviews[0], reviews[1]);
    // The diff lines GitHub shows above a line thread; none for a file-level one.
    assert!(
        retry.diff_hunk.contains(&format!("{SERVICE}:31")),
        "{}",
        retry.diff_hunk
    );
    assert_eq!(find(&threads, "Split this file?").diff_hunk, "");
    assert_eq!(retry.origin.path, SERVICE);
    assert_eq!(retry.origin.end_line, Some(31));
    assert_eq!(
        retry.origin.commit.as_deref(),
        Some(pinned.head_oid.as_str())
    );

    assert_eq!(
        placed(find(&threads, "Whole function?")),
        (
            SERVICE,
            Some(DiffSide::Right),
            Some(30),
            Some(32),
            ThreadFit::Carried
        )
    );
    // A file-level thread, and one on a removed line of a file the PR deletes.
    assert_eq!(
        placed(find(&threads, "Split this file?")),
        (SERVICE, None, None, None, ThreadFit::Carried)
    );
    assert_eq!(
        placed(find(&threads, "Who still imports this?")),
        (
            OLD,
            Some(DiffSide::Left),
            Some(5),
            Some(5),
            ThreadFit::Carried
        )
    );
    assert!(s.github.writes().is_empty());
}

/// Threads written on revision 1, read after moving to a force-pushed revision 2 that keeps
/// block A, edits block B, drops block C and deletes `app/legacy.py`.
#[test]
fn moving_to_a_newer_revision_carries_moves_or_outdates_each_thread() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    let rev1 = s.fx.pr_head(pr);
    for thread in [
        line(SERVICE, 10, "Name this constant"),
        line(SERVICE, 31, "Why retry here?"),
        line(SERVICE, 52, "Which upstream?"),
        line(LEGACY, 5, "Five what?"),
        NewThread::file(SERVICE, "Split this file?"),
        NewThread::file(LEGACY, "Still needed?"),
    ] {
        s.github.add_thread(&r, thread.at_commit(&rev1));
    }
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let before = threads(&core, id, pr);
    assert_eq!(before.placed.len(), 6);
    assert!(before.outdated.is_empty());

    let rev2 = s.fx.amend_pr(
        pr,
        vec![
            write(
                SERVICE,
                service(&[
                    (10, TEN),
                    (
                        30,
                        &[
                            "def fetch(conn):",
                            "    retry(conn)",
                            "    log(conn)",
                            "    return conn.read()",
                        ],
                    ),
                ]),
            ),
            delete(LEGACY),
        ],
    );
    s.github.push(&r, &rev2);
    sync_new_revision(&core, pr);

    // Still pinned to revision 1: nothing moves until the reviewer moves (the sync refetched the
    // threads, unchanged).
    let synced = threads(&core, id, pr);
    assert_ne!(synced.fetched_at, before.fetched_at);
    assert_eq!(
        PullRequestThreads {
            fetched_at: before.fetched_at.clone(),
            ..synced
        },
        before
    );

    let latest = core.followed_pull_request(id, pr).unwrap().latest_revision;
    core.move_to_revision(id, pr, latest).unwrap();
    let after = threads(&core, id, pr);
    assert_eq!(after.revision, latest);
    assert_eq!(after.head_oid, rev2);

    assert_eq!(
        placed(find(&after, "Name this constant")),
        (
            SERVICE,
            Some(DiffSide::Right),
            Some(10),
            Some(10),
            ThreadFit::Carried
        )
    );
    assert_eq!(
        placed(find(&after, "Split this file?")),
        (SERVICE, None, None, None, ThreadFit::Carried)
    );
    let (path, side, start, end, fit) = placed(find(&after, "Why retry here?"));
    assert_eq!(
        (path, side, start, end),
        (SERVICE, Some(DiffSide::Right), Some(31), Some(31))
    );
    match fit {
        ThreadFit::Probable { confidence, reason } => {
            assert_eq!(reason, MovedReason::BlockChanged);
            assert!(confidence < 100);
        }
        ThreadFit::Carried => panic!("block B changed: the thread can't be carried"),
    }

    let upstream = find(&after, "Which upstream?");
    assert_eq!(outdated(upstream), OutdatedReason::LinesNotFound);
    // The Outdated section lists where it was written.
    assert_eq!(upstream.origin.path, SERVICE);
    assert_eq!(upstream.origin.side, Some(DiffSide::Right));
    assert_eq!(
        (upstream.origin.start_line, upstream.origin.end_line),
        (Some(52), Some(52))
    );
    assert_eq!(upstream.origin.commit.as_deref(), Some(rev1.as_str()));
    assert_eq!(
        outdated(find(&after, "Five what?")),
        OutdatedReason::FileDeleted
    );
    let still_needed = find(&after, "Still needed?");
    assert_eq!(outdated(still_needed), OutdatedReason::FileDeleted);
    assert_eq!(
        (still_needed.origin.side, still_needed.origin.end_line),
        (None, None)
    );
    assert_eq!(after.placed.len(), 3);
    assert_eq!(after.outdated.len(), 3);

    // Placements are kept per revision: reading again gives the same answer (from the cache).
    assert_eq!(threads(&core, id, pr), after);
    drop(core);
    let core = s.open_core();
    assert_eq!(threads(&core, id, pr), after);
}

#[test]
fn a_thread_whose_file_left_the_diff_is_outdated() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    let rev1 = s.fx.pr_head(pr);
    s.github
        .add_thread(&r, line(LEGACY, 6, "Six?").at_commit(&rev1));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();

    // Revision 2 reverts the change to `app/legacy.py`: its lines are all still there, but the
    // file is no longer part of the diff, so the thread can't show inline.
    let rev2 = s.fx.push_to_pr(
        pr,
        "revert legacy",
        vec![write(LEGACY, numbered_lines("legacy", 1..=20))],
    );
    s.github.push(&r, &rev2);
    sync_new_revision(&core, pr);
    let latest = core.followed_pull_request(id, pr).unwrap().latest_revision;
    core.move_to_revision(id, pr, latest).unwrap();

    let after = threads(&core, id, pr);
    assert_eq!(
        outdated(find(&after, "Six?")),
        OutdatedReason::FileNotInDiff
    );
}

#[test]
fn sync_refreshes_threads_only_when_the_pr_changed() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r = s.repo.pr(pr);
    let retry = s
        .github
        .add_thread(&r, line(SERVICE, 31, "Why retry here?"));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();

    // Nothing changed: the poll is the only read.
    s.github.clear_log();
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(s.github.read_operations(), [OperationId::R5]);

    // A reply changes the PR: R7 is read again and the reply is cached.
    s.github
        .add_reply(&retry.thread_id, "alice", "It's flaky without.");
    s.github.clear_log();
    let report = core.sync_followed_pull_requests().unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(thread_reads(&s), 1);
    let thread = find(&threads(&core, id, pr), "Why retry here?").clone();
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].body, "It's flaky without.");

    // And back to quiet.
    s.github.clear_log();
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(thread_reads(&s), 0);
}

#[test]
fn threads_read_offline_and_after_a_restart() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    s.github
        .add_thread(&s.repo.pr(pr), line(SERVICE, 31, "Why retry here?"));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    drop(core);

    s.set_offline(true);
    let core = s.open_core();
    s.github.clear_log();
    let threads = threads(&core, id, pr);
    assert_eq!(threads.placed.len(), 1);
    assert_eq!(placed(&threads.placed[0]).4, ThreadFit::Carried);
    assert!(s.github.reads().is_empty());

    // A sync while offline changes nothing.
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(core.pull_request_threads(id, pr).unwrap(), threads);
}

fn new_replies(core: &Core, id: RepositoryId, pr: u64) -> u32 {
    core.followed_pull_request(id, pr).unwrap().new_replies
}

fn new_comments(core: &Core, id: RepositoryId, pr: u64) -> Vec<String> {
    let threads = threads(core, id, pr);
    threads
        .placed
        .iter()
        .chain(&threads.outdated)
        .flat_map(|t| &t.comments)
        .filter(|c| c.is_new)
        .map(|c| c.body.clone())
        .collect()
}

#[test]
fn followed_prs_count_new_replies_until_they_are_opened() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let r: PrRef = s.repo.pr(pr);
    let retry = s
        .github
        .add_thread(&r, line(SERVICE, 31, "Why retry here?").by(VIEWER));
    let (core, id) = s.core_with_repository();
    // The app asks who you are (R1) at startup.
    core.github_status();
    // Everything there when the PR is followed counts as seen.
    core.follow_pull_request(id, pr).unwrap();
    assert_eq!(new_replies(&core, id, pr), 0);

    // CodeRabbit answers and opens a thread; my own reply never counts.
    s.github.add_reply(
        &retry.thread_id,
        Author::bot("coderabbitai"),
        "Retries smooth over flaky connections.",
    );
    s.github.add_reply(&retry.thread_id, VIEWER, "Thanks!");
    s.github.add_thread(
        &r,
        line(SERVICE, 10, "Consider a named constant.").by(Author::bot("coderabbitai")),
    );
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(new_replies(&core, id, pr), 2);
    assert_eq!(
        core.list_followed_pull_requests().unwrap()[0].new_replies,
        2
    );
    let mut new = new_comments(&core, id, pr);
    new.sort();
    assert_eq!(
        new,
        [
            "Consider a named constant.",
            "Retries smooth over flaky connections."
        ]
    );

    // Opening the PR clears the badge, and survives a restart.
    core.mark_pull_request_opened(id, pr).unwrap();
    assert_eq!(new_replies(&core, id, pr), 0);
    assert!(new_comments(&core, id, pr).is_empty());
    drop(core);
    let core = s.open_core();
    assert_eq!(new_replies(&core, id, pr), 0);

    // A later reply is new again, and only that one.
    s.github
        .add_reply(&retry.thread_id, "alice", "Agreed with the bot.");
    core.sync_followed_pull_requests().unwrap();
    assert_eq!(new_replies(&core, id, pr), 1);
    assert_eq!(new_comments(&core, id, pr), ["Agreed with the bot."]);
    assert!(s.github.writes().is_empty());
}

#[test]
fn threads_that_cannot_be_fetched_leave_the_pr_unfollowed() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    s.github.fail_next(
        OperationId::R7,
        reviewer_github::Error::Offline {
            message: "no network".into(),
        },
    );

    assert!(core.follow_pull_request(id, pr).is_err());
    assert!(core.list_followed_pull_requests().unwrap().is_empty());
    assert!(s.reviewer_refs().is_empty());
}

#[test]
fn opening_a_pr_that_is_not_followed_fails() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    assert!(core.mark_pull_request_opened(id, pr).is_err());
    assert!(core.pull_request_threads(id, pr).is_err());
}
