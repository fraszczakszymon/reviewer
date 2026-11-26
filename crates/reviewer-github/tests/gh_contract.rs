//! Contract tests: recorded `gh api --include` output (sanitized, under `tests/fixtures`) is
//! replayed by a stand-in `gh` script on an injected PATH, through the real `GhTransport` and
//! `Client`. They cover parsing, pagination, the aliased reads, error mapping and the request
//! shapes the client sends. No network.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reviewer_github::*;
use serde_json::{Value, json};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// A fake `gh` that answers the nth call with the nth queued response and records what it got.
struct FakeGh {
    dir: tempfile::TempDir,
    queued: usize,
}

impl FakeGh {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let d = dir.path().display();
        let script = format!(
            r#"#!/bin/sh
d='{d}'
n=$(/bin/cat "$d/counter" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "$d/counter"
printf '%s\n' "$@" > "$d/req-$n.args"
/bin/cat > "$d/req-$n.stdin"
if [ ! -f "$d/resp-$n.exit" ]; then echo "fake gh: no response queued for call $n" >&2; exit 99; fi
if [ -f "$d/resp-$n.sleep" ]; then /bin/sleep "$(/bin/cat "$d/resp-$n.sleep")"; fi
if [ -f "$d/resp-$n.stdout" ]; then /bin/cat "$d/resp-$n.stdout"; fi
if [ -f "$d/resp-$n.stderr" ]; then /bin/cat "$d/resp-$n.stderr" >&2; fi
exit "$(/bin/cat "$d/resp-$n.exit")"
"#
        );
        let gh = bin.join("gh");
        fs::write(&gh, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        FakeGh { dir, queued: 0 }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Queues a raw response: what gh prints on stdout and stderr, and its exit code.
    fn raw(&mut self, stdout: &str, stderr: &str, exit: i32) -> &mut Self {
        self.queued += 1;
        let n = self.queued;
        fs::write(self.path(&format!("resp-{n}.stdout")), stdout).unwrap();
        fs::write(self.path(&format!("resp-{n}.stderr")), stderr).unwrap();
        fs::write(self.path(&format!("resp-{n}.exit")), exit.to_string()).unwrap();
        self
    }

    /// A fixture gh printed with exit code 0.
    fn ok(&mut self, fixture: &str) -> &mut Self {
        self.raw(&read_fixture(fixture), "", 0)
    }

    /// A fixture gh printed along with an error message and exit code 1 (HTTP or GraphQL errors).
    fn failed(&mut self, fixture: &str, message: &str) -> &mut Self {
        self.raw(&read_fixture(fixture), &format!("gh: {message}\n"), 1)
    }

    fn sleep_on_last(&mut self, seconds: u32) -> &mut Self {
        fs::write(
            self.path(&format!("resp-{}.sleep", self.queued)),
            seconds.to_string(),
        )
        .unwrap();
        self
    }

    fn client(&self) -> Client<GhTransport> {
        Client::new(self.transport())
    }

    fn transport(&self) -> GhTransport {
        GhTransport::with_path(self.dir.path().join("bin"))
    }

    fn calls(&self) -> usize {
        fs::read_to_string(self.path("counter"))
            .map(|c| c.trim().parse().unwrap())
            .unwrap_or(0)
    }

    fn args(&self, n: usize) -> Vec<String> {
        fs::read_to_string(self.path(&format!("req-{n}.args")))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The JSON request body the nth call received on stdin.
    fn body(&self, n: usize) -> Value {
        serde_json::from_str(&fs::read_to_string(self.path(&format!("req-{n}.stdin"))).unwrap())
            .unwrap()
    }

    fn variables(&self, n: usize) -> Value {
        self.body(n)["variables"].clone()
    }
}

fn read_fixture(name: &str) -> String {
    fs::read_to_string(Path::new(FIXTURES).join(name))
        .unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn repo() -> RepoRef {
    RepoRef::new("acme", "widgets")
}

fn pr() -> PrRef {
    repo().pr(101)
}

// -- request shape -------------------------------------------------------------------------------

#[test]
fn graphql_body_goes_to_stdin_as_json() {
    let mut gh = FakeGh::new();
    gh.ok("r1_viewer.http");
    assert_eq!(
        gh.client().viewer().unwrap(),
        Viewer {
            login: "dev-viewer".into()
        }
    );
    assert_eq!(
        gh.args(1),
        [
            "api",
            "graphql",
            "--hostname",
            "github.com",
            "--include",
            "--input",
            "-"
        ]
    );
    let body = gh.body(1);
    assert!(body["query"].as_str().unwrap().contains("viewer { login }"));
    assert_eq!(body["variables"], json!({}));
}

#[test]
fn rest_calls_use_method_path_and_optional_stdin_body() {
    let mut gh = FakeGh::new();
    gh.ok("rest_rate_limit.http").ok("rest_rate_limit.http");
    let t = gh.transport();
    let v = t.rest(Method::Get, "/rate_limit", None).unwrap();
    assert_eq!(v["rate"]["remaining"], 4997);
    assert_eq!(
        gh.args(1),
        [
            "api",
            "--hostname",
            "github.com",
            "--include",
            "--method",
            "GET",
            "rate_limit"
        ]
    );
    t.rest(Method::Post, "markdown", Some(&json!({"text": "hi"})))
        .unwrap();
    assert_eq!(gh.args(2)[5..], ["POST", "markdown", "--input", "-"]);
    assert_eq!(gh.body(2), json!({"text": "hi"}));
}

// -- reads ---------------------------------------------------------------------------------------

#[test]
fn r2_repository() {
    let mut gh = FakeGh::new();
    gh.ok("r2_repository.http");
    let info = gh.client().repository(&repo()).unwrap();
    assert_eq!(info.repo, repo());
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.viewer_permission, Some(Permission::Read));
    assert!(info.id.starts_with("R_"));
    assert_eq!(info.database_id, Some(900001));
    assert_eq!(gh.variables(1), json!({"owner": "acme", "name": "widgets"}));
}

fn upload(name: &str, bytes: &[u8]) -> UploadAttachment {
    UploadAttachment {
        repository_database_id: 900001,
        name: name.into(),
        content_type: "image/png".into(),
        bytes: bytes.len() as u64,
    }
}

#[test]
fn w11_posts_the_files_bytes_to_the_upload_host() {
    let mut gh = FakeGh::new();
    gh.ok("w11_upload.http");
    let bytes = b"\x89PNG\r\n\x1a\nsynthetic";
    let uploaded = gh
        .client()
        .upload_attachment(&upload("Screen Shot.png", bytes), bytes)
        .unwrap();
    assert_eq!(
        uploaded.url,
        "https://github.com/user-attachments/assets/0b5e2c1d-3f4a-4b6c-8d7e-9f0a1b2c3d4e"
    );
    assert_eq!(
        gh.args(1),
        [
            "api",
            "--include",
            "--method",
            "POST",
            "--header",
            "Content-Type: application/octet-stream",
            "--header",
            &format!("Content-Length: {}", bytes.len()),
            "--input",
            "-",
            "https://uploads.github.com/user-attachments/assets?name=Screen+Shot.png&content_type=image%2Fpng&repository_id=900001",
        ]
    );
    assert_eq!(fs::read(gh.path("req-1.stdin")).unwrap(), bytes);
}

#[test]
fn w11_refused_is_not_found_and_nothing_is_sent_for_a_bad_request() {
    let mut gh = FakeGh::new();
    gh.failed("w11_not_found.http", "Not Found (HTTP 404)");
    let bytes = b"synthetic";
    let err = gh
        .client()
        .upload_attachment(&upload("shot.png", bytes), bytes)
        .unwrap_err();
    assert!(matches!(err, Error::NotFound { .. }), "{err:?}");
    // Described as something other than what's given: refused before gh runs.
    let err = gh
        .client()
        .upload_attachment(&upload("shot.png", b"other size"), bytes)
        .unwrap_err();
    assert!(matches!(err, Error::InvalidInput(_)), "{err:?}");
    assert_eq!(gh.calls(), 1);
}

#[test]
fn r2_repository_not_found() {
    let mut gh = FakeGh::new();
    gh.failed(
        "r2_not_found.http",
        "Could not resolve to a Repository with the name 'acme/missing'.",
    );
    let err = gh
        .client()
        .repository(&RepoRef::new("acme", "missing"))
        .unwrap_err();
    assert!(
        matches!(&err, Error::NotFound { message } if message.contains("acme/missing")),
        "{err:?}"
    );
}

#[test]
fn r3_follows_cursors_and_feeds_stack_trees() {
    let mut gh = FakeGh::new();
    gh.ok("r3_page1.http").ok("r3_page2.http");
    let prs = gh.client().open_pull_requests(&repo()).unwrap();
    assert_eq!(gh.calls(), 2);
    assert_eq!(gh.variables(1)["after"], Value::Null);
    let cursor = read_fixture("r3_page1.http");
    let first_cursor: Value = serde_json::from_str(cursor.split("\n\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        gh.variables(2)["after"],
        first_cursor["data"]["repository"]["pullRequests"]["pageInfo"]["endCursor"]
    );
    assert_eq!(prs.len(), 5);
    // Every summary asks where the PR stands with its reviewers. (Recorded before it did:
    // waiting; #101's base branch requires another approval.)
    let query = gh.body(1)["query"].as_str().unwrap_or_default().to_owned();
    assert!(query.contains("reviewDecision") && query.contains("latestOpinionatedReviews"));
    assert!(
        query.contains(
            "nodes { state author { __typename login avatarUrl(size: 64) ... on User { name } } }"
        ),
        "{query}"
    );
    assert!(
        query.contains("additions deletions changedFiles mergeable"),
        "{query}"
    );
    let first = &prs[0];
    // GitHub wants more reviews (REVIEW_REQUIRED) and a reviewer asked for changes: what the
    // reviewers said shows, and that more is required is kept apart (story 221).
    assert_eq!(first.review_status, ReviewStatus::ChangesRequested);
    assert!(first.review_required);
    assert!(
        prs[1..]
            .iter()
            .all(|pr| pr.review_status == ReviewStatus::Waiting && !pr.review_required)
    );

    assert_eq!(first.state, PrState::Open);
    assert_eq!(first.head_ref_oid.len(), 40);
    assert!(first.author.is_some());
    assert!(prs.iter().any(|p| p.is_draft));

    // Authors (with their profile name) and assignees come with their 64-pixel avatars.
    let query = gh.body(1)["query"].as_str().unwrap().to_owned();
    assert!(
        query.contains("author { __typename login avatarUrl(size: 64) ... on User { name } }"),
        "{query}"
    );
    assert!(
        query.contains("assignees(first: 10) { nodes { login name avatarUrl(size: 64) } }"),
        "{query}"
    );
    assert_eq!(
        first.author_avatar_url.as_deref(),
        Some("https://avatars.githubusercontent.com/in/91028?s=64&v=4")
    );
    assert_eq!(
        first.assignees,
        vec![
            Assignee {
                login: "dev-1".into(),
                name: Some("Dev One".into()),
                avatar_url: Some("https://avatars.githubusercontent.com/u/9000413?s=64&v=4".into()),
            },
            // A blank profile name is no name.
            Assignee {
                login: "dev-2".into(),
                name: None,
                avatar_url: Some("https://avatars.githubusercontent.com/u/9000414?s=64&v=4".into()),
            },
        ]
    );

    // Each reviewer's latest verdict, with who gave it (a deleted account's counts for the status
    // but names nobody); the size and whether it merges cleanly. Responses recorded before the
    // list asked for those read as none, zeros and unknown.
    assert_eq!(
        first.latest_reviews,
        [ReviewVerdict {
            login: "dev-2".into(),
            name: Some("Dev Two".into()),
            avatar_url: Some("https://avatars.githubusercontent.com/u/9000414?s=64&v=4".into()),
            state: ReviewState::Approved,
        }]
    );
    assert_eq!(
        (
            first.additions,
            first.deletions,
            first.changed_files,
            first.mergeable
        ),
        (120, 14, 5, Mergeable::Conflicting)
    );
    let second = &prs[1];
    assert!(second.latest_reviews.is_empty());
    assert_eq!(
        (second.additions, second.changed_files, second.mergeable),
        (0, 0, Mergeable::Unknown)
    );
    let assigned: Vec<(u64, Vec<&str>)> = prs
        .iter()
        .map(|p| {
            let logins = p.assignees.iter().map(|a| a.login.as_str()).collect();
            (p.number, logins)
        })
        .collect();
    assert_eq!(
        assigned,
        [
            (101, vec!["dev-1", "dev-2"]),
            (102, vec![]),
            (103, vec!["dev-5"]),
            (151, vec![]),
            (152, vec!["dev-1"]),
        ]
    );

    // The fixture stacks page 1's second PR on the first one's head branch.
    let trees = build_stack_trees(&prs);
    let stacked = trees
        .iter()
        .find(|t| t.root.number == prs[0].number)
        .unwrap();
    assert_eq!(stacked.root.children.len(), 1);
    assert_eq!(stacked.root.children[0].number, prs[1].number);
    assert_eq!(trees.len(), 4);
}

#[test]
fn r4_search_includes_team_requests_and_skips_non_prs() {
    let mut gh = FakeGh::new();
    gh.ok("r4_search.http");
    let prs = gh
        .client()
        .search_pull_requests(&repo(), SearchFilter::ReviewRequested)
        .unwrap();
    assert_eq!(
        gh.variables(1)["query"],
        "repo:acme/widgets is:pr is:open review-requested:@me"
    );
    assert_eq!(prs.len(), 2);
    assert_eq!(
        prs[0].review_requests,
        vec![RequestedReviewer::Team {
            organization: "acme".into(),
            slug: "reviewers".into()
        }]
    );
    assert_eq!(
        prs[1].review_requests,
        vec![
            RequestedReviewer::User {
                login: "dev-viewer".into()
            },
            RequestedReviewer::Bot {
                login: "review-bot".into()
            }
        ]
    );
}

#[test]
fn r4_qualifiers() {
    assert_eq!(
        SearchFilter::ReviewRequested.qualifier(),
        "review-requested:@me"
    );
    assert_eq!(SearchFilter::InvolvesMe.qualifier(), "involves:@me");
    assert_eq!(SearchFilter::Mine.qualifier(), "author:@me");
}

#[test]
fn r5_one_aliased_query_keeps_partial_results() {
    let mut gh = FakeGh::new();
    gh.failed(
        "r5_poll_partial.http",
        "Could not resolve to a Repository with the name 'acme/missing'.",
    );
    let prs = [
        pr(),
        repo().pr(102),
        repo().pr(9999),
        PrRef::new("acme", "missing", 1),
    ];
    let polled = gh.client().poll_pull_requests(&prs).unwrap();
    assert_eq!(gh.calls(), 1);
    assert_eq!(polled.iter().map(|p| p.pr.clone()).collect::<Vec<_>>(), prs);
    assert_eq!(
        polled
            .iter()
            .map(|p| p.snapshot.is_some())
            .collect::<Vec<_>>(),
        [true, true, false, false]
    );

    let snap = polled[0].snapshot.as_ref().unwrap();
    assert_eq!(snap.state, PrState::Merged);
    assert!(snap.merged_at.is_some());
    assert!(snap.counts.review_threads > 0 && snap.counts.reviews > 0);

    let body = gh.body(1);
    let query = body["query"].as_str().unwrap();
    for i in 0..4 {
        assert!(
            query.contains(&format!("pr{i}: repository(owner: $o{i}, name: $r{i})")),
            "{query}"
        );
    }
    assert_eq!(body["variables"]["n2"], json!(9999));
    assert_eq!(body["variables"]["r3"], json!("missing"));
}

#[test]
fn r5_splits_large_polls_and_handles_all_missing() {
    let mut gh = FakeGh::new();
    let total = queries::MAX_ALIASES + 2;
    let page = |range: std::ops::Range<usize>| {
        let data: serde_json::Map<String, Value> = range
            .enumerate()
            .map(|(i, n)| {
                (
                    queries::alias(i),
                    json!({"pullRequest": {
                        "id": format!("PR_{n}"), "state": "OPEN", "isDraft": false,
                        "headRefName": "feature", "headRefOid": "c0ffee01000000000000000000000000000000001",
                        "baseRefName": "main", "baseRefOid": "c0ffee02000000000000000000000000000000002",
                        "updatedAt": "2030-01-01T00:00:00Z", "mergedAt": null, "closedAt": null,
                        "totalCommentsCount": 0, "comments": {"totalCount": 0},
                        "reviews": {"totalCount": 0}, "reviewThreads": {"totalCount": 0}
                    }}),
                )
            })
            .collect();
        format!(
            "HTTP/2.0 200 OK\nContent-Type: application/json\n\n{}",
            json!({ "data": data })
        )
    };
    gh.raw(&page(0..queries::MAX_ALIASES), "", 0)
        .raw(&page(queries::MAX_ALIASES..total), "", 0);
    let prs: Vec<_> = (0..total as u64).map(|n| repo().pr(n + 1)).collect();
    let polled = gh.client().poll_pull_requests(&prs).unwrap();
    assert_eq!(gh.calls(), 2);
    assert_eq!(polled.len(), total);
    assert_eq!(
        polled[total - 1].snapshot.as_ref().unwrap().id,
        format!("PR_{}", total - 1)
    );

    // Every alias missing: the transport sees no usable data and reports NOT_FOUND.
    let mut gh = FakeGh::new();
    gh.failed("r2_not_found.http", "not found");
    let polled = gh
        .client()
        .poll_pull_requests(&[PrRef::new("acme", "missing", 1)])
        .unwrap();
    assert_eq!(polled[0].snapshot, None);

    // Nothing to poll: no gh call at all.
    let gh = FakeGh::new();
    assert!(gh.client().poll_pull_requests(&[]).unwrap().is_empty());
    assert_eq!(gh.calls(), 0);
}

#[test]
fn r6_details() {
    let mut gh = FakeGh::new();
    gh.ok("r6_details.http");
    let d = gh.client().pull_request_details(&pr()).unwrap();
    assert_eq!(
        gh.variables(1),
        json!({"owner": "acme", "name": "widgets", "number": 101})
    );
    assert!(d.body.starts_with("Synthetic comment"));
    assert_eq!(d.summary.state, PrState::Merged);
    // Recorded before assignees were part of the shared fragment: missing fields are empty.
    assert!(d.summary.assignees.is_empty());
    assert!(!d.labels.is_empty());
    assert!(d.head_repository.is_some());
    assert!(d.merged_at.is_some());
    // Recorded before the review fields were asked for: waiting.
    assert_eq!(d.review_status, ReviewStatus::Waiting);
    // Recorded before the author's name was asked for: none.
    assert_eq!(d.summary.author_name, None);
}

/// Synthetic: a repository without required reviews (`reviewDecision` null), two approvals.
#[test]
fn r6_review_status_comes_from_latest_reviews_without_a_decision() {
    let mut gh = FakeGh::new();
    gh.ok("r6_details_reviews.http");
    let d = gh.client().pull_request_details(&pr()).unwrap();
    let query = gh.body(1)["query"].as_str().unwrap_or_default().to_owned();
    assert!(query.contains("reviewDecision"));
    assert!(query.contains("latestOpinionatedReviews"));
    assert_eq!(d.review_status, ReviewStatus::Approved);
    // The author's profile name (users only).
    assert!(query.contains("... on User { name }"));
    assert_eq!(d.summary.author_name.as_deref(), Some("Dev Five"));
}

#[test]
fn review_status_follows_the_decision_else_the_latest_reviews() {
    use ReviewState::*;
    let status = |decision: Option<&str>, latest: &[ReviewState]| {
        ReviewStatus::from_github(decision, latest.iter().copied())
    };
    assert_eq!(
        status(Some("APPROVED"), &[ChangesRequested]),
        ReviewStatus::Approved
    );
    assert_eq!(
        status(Some("CHANGES_REQUESTED"), &[]),
        ReviewStatus::ChangesRequested
    );
    // Branch protection wants more (another approval, a code owner's, one after the latest
    // push): what the reviewers said still shows (story 221).
    assert_eq!(
        status(Some("REVIEW_REQUIRED"), &[Approved]),
        ReviewStatus::Approved
    );
    assert_eq!(
        status(Some("REVIEW_REQUIRED"), &[Approved, ChangesRequested]),
        ReviewStatus::ChangesRequested
    );
    assert_eq!(status(Some("REVIEW_REQUIRED"), &[]), ReviewStatus::Waiting);
    assert_eq!(status(None, &[]), ReviewStatus::Waiting);
    assert_eq!(status(None, &[Approved, Approved]), ReviewStatus::Approved);
    assert_eq!(
        status(None, &[Approved, ChangesRequested]),
        ReviewStatus::ChangesRequested
    );
}

#[test]
fn r7_threads_follow_both_levels_of_pagination() {
    let mut gh = FakeGh::new();
    gh.ok("r7_threads_page1.http")
        .ok("r7_threads_page2.http")
        .ok("r7_thread_comments_page2.http");
    let threads = gh.client().review_threads(&pr()).unwrap();
    assert_eq!(gh.calls(), 3);
    assert_eq!(gh.variables(2)["after"], "Y3Vyc29yOnRocmVhZHMtMQ==");
    assert_eq!(threads.len(), 4);

    // Thread 1: first comment on page 1, the reply fetched through node(id:).
    let t = &threads[0];
    assert_eq!(
        gh.variables(3),
        json!({"id": t.id, "after": "Y3Vyc29yOmNvbW1lbnRzLTE="})
    );
    assert!(
        gh.body(3)["query"]
            .as_str()
            .unwrap()
            .contains("... on PullRequestReviewThread")
    );
    assert_eq!(t.comments.len(), 2);
    assert!(t.id.starts_with("PRRT_"));
    assert_eq!(t.subject, ThreadSubject::Line);
    assert!(t.is_outdated && t.is_resolved);
    assert_eq!(
        (t.line, t.original_line, t.original_start_line),
        (None, Some(85), Some(84))
    );
    assert_eq!(
        (t.diff_side, t.start_diff_side),
        (DiffSide::Right, Some(DiffSide::Right))
    );
    let bot = t.comments[0].author.as_ref().unwrap();
    assert!(bot.is_bot, "__typename Bot marks a bot");
    assert!(!t.comments[1].author.as_ref().unwrap().is_bot);
    assert_eq!(
        t.comments[1].reply_to_id.as_deref(),
        Some(t.comments[0].id.as_str())
    );
    assert_eq!(t.comments[0].state, CommentState::Submitted);
    assert!(t.original_commit_oid().is_some());
    assert!(
        t.comments[0]
            .review_id
            .as_deref()
            .is_some_and(|r| r.starts_with("PRR_"))
    );

    // Current line positions on a thread that isn't outdated.
    assert_eq!(
        (threads[1].line, threads[1].start_line),
        (Some(205), Some(204))
    );
    // The file-level thread.
    assert_eq!(threads[2].subject, ThreadSubject::File);
    assert_eq!(threads[2].line, None);
    // Page 2's thread, three comments.
    assert_eq!(threads[3].comments.len(), 3);
}

#[test]
fn r8_reviews_with_bot_flag() {
    let mut gh = FakeGh::new();
    gh.ok("r8_reviews.http");
    let reviews = gh.client().reviews(&pr()).unwrap();
    assert_eq!(reviews.len(), 4);
    assert!(reviews[0].author.as_ref().unwrap().is_bot);
    assert!(
        reviews
            .iter()
            .all(|r| r.commit_oid.is_some() && r.submitted_at.is_some())
    );
    assert!(reviews.iter().any(|r| r.state == ReviewState::Commented));
}

#[test]
fn r9_conversation_comments() {
    let mut gh = FakeGh::new();
    gh.ok("r9_comments.http");
    let comments = gh.client().conversation_comments(&pr()).unwrap();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].id.starts_with("IC_"));
    assert!(comments[0].url.contains("#issuecomment-"));
}

#[test]
fn r10_no_pending_review_makes_one_call() {
    let mut gh = FakeGh::new();
    gh.ok("r10_no_pending.http");
    assert_eq!(gh.client().pending_review(&pr()).unwrap(), None);
    assert_eq!(gh.calls(), 1);
}

#[test]
fn r10_pending_review_with_its_threads_and_replies() {
    let mut gh = FakeGh::new();
    gh.ok("r10_pending.http").ok("r10_threads.http");
    let pending = gh.client().pending_review(&pr()).unwrap().unwrap();
    assert_eq!(pending.id, "PRR_kwDOsynthP001");
    assert_eq!(
        pending.commit_oid.as_deref(),
        Some("c0ffee99000000000000000000000000000000009")
    );
    // The untouched thread is dropped; the existing thread with a pending reply and the new
    // pending thread remain.
    assert_eq!(pending.threads.len(), 2);

    let new: Vec<_> = pending.new_threads().collect();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].diff_side, DiffSide::Left);
    assert_eq!((new[0].start_line, new[0].line), (Some(10), Some(12)));
    assert_eq!(new[0].comments[0].state, CommentState::Pending);

    let replies: Vec<_> = pending.replies().collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].1.body, "Pending reply from the website.");
    assert_eq!(
        replies[0].1.reply_to_id.as_deref(),
        Some(replies[0].0.comments[0].id.as_str())
    );
}

#[test]
fn r11_ci_rollups_in_request_order() {
    let mut gh = FakeGh::new();
    gh.failed(
        "r11_ci_partial.http",
        "Could not resolve to a PullRequest with the number of 9999.",
    );
    let statuses = gh.client().ci_status(&[pr(), repo().pr(9999)]).unwrap();
    let rollup = statuses[0].rollup.as_ref().unwrap();
    assert_eq!(rollup.state, CiState::Success);
    assert!(rollup.counts.total > 0);
    assert_eq!(
        rollup.counts.total,
        rollup.counts.succeeded
            + rollup.counts.failed
            + rollup.counts.pending
            + rollup.counts.neutral
    );
    assert_eq!(
        statuses[1],
        CiStatus {
            pr: repo().pr(9999),
            head_oid: None,
            rollup: None
        }
    );
}

#[test]
fn r12_assignable_users_follow_cursors() {
    let mut gh = FakeGh::new();
    gh.ok("r12_page1.http").ok("r12_page2.http");
    let users = gh.client().assignable_users(&repo()).unwrap();
    assert_eq!(gh.calls(), 2);
    assert_eq!(gh.variables(1)["after"], Value::Null);
    assert_eq!(gh.variables(2)["after"], "Y3Vyc29yOnN5bnRoLWExMg==");
    let logins: Vec<_> = users.iter().map(|u| u.login.as_str()).collect();
    assert_eq!(logins, ["dev-1", "dev-2", "dev-3"]);
    assert!(users.iter().all(|u| u.id.starts_with("U_")));
    assert_eq!(users[0].name.as_deref(), Some("Synthetic Developer"));
    // Blank and missing names both read as no name.
    assert_eq!(
        (users[1].name.as_ref(), users[2].name.as_ref()),
        (None, None)
    );
    assert!(users[0].avatar_url.as_deref().unwrap().contains("s=64"));
}

const R13_GONE: &str = "Could not resolve to a node with the global id of 'IC_kwDOsynthGONE'";

fn r13_subjects() -> Vec<String> {
    [
        "IC_kwDOsynthC001",
        "PRR_kwDOsynthR002",
        "IC_kwDOsynthGONE",
        "PRRC_kwDOsynthT004",
        "PR_kwDOsynthP101",
    ]
    .map(String::from)
    .into()
}

#[test]
fn r13_signed_links_from_rendered_bodies_skipping_deleted_subjects() {
    let mut gh = FakeGh::new();
    gh.failed("r13_attachment_links.http", R13_GONE);
    let subjects = r13_subjects();
    let links = gh.client().attachment_links(&subjects).unwrap();
    assert_eq!(gh.calls(), 1);
    assert_eq!(gh.variables(1), json!({ "ids": subjects }));
    let query = gh.body(1)["query"].as_str().unwrap().to_owned();
    for fragment in [
        "nodes(ids: $ids)",
        "... on IssueComment { id bodyHTML }",
        "... on PullRequestReview { id bodyHTML }",
        "... on PullRequestReviewComment { id bodyHTML }",
        "... on PullRequest { id bodyHTML }",
    ] {
        assert!(query.contains(fragment), "{fragment}");
    }

    // One link per key: the screenshot shown twice comes once, from where it was first seen; the
    // badge on another host is no attachment.
    let found: Vec<_> = links
        .iter()
        .map(|l| {
            (
                l.subject.as_str(),
                l.key.as_str(),
                l.kind,
                l.extension.as_str(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "IC_kwDOsynthC001",
                "5e1f0c2a-7b3d-4c8e-9a6f-0d2b4e6a8c10",
                AttachmentKind::Image,
                "png"
            ),
            (
                "PRR_kwDOsynthR002",
                "9c8b7a6f-5e4d-4c3b-8a29-1f0e9d8c7b6a",
                AttachmentKind::Video,
                "mov"
            ),
            (
                "PR_kwDOsynthP101",
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                AttachmentKind::Image,
                "svg"
            ),
        ]
    );
    // Attribute escapes are undone, so the signature reaches the host intact.
    assert_eq!(
        links[0].url,
        "https://private-user-images.githubusercontent.com/1000001/700000001-5e1f0c2a-7b3d-4c8e-9a6f-0d2b4e6a8c10.png?jwt=eyJzeW50aGV0aWMiOnRydWV9.c3ludGg.c2lnMQ&v=4"
    );
}

#[test]
fn r13_asks_in_chunks_of_fifty_and_never_for_nothing() {
    let mut gh = FakeGh::new();
    assert!(gh.client().attachment_links(&[]).unwrap().is_empty());
    assert_eq!(gh.calls(), 0);

    gh.failed("r13_attachment_links.http", R13_GONE)
        .failed("r13_attachment_links.http", R13_GONE);
    let mut subjects = r13_subjects();
    subjects.extend((subjects.len()..51).map(|i| format!("IC_kwDOsynthX{i:03}")));
    let links = gh.client().attachment_links(&subjects).unwrap();
    assert_eq!(gh.calls(), 2);
    assert_eq!(gh.variables(1)["ids"].as_array().unwrap().len(), 50);
    assert_eq!(gh.variables(2)["ids"], json!(["IC_kwDOsynthX050"]));
    // Both answers hold the same links; each key still comes once.
    assert_eq!(links.len(), 3);
}

#[test]
fn r13_fails_when_the_query_itself_is_refused() {
    let mut gh = FakeGh::new();
    gh.failed("err_graphql_forbidden.http", "Resource not accessible");
    assert!(matches!(
        gh.client().attachment_links(&r13_subjects()),
        Err(Error::Forbidden { .. })
    ));
}

// -- writes --------------------------------------------------------------------------------------

type Log = Arc<Mutex<Vec<(OperationId, std::result::Result<String, String>)>>>;

fn observed(gh: &FakeGh) -> (Client<GhTransport>, Log) {
    let log: Log = Arc::default();
    let sink = log.clone();
    let observer = move |req: &WriteRequest, outcome: WriteOutcome<'_>| {
        sink.lock().unwrap().push((
            req.operation(),
            outcome.map(str::to_owned).map_err(|e| e.to_string()),
        ));
    };
    (gh.client().with_write_observer(Arc::new(observer)), log)
}

#[test]
fn staged_publish_requests_and_audit_hook() {
    let mut gh = FakeGh::new();
    gh.ok("w1_start_review.http")
        .ok("w2_add_thread.http")
        .ok("w2_add_thread.http")
        .ok("w3_reply.http")
        .ok("w4_submit.http")
        .ok("w7_resolve.http");
    let (client, log) = observed(&gh);

    let review = client
        .start_review(&StartReview {
            pull_request_id: "PR_kwDOsynth0001".into(),
            commit_oid: "c0ffee01".into(),
        })
        .unwrap();
    assert_eq!(review.review_id, "PRR_kwDOsynthW001");
    assert_eq!(
        gh.variables(1),
        json!({"input": {"pullRequestId": "PR_kwDOsynth0001", "commitOID": "c0ffee01"}})
    );

    let range = client
        .add_review_thread(&AddReviewThread {
            review_id: review.review_id.clone(),
            path: "src/lib.rs".into(),
            body: "Range comment".into(),
            anchor: ThreadAnchor::Line {
                line: 12,
                side: DiffSide::Right,
                start: Some(LineStart {
                    line: 10,
                    side: DiffSide::Right,
                }),
            },
        })
        .unwrap();
    assert_eq!(
        range,
        CreatedThread {
            thread_id: "PRRT_kwDOsynthW002".into(),
            comment_id: "PRRC_kwDOsynthW003".into()
        }
    );
    assert_eq!(
        gh.variables(2),
        json!({"input": {
            "pullRequestReviewId": "PRR_kwDOsynthW001", "path": "src/lib.rs", "body": "Range comment",
            "subjectType": "LINE", "line": 12, "side": "RIGHT", "startLine": 10, "startSide": "RIGHT"
        }})
    );

    client
        .add_review_thread(&AddReviewThread {
            review_id: review.review_id.clone(),
            path: "docs/guide.md".into(),
            body: "File comment".into(),
            anchor: ThreadAnchor::File,
        })
        .unwrap();
    assert_eq!(
        gh.variables(3),
        json!({"input": {"pullRequestReviewId": "PRR_kwDOsynthW001", "path": "docs/guide.md", "body": "File comment", "subjectType": "FILE"}})
    );

    client
        .add_review_reply(&AddReviewReply {
            review_id: review.review_id.clone(),
            thread_id: "PRRT_existing".into(),
            body: "Queued reply".into(),
        })
        .unwrap();
    assert_eq!(
        gh.variables(4),
        json!({"input": {"pullRequestReviewId": "PRR_kwDOsynthW001", "pullRequestReviewThreadId": "PRRT_existing", "body": "Queued reply"}})
    );

    let submitted = client
        .submit_review(&SubmitReview {
            review_id: review.review_id.clone(),
            event: ReviewEvent::Comment,
            body: "Summary".into(),
        })
        .unwrap();
    assert_eq!(submitted.state, ReviewState::Commented);
    assert_eq!(
        gh.variables(5),
        json!({"input": {"pullRequestReviewId": "PRR_kwDOsynthW001", "event": "COMMENT", "body": "Summary"}})
    );

    let resolved = client
        .set_thread_resolved(&SetThreadResolved {
            thread_id: "PRRT_kwDOsynthW002".into(),
            resolved: true,
        })
        .unwrap();
    assert!(resolved.is_resolved);
    assert!(
        gh.body(6)["query"]
            .as_str()
            .unwrap()
            .contains("resolveReviewThread(input: $input)")
    );

    let ops: Vec<_> = log.lock().unwrap().iter().map(|(op, _)| *op).collect();
    use OperationId::*;
    assert_eq!(ops, [W1, W2, W2, W3, W4, W7]);
    assert_eq!(log.lock().unwrap()[0].1, Ok("PRR_kwDOsynthW001".to_owned()));
}

#[test]
fn equal_start_and_end_line_is_sent_as_a_single_line_thread() {
    let mut gh = FakeGh::new();
    gh.ok("w2_add_thread.http");
    gh.client()
        .add_review_thread(&AddReviewThread {
            review_id: "PRR_1".into(),
            path: "a.rs".into(),
            body: "b".into(),
            anchor: ThreadAnchor::Line {
                line: 7,
                side: DiffSide::Left,
                start: Some(LineStart {
                    line: 7,
                    side: DiffSide::Left,
                }),
            },
        })
        .unwrap();
    let input = &gh.variables(1)["input"];
    assert_eq!(
        (input["line"].clone(), input["side"].clone()),
        (json!(7), json!("LEFT"))
    );
    assert!(input.get("startLine").is_none());
}

#[test]
fn immediate_writes_and_rollback() {
    let mut gh = FakeGh::new();
    gh.ok("w3_reply.http")
        .ok("w7_unresolve.http")
        .ok("w8_comment.http")
        .ok("w5_delete.http");
    let (client, log) = observed(&gh);

    let reply = client
        .reply_now(&ReplyNow {
            thread_id: "PRRT_1".into(),
            body: "Thanks!".into(),
        })
        .unwrap();
    assert_eq!(reply.comment_id, "PRRC_kwDOsynthW004");
    assert_eq!(
        gh.variables(1),
        json!({"input": {"pullRequestReviewThreadId": "PRRT_1", "body": "Thanks!"}})
    );

    let r = client
        .set_thread_resolved(&SetThreadResolved {
            thread_id: "PRRT_kwDOsynthW002".into(),
            resolved: false,
        })
        .unwrap();
    assert!(!r.is_resolved);
    assert!(
        gh.body(2)["query"]
            .as_str()
            .unwrap()
            .contains("unresolveReviewThread")
    );

    let c = client
        .add_pr_comment(&AddPrComment {
            pull_request_id: "PR_1".into(),
            body: "Top-level".into(),
        })
        .unwrap();
    assert_eq!(c.comment_id, "IC_kwDOsynthW005");
    assert_eq!(
        gh.variables(3),
        json!({"input": {"subjectId": "PR_1", "body": "Top-level"}})
    );

    client
        .delete_review(&DeleteReview {
            review_id: "PRR_kwDOsynthW001".into(),
        })
        .unwrap();
    assert_eq!(
        gh.variables(4),
        json!({"input": {"pullRequestReviewId": "PRR_kwDOsynthW001"}})
    );

    let ops: Vec<_> = log.lock().unwrap().iter().map(|(op, _)| *op).collect();
    use OperationId::*;
    assert_eq!(ops, [W6, W7, W8, W5]);
}

#[test]
fn w9_assign_and_unassign() {
    let mut gh = FakeGh::new();
    gh.ok("w9_assign.http").ok("w9_unassign.http");
    let (client, log) = observed(&gh);
    let input = |assigned| SetAssigned {
        pull_request_id: "PR_kwDOsynthP101".into(),
        user_id: "U_kwDOsynthA003".into(),
        login: "dev-3".into(),
        assigned,
    };

    let assigned = client.set_assigned(&input(true)).unwrap();
    assert_eq!(assigned.pull_request_id, "PR_kwDOsynthP101");
    let logins: Vec<_> = assigned
        .assignees
        .iter()
        .map(|a| a.login.as_str())
        .collect();
    assert_eq!(logins, ["dev-1", "dev-3"]);
    assert!(
        gh.body(1)["query"]
            .as_str()
            .unwrap()
            .contains("addAssigneesToAssignable")
    );
    // The login is only for the audit log.
    assert_eq!(
        gh.variables(1),
        json!({"input": {"assignableId": "PR_kwDOsynthP101", "assigneeIds": ["U_kwDOsynthA003"]}})
    );

    let unassigned = client.set_assigned(&input(false)).unwrap();
    assert!(unassigned.assignees.is_empty());
    assert!(
        gh.body(2)["query"]
            .as_str()
            .unwrap()
            .contains("removeAssigneesFromAssignable")
    );

    let ops: Vec<_> = log.lock().unwrap().iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, [OperationId::W9, OperationId::W9]);
}

/// Synthetic: reacting 👍 to a conversation comment, then taking it back.
#[test]
fn w10_react_and_take_back() {
    let mut gh = FakeGh::new();
    gh.ok("w10_add_reaction.http")
        .ok("w10_remove_reaction.http");
    let (client, log) = observed(&gh);
    let input = |reacted| SetReaction {
        subject_id: "IC_kwDOsynthC001".into(),
        content: ReactionContent::ThumbsUp,
        reacted,
    };

    let added = client.set_reaction(&input(true)).unwrap();
    assert_eq!(added.subject_id, "IC_kwDOsynthC001");
    // Kinds nobody left are dropped.
    assert_eq!(
        added.reactions,
        [
            Reaction {
                content: ReactionContent::ThumbsUp,
                count: 2,
                viewer_reacted: true
            },
            Reaction {
                content: ReactionContent::Heart,
                count: 1,
                viewer_reacted: false
            },
        ]
    );
    assert!(
        gh.body(1)["query"]
            .as_str()
            .unwrap()
            .contains("addReaction")
    );
    assert_eq!(
        gh.variables(1),
        json!({"input": {"subjectId": "IC_kwDOsynthC001", "content": "THUMBS_UP"}})
    );

    let removed = client.set_reaction(&input(false)).unwrap();
    assert!(
        gh.body(2)["query"]
            .as_str()
            .unwrap()
            .contains("removeReaction")
    );
    assert_eq!(removed.reactions[0].count, 1);
    assert!(!removed.reactions[0].viewer_reacted);

    let ops: Vec<_> = log.lock().unwrap().iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, [OperationId::W10, OperationId::W10]);
}

#[test]
fn comment_reads_ask_for_reactions() {
    for query in [
        queries::REVIEW_THREADS,
        queries::THREAD_COMMENTS,
        queries::REVIEWS,
        queries::CONVERSATION_COMMENTS,
    ] {
        assert!(query.contains("reactionGroups"), "{query}");
    }
}

#[test]
fn rejected_mutation_is_reported_to_caller_and_hook() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_unprocessable_mutation.http",
        "User can only have one pending review per pull request",
    );
    let (client, log) = observed(&gh);
    let err = client
        .start_review(&StartReview {
            pull_request_id: "PR_1".into(),
            commit_oid: "c0ffee".into(),
        })
        .unwrap_err();
    match &err {
        Error::GraphQl { errors, .. } => assert!(errors[0].is_kind("UNPROCESSABLE")),
        other => panic!("{other:?}"),
    }
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 1);
    assert!(
        log[0]
            .1
            .as_ref()
            .unwrap_err()
            .contains("one pending review")
    );
}

#[test]
fn invalid_writes_never_reach_gh() {
    let gh = FakeGh::new();
    let (client, log) = observed(&gh);
    let err = client
        .add_review_thread(&AddReviewThread {
            review_id: "PRR_1".into(),
            path: "a.rs".into(),
            body: "  ".into(),
            anchor: ThreadAnchor::File,
        })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidInput(_)));
    let err = client
        .add_review_thread(&AddReviewThread {
            review_id: "PRR_1".into(),
            path: "a.rs".into(),
            body: "x".into(),
            anchor: ThreadAnchor::Line {
                line: 3,
                side: DiffSide::Right,
                start: Some(LineStart {
                    line: 5,
                    side: DiffSide::Right,
                }),
            },
        })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidInput(_)));
    let err = client
        .set_assigned(&SetAssigned {
            pull_request_id: "PR_1".into(),
            user_id: " ".into(),
            login: "dev-1".into(),
            assigned: true,
        })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidInput(_)));
    assert_eq!(gh.calls(), 0);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn malformed_mutation_payload() {
    let mut gh = FakeGh::new();
    gh.ok("w2_no_thread.http");
    let err = gh
        .client()
        .add_review_thread(&AddReviewThread {
            review_id: "PRR_1".into(),
            path: "a.rs".into(),
            body: "b".into(),
            anchor: ThreadAnchor::File,
        })
        .unwrap_err();
    assert!(matches!(err, Error::Malformed(_)), "{err:?}");
}

// -- error mapping -------------------------------------------------------------------------------

fn viewer_error(gh: &mut FakeGh) -> Error {
    gh.client().viewer().unwrap_err()
}

#[test]
fn gh_missing_from_path() {
    let empty = tempfile::tempdir().unwrap();
    let client = Client::new(GhTransport::with_path(empty.path()));
    assert_eq!(client.viewer().unwrap_err(), Error::GhMissing);
}

#[test]
fn not_logged_in() {
    let mut gh = FakeGh::new();
    gh.raw(
        "",
        "To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n",
        4,
    );
    let err = viewer_error(&mut gh);
    assert!(
        matches!(&err, Error::NotAuthenticated { message } if message.contains("gh auth login")),
        "{err:?}"
    );
}

#[test]
fn bad_credentials() {
    let mut gh = FakeGh::new();
    gh.failed("err_bad_credentials.http", "Bad credentials (HTTP 401)");
    assert!(matches!(
        viewer_error(&mut gh),
        Error::NotAuthenticated { .. }
    ));
}

#[test]
fn graphql_rate_limit() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_graphql_rate_limited.http",
        "API rate limit exceeded for user ID 1000001.",
    );
    let err = viewer_error(&mut gh);
    assert_eq!(
        err,
        Error::RateLimited {
            message: "API rate limit exceeded for user ID 1000001.".into(),
            retry_after_secs: None,
            reset_at: Some(1_893_456_000),
        }
    );
    assert!(err.is_retryable());
}

#[test]
fn secondary_rate_limit() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_secondary_rate_limit.http",
        "You have exceeded a secondary rate limit. (HTTP 403)",
    );
    assert!(matches!(
        viewer_error(&mut gh),
        Error::RateLimited {
            retry_after_secs: Some(60),
            ..
        }
    ));
}

#[test]
fn forbidden_with_missing_permission() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_forbidden_permission.http",
        "Resource not accessible by personal access token (HTTP 403)",
    );
    let err = viewer_error(&mut gh);
    assert_eq!(
        err,
        Error::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: Some("pull_requests=read".into()),
        }
    );
}

#[test]
fn graphql_forbidden_and_missing_scope() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_graphql_forbidden.http",
        "Resource not accessible by personal access token",
    );
    gh.failed(
        "err_insufficient_scopes.http",
        "Your token has not been granted the required scopes",
    );
    let client = gh.client();
    assert!(matches!(
        client.repository(&repo()),
        Err(Error::Forbidden { .. })
    ));
    assert!(
        matches!(client.open_pull_requests(&repo()), Err(Error::Forbidden { message, .. }) if message.contains("read:org"))
    );
}

#[test]
fn rest_not_found() {
    let mut gh = FakeGh::new();
    gh.failed("rest_not_found.http", "Not Found (HTTP 404)");
    assert!(matches!(
        gh.transport().rest(Method::Get, "repos/acme/missing", None),
        Err(Error::NotFound { .. })
    ));
}

#[test]
fn server_errors_are_retryable() {
    let mut gh = FakeGh::new();
    gh.failed("err_bad_gateway.http", "Server Error (HTTP 502)");
    let err = viewer_error(&mut gh);
    assert!(matches!(err, Error::Http { status: 502, .. }));
    assert!(err.is_retryable());
}

#[test]
fn graphql_errors_without_a_specific_type() {
    let mut gh = FakeGh::new();
    gh.failed(
        "err_undefined_field.http",
        "Field 'nope' doesn't exist on type 'Repository'",
    );
    match viewer_error(&mut gh) {
        Error::GraphQl { errors, data: None } => {
            assert_eq!(errors[0].path, ["query", "repository", "nope"])
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn malformed_responses() {
    let mut gh = FakeGh::new();
    gh.ok("err_html_body.http")
        .ok("err_no_data.http")
        .raw("not an http response", "", 0)
        .ok("r9_comments.http");
    let client = gh.client();
    assert!(matches!(client.viewer(), Err(Error::Malformed(_))));
    assert!(matches!(client.viewer(), Err(Error::Malformed(_))));
    assert!(matches!(client.viewer(), Err(Error::Malformed(_))));
    // Valid JSON of the wrong shape.
    assert!(matches!(client.viewer(), Err(Error::Malformed(_))));
}

#[test]
fn offline() {
    let mut gh = FakeGh::new();
    gh.raw(
        "",
        "error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com\n",
        1,
    );
    let err = viewer_error(&mut gh);
    assert!(
        matches!(&err, Error::Offline { message } if message == "error connecting to api.github.com")
    );
    assert!(err.is_offline());
}

#[test]
fn other_gh_failures_keep_stderr() {
    let mut gh = FakeGh::new();
    gh.raw("", "unknown flag: --nope\n", 1);
    assert_eq!(
        viewer_error(&mut gh),
        Error::Gh {
            code: Some(1),
            stderr: "unknown flag: --nope".into()
        }
    );
}

#[test]
fn slow_gh_times_out() {
    let mut gh = FakeGh::new();
    gh.ok("r1_viewer.http").sleep_on_last(5);
    let client = Client::new(gh.transport().timeout(Duration::from_millis(300)));
    assert_eq!(
        client.viewer().unwrap_err(),
        Error::Timeout(Duration::from_millis(300))
    );
}
