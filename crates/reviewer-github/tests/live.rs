//! Opt-in checks of every read query against real GitHub, on the public `cli/cli` repository.
//! They need network and a logged-in `gh`, so they are ignored by default:
//!
//! ```sh
//! cargo test -p reviewer-github --test live -- --ignored --test-threads=1
//! ```
//!
//! `REVIEWER_LIVE_PATH` overrides the PATH used to find `gh` (e.g. to put a recording wrapper
//! in front of it). Nothing here writes to GitHub, and nothing is printed about the account.

use reviewer_github::{
    Client, Error, GhTransport, GitHub, PrRef, RepoRef, SearchFilter, build_stack_trees,
};

fn client() -> Client<GhTransport> {
    Client::gh(std::env::var_os("REVIEWER_LIVE_PATH"))
}

fn cli() -> RepoRef {
    RepoRef::new("cli", "cli")
}

/// A merged PR with multi-comment threads, reviews and a conversation comment.
const PR: u64 = 14717;

#[test]
#[ignore = "network: runs against github.com"]
fn r1_viewer() {
    assert!(!client().viewer().unwrap().login.is_empty());
}

#[test]
#[ignore = "network: runs against github.com"]
fn r2_repository_and_not_found() {
    let info = client().repository(&cli()).unwrap();
    assert_eq!(info.repo, cli());
    assert_eq!(info.default_branch.as_deref(), Some("trunk"));
    assert!(!info.is_private);
    let missing = client().repository(&RepoRef::new("cli", "no-such-repository-zz"));
    assert!(
        matches!(missing, Err(Error::NotFound { .. })),
        "{missing:?}"
    );
}

#[test]
#[ignore = "network: runs against github.com"]
fn r3_open_pull_requests_paginates() {
    let prs = client().open_pull_requests(&cli()).unwrap();
    assert!(!prs.is_empty());
    let mut numbers: Vec<_> = prs.iter().map(|p| p.number).collect();
    numbers.dedup();
    assert_eq!(numbers.len(), prs.len());
    let trees = build_stack_trees(&prs);
    assert!(!trees.is_empty() && trees.iter().all(|t| t.depth() >= 1));
}

#[test]
#[ignore = "network: runs against github.com"]
fn r4_search_filters_run() {
    for filter in [
        SearchFilter::ReviewRequested,
        SearchFilter::InvolvesMe,
        SearchFilter::Mine,
    ] {
        client().search_pull_requests(&cli(), filter).unwrap();
    }
}

#[test]
#[ignore = "network: runs against github.com"]
fn r5_poll_keeps_resolving_aliases() {
    let prs = [
        cli().pr(PR),
        cli().pr(1),
        cli().pr(999_999_999),
        PrRef::new("cli", "no-such-repository-zz", 1),
    ];
    let polled = client().poll_pull_requests(&prs).unwrap();
    let found: Vec<_> = polled.iter().map(|p| p.snapshot.is_some()).collect();
    assert_eq!(found, vec![true, true, false, false]);
    let snap = polled[0].snapshot.as_ref().unwrap();
    assert!(snap.counts.review_threads > 0 && snap.counts.reviews > 0);
    assert_eq!(snap.head_ref_oid.len(), 40);
}

#[test]
#[ignore = "network: runs against github.com"]
fn r6_to_r9_conversation() {
    let gh = client();
    let pr = cli().pr(PR);
    let details = gh.pull_request_details(&pr).unwrap();
    assert_eq!(details.summary.number, PR);
    let threads = gh.review_threads(&pr).unwrap();
    assert!(!threads.is_empty());
    assert!(
        threads
            .iter()
            .all(|t| !t.comments.is_empty() && t.id.starts_with("PRRT_"))
    );
    assert!(threads.iter().any(|t| t.comments.len() > 1));
    let reviews = gh.reviews(&pr).unwrap();
    assert!(!reviews.is_empty());
    gh.conversation_comments(&pr).unwrap();
    assert_eq!(gh.pending_review(&pr).unwrap(), None);
}

#[test]
#[ignore = "network: runs against github.com"]
fn r11_ci_status() {
    let statuses = client()
        .ci_status(&[cli().pr(PR), cli().pr(999_999_999)])
        .unwrap();
    assert!(statuses[0].head_oid.is_some());
    assert!(
        statuses[0]
            .rollup
            .as_ref()
            .is_some_and(|r| r.counts.total > 0)
    );
    assert_eq!(statuses[1].head_oid, None);
}
