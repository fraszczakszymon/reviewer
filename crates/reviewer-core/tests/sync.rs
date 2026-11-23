//! Syncing followed PRs and new revisions, driven through the core service API against real
//! fixture repositories (fetched over a stand-in ssh) and the fake GitHub.

mod support;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reviewer_core::{
    Core, DraftTarget, FollowedPr, FollowedPrId, NewDraft, NewOutboxItem, NewerRevision, PrState,
    RepositoryId, SyncReport, SyncStatus, SyncedPr,
};
use reviewer_github::{OperationId, ReviewState, ReviewStatus};
use reviewer_testkit::{Change, numbered_lines, write};
use support::scenario::Scenario;

/// 2026-01-01T00:00:00Z plus `days`. The fake GitHub's clock starts at 2026-01-01T00:00:00Z and
/// moves a minute per event, so everything it timestamps in a test happens on January 1st.
fn day(days: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_767_225_600 + days * 86_400)
}

/// `day(0)` plus `hours`.
fn hours(hours: u64) -> SystemTime {
    day(0) + Duration::from_secs(hours * 3_600)
}

fn followed_id(repository_id: RepositoryId, number: u64) -> FollowedPrId {
    FollowedPrId {
        repository_id,
        number,
    }
}

/// The refs Reviewer keeps for PR `pr`.
fn refs_of(s: &Scenario, pr: u64) -> Vec<String> {
    s.reviewer_refs()
        .into_iter()
        .filter(|r| r.starts_with(&format!("refs/reviewer/pr/{pr}/")))
        .collect()
}

/// A PR from `feature`, opened on a `main` that moved on since. Returns its number.
fn feature_pr(s: &Scenario) -> u64 {
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![
            write("README.md", "# Fixture\nfeature\n"),
            write("src/lib.py", "print('feature')\n"),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.fx.commit("main", "base moves on", vec![write("CHANGELOG.md", "v1\n")]);
    s.publish_with(pr, |new| new.title("Add the feature").author("alice"));
    pr
}

/// The author pushes a commit with `changes` to the PR: on the origin, and as GitHub reports it.
fn push(s: &Scenario, pr: u64, changes: Vec<Change>) -> String {
    let head = s.fx.push_to_pr(pr, "more work", changes);
    s.github.push(&s.repo.pr(pr), &head);
    head
}

fn updated(id: RepositoryId, number: u64, state: PrState, new_revision: Option<u32>) -> SyncedPr {
    SyncedPr {
        repository_id: id,
        number,
        state,
        new_revision,
    }
}

fn assert_online(report: &SyncReport) {
    assert_eq!(report.status, SyncStatus::Online, "{report:?}");
    assert_eq!(report.message, None);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

fn sync(core: &Core) -> SyncReport {
    core.sync_followed_pull_requests().expect("sync")
}

#[test]
fn a_force_push_records_revision_two_and_revision_one_stays_pinned_and_readable() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let first = core.pinned_revision(id, pr).unwrap();

    // The author rewrites the PR's commit and force-pushes it.
    let amended =
        s.fx.amend_pr(pr, vec![write("src/lib.py", "print('amended')\n")]);
    s.github.push(&s.repo.pr(pr), &amended);
    s.github.clear_log();

    let report = sync(&core);

    assert_online(&report);
    assert_eq!(report.checked, 1);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, Some(2))]);
    assert_eq!(
        s.github.read_operations(),
        [
            OperationId::R5,
            OperationId::R6,
            OperationId::R8,
            OperationId::R9,
            OperationId::R7,
            // Your pending review on the PR, to adopt (ticket 19).
            OperationId::R10
        ]
    );
    assert!(s.github.writes().is_empty());

    // The review stays pinned to revision 1; revision 2 is announced.
    let followed = core.followed_pull_request(id, pr).unwrap();
    assert_eq!(followed.pinned_revision.number, 1);
    assert_eq!(followed.latest_revision, 2);
    assert!(followed.has_new_revision);
    assert_eq!(core.pinned_revision(id, pr).unwrap(), first);

    let revisions = core.pull_request_revisions(id, pr).unwrap();
    let numbers: Vec<u32> = revisions.iter().map(|r| r.number).collect();
    assert_eq!(numbers, [1, 2]);
    assert_eq!(revisions[0].head_oid, first.head.as_str());
    assert_eq!(revisions[1].head_oid, amended);
    assert_eq!(revisions[1].merge_base_oid, first.merge_base.as_str());
    assert_eq!(revisions[1].base_ref_name, "main");
    assert_eq!(core.revision(id, pr, 2).unwrap().head.as_str(), amended);

    let base = s.fx.branch_tip("main");
    assert_eq!(
        s.reviewer_refs(),
        [
            format!("refs/reviewer/pr/{pr}/base {base}"),
            format!("refs/reviewer/pr/{pr}/head {amended}"),
            format!("refs/reviewer/pr/{pr}/rev/1 {}", first.head),
            format!("refs/reviewer/pr/{pr}/rev/2 {amended}"),
        ]
    );

    // Revision 1 stays readable after the force-push, even once the user prunes and git
    // collects garbage: only its revision ref keeps it.
    let clone = s.fx.clone_dir();
    s.fx.user_git(clone, &["fetch", "--quiet", "--prune", "origin"]);
    s.fx.user_git(clone, &["gc", "--quiet", "--prune=now"]);
    let repo = core.open_git_repo(id).unwrap();
    assert_eq!(
        repo.read_file(&first.head, "src/lib.py")
            .unwrap()
            .as_deref(),
        Some(b"print('feature')\n".as_slice())
    );
    assert_eq!(
        repo.read_file(&first.head, "README.md").unwrap().as_deref(),
        Some(b"# Fixture\nfeature\n".as_slice())
    );

    // Syncing again finds nothing new.
    s.github.clear_log();
    let again = sync(&core);
    assert_online(&again);
    assert!(again.updated.is_empty());
    assert_eq!(s.github.read_operations(), [OperationId::R5]);
    assert_eq!(
        core.followed_pull_request(id, pr).unwrap().latest_revision,
        2
    );
}

#[test]
fn a_retarget_records_a_new_revision() {
    let s = Scenario::new();
    let initial = s.fx.branch_tip("main");
    let stack = s.fx.stack(
        "main",
        vec![
            ("a", vec![write("a.txt", "a\n")]),
            ("b", vec![write("b.txt", "b\n")]),
        ],
    );
    for &pr in &stack {
        s.publish(pr);
    }
    let (lower, upper) = (stack[0], stack[1]);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, upper).unwrap();
    let first = core.pinned_revision(id, upper).unwrap();
    assert_eq!(first.merge_base.as_str(), s.fx.branch_tip("a"));

    // The PR below is squash-merged and GitHub retargets the upper one onto main.
    let squash = s.fx.squash_merge_pr(lower);
    s.github.merge(&s.repo.pr(lower));
    s.fx.retarget_pr(upper, "main");
    s.github.retarget(&s.repo.pr(upper), "main", &squash);

    let report = sync(&core);

    assert_online(&report);
    assert_eq!(report.updated, [updated(id, upper, PrState::Open, Some(2))]);
    let revisions = core.pull_request_revisions(id, upper).unwrap();
    assert_eq!(revisions.len(), 2);
    let (pinned, retargeted) = (&revisions[0], &revisions[1]);
    assert_eq!(pinned.base_ref_name, "a");
    assert_eq!(retargeted.base_ref_name, "main");
    assert_eq!(retargeted.head_oid, first.head.as_str(), "no new commits");
    assert_eq!(retargeted.base_oid, squash);
    assert_eq!(retargeted.merge_base_oid, initial);

    let followed = core.followed_pull_request(id, upper).unwrap();
    assert_eq!(followed.base_ref_name, "main");
    assert_eq!(followed.pinned_revision.number, 1);
    assert_eq!(followed.pinned_revision.base_ref_name, "a");
    assert!(followed.has_new_revision);
    assert!(
        s.reviewer_refs()
            .contains(&format!("refs/reviewer/pr/{upper}/base {squash}"))
    );
}

#[test]
fn the_banner_counts_the_files_and_change_blocks_that_differ() {
    let s = Scenario::new();
    let original = numbered_lines("line", 1..=20);
    let with = |changes: &[(u32, &str)]| {
        let mut text = original.clone();
        for (line, replacement) in changes {
            text = text.replace(&format!("line {line}\n"), &format!("{replacement}\n"));
        }
        text
    };
    // A lockfile is a noise file: however many places change, it is one block.
    let lockfile = |version: u32| {
        format!(
            "{{\n  \"name\": \"widgets\",\n  \"version\": \"{version}\",\n{}  \"integrity\": \"sha-{version}\"\n}}\n",
            numbered_lines("  \"dep\":", 1..=10)
        )
    };
    s.fx.commit(
        "main",
        "app",
        vec![
            write("src/app.py", &original),
            write("package-lock.json", lockfile(1)),
        ],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![
            write(
                "src/app.py",
                with(&[(3, "line 3 changed"), (15, "line 15 changed")]),
            ),
            write("package-lock.json", lockfile(2)),
            write("docs/notes.md", "notes\n"),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    assert_eq!(core.newer_revision(id, pr).unwrap(), None);

    // A push that changes one block: line 15 again.
    push(
        &s,
        pr,
        vec![write(
            "src/app.py",
            with(&[(3, "line 3 changed"), (15, "line 15 changed again")]),
        )],
    );
    assert_eq!(
        sync(&core).updated,
        [updated(id, pr, PrState::Open, Some(2))]
    );

    assert_eq!(
        core.newer_revision(id, pr).unwrap(),
        Some(NewerRevision {
            pinned: 1,
            latest: 2,
            changed_files: 1,
            changed_blocks: 1,
            removed_blocks: 1,
        })
    );

    // The lockfile is regenerated: two lines change, but it counts as one block.
    push(&s, pr, vec![write("package-lock.json", lockfile(3))]);
    assert_eq!(
        sync(&core).updated,
        [updated(id, pr, PrState::Open, Some(3))]
    );

    assert_eq!(
        core.newer_revision(id, pr).unwrap(),
        Some(NewerRevision {
            pinned: 1,
            latest: 3,
            changed_files: 2,
            changed_blocks: 2,
            removed_blocks: 2,
        })
    );
    // Still pinned, and it works offline: everything comes from the clone.
    s.set_offline(true);
    assert_eq!(
        core.followed_pull_request(id, pr)
            .unwrap()
            .pinned_revision
            .number,
        1
    );
    assert_eq!(core.newer_revision(id, pr).unwrap().unwrap().latest, 3);
}

#[test]
fn nothing_is_fetched_when_nothing_changed() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    let before = core.follow_pull_request(id, pr).unwrap();
    let refs = s.reviewer_refs();
    // The base branch moves on the origin, but GitHub still reports the PR as it was.
    s.fx.commit("main", "unrelated", vec![write("other.txt", "other\n")]);
    s.github.clear_log();

    let report = core.sync_followed_pull_requests_at(day(30)).unwrap();

    assert_online(&report);
    assert_eq!(report.checked, 1);
    assert!(report.updated.is_empty());
    assert_eq!(s.github.read_operations(), [OperationId::R5]);
    assert_eq!(s.github.reads()[0].target, format!("acme/widgets#{pr}"));
    assert_eq!(s.reviewer_refs(), refs);
    let after = core.followed_pull_request(id, pr).unwrap();
    assert_eq!(after.last_synced_at, "2026-01-31T00:00:00.000Z");
    assert_eq!(
        report.last_synced_at.as_deref(),
        Some("2026-01-31T00:00:00.000Z")
    );
    assert_eq!(
        FollowedPr {
            last_synced_at: before.last_synced_at.clone(),
            ..after
        },
        before
    );

    // Only the description changed: the details are reloaded (R6), but no git objects.
    s.github.set_body(&s.repo.pr(pr), "Now with a description.");
    s.github.clear_log();
    let report = sync(&core);
    assert_online(&report);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, None)]);
    assert_eq!(
        s.github.read_operations(),
        [
            OperationId::R5,
            OperationId::R6,
            OperationId::R8,
            OperationId::R9,
            OperationId::R7,
            // Your pending review on the PR, to adopt (ticket 19).
            OperationId::R10
        ]
    );
    assert_eq!(s.reviewer_refs(), refs);
    let after = core.followed_pull_request(id, pr).unwrap();
    assert_eq!(after.body, "Now with a description.");
    assert_eq!(after.latest_revision, 1);

    // GitHub reports the base moved, but the merge-base didn't: the PR's diff is unchanged, so
    // the base is fetched but there is no new revision.
    let moved = s.fx.branch_tip("main");
    s.github.move_base(&s.repo.pr(pr), &moved);
    let report = sync(&core);
    assert_online(&report);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, None)]);
    assert!(
        s.reviewer_refs()
            .contains(&format!("refs/reviewer/pr/{pr}/base {moved}"))
    );
    assert!(!s.reviewer_refs().iter().any(|r| r.contains("/rev/2")));
    assert!(!core.followed_pull_request(id, pr).unwrap().has_new_revision);
}

#[test]
fn offline_reports_offline_and_changes_nothing() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let head = push(&s, pr, vec![write("src/lib.py", "print('pushed')\n")]);
    let before = core.followed_pull_request(id, pr).unwrap();
    let refs = s.reviewer_refs();

    s.set_offline(true);
    let report = sync(&core);

    assert_eq!(report.status, SyncStatus::Offline);
    let message = report.message.clone().unwrap();
    assert!(message.contains("can't be reached"), "{message}");
    assert_eq!(report.checked, 0);
    assert!(report.updated.is_empty());
    assert!(report.problems.is_empty());
    assert!(report.refs_deleted.is_empty());
    assert_eq!(
        report.last_synced_at.as_deref(),
        Some(before.last_synced_at.as_str())
    );
    assert_eq!(core.followed_pull_request(id, pr).unwrap(), before);
    assert_eq!(s.reviewer_refs(), refs);

    // GitHub is back, but the clone's remote isn't: the PR is reported, nothing is stored, and
    // the next sync tries again.
    s.set_offline(false);
    s.set_remote_offline(true);
    let report = sync(&core);
    assert_eq!(report.status, SyncStatus::Online);
    assert!(report.updated.is_empty());
    assert_eq!(report.problems.len(), 1);
    let problem = &report.problems[0];
    assert_eq!((problem.repository_id, problem.number), (id, pr));
    assert!(
        problem.message.contains("Couldn't reach `origin`"),
        "{}",
        problem.message
    );
    assert_eq!(core.followed_pull_request(id, pr).unwrap(), before);
    assert_eq!(s.reviewer_refs(), refs);

    // Back online: revision 2 arrives.
    s.set_remote_offline(false);
    let report = sync(&core);
    assert_online(&report);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, Some(2))]);
    assert_eq!(
        core.revision(id, pr, 2).unwrap().head.as_str(),
        head.as_str()
    );
}

#[test]
fn merged_and_closed_prs_are_unfollowed_a_day_later() {
    let s = Scenario::new();
    let merged = feature_pr(&s);
    let closed =
        s.fx.open_fork_pr("main", "fork fix", vec![write("fork.txt", "from a fork\n")]);
    s.publish(closed);
    let open =
        s.fx.open_fork_pr("main", "still open", vec![write("open.txt", "open\n")]);
    s.publish(open);
    let (core, id) = s.core_with_repository();
    for pr in [merged, closed, open] {
        core.follow_pull_request(id, pr).unwrap();
    }
    let open_refs = refs_of(&s, open);
    let all_refs = s.reviewer_refs();

    s.fx.squash_merge_pr(merged);
    s.github.merge(&s.repo.pr(merged));
    s.fx.close_pr(closed);
    s.github.close(&s.repo.pr(closed));

    // Hours later: both are marked; they stay followed, with their refs.
    let report = core.sync_followed_pull_requests_at(hours(12)).unwrap();
    assert_online(&report);
    assert_eq!(
        report.updated,
        [
            updated(id, merged, PrState::Merged, None),
            updated(id, closed, PrState::Closed, None),
        ]
    );
    assert!(report.unfollowed.is_empty());
    assert_eq!(core.list_followed_pull_requests().unwrap().len(), 3);
    assert_eq!(s.reviewer_refs(), all_refs);

    // A day after: they're unfollowed, as Unfollow does it. The open PR stays.
    s.github.clear_log();
    let report = core.sync_followed_pull_requests_at(day(2)).unwrap();
    assert_online(&report);
    assert_eq!(
        report.unfollowed,
        [followed_id(id, merged), followed_id(id, closed)]
    );
    assert!(report.refs_deleted.is_empty());
    assert_eq!(
        core.list_followed_pull_requests()
            .unwrap()
            .iter()
            .map(|pr| pr.number)
            .collect::<Vec<_>>(),
        [open]
    );
    assert!(core.followed_pull_request(id, merged).is_err());
    assert!(core.followed_pull_request(id, closed).is_err());
    assert_eq!(s.reviewer_refs(), open_refs);
    assert!(s.github.writes().is_empty());

    // Nothing more to do on the next sync.
    let report = core.sync_followed_pull_requests_at(day(3)).unwrap();
    assert_eq!(report.checked, 1);
    assert!(report.unfollowed.is_empty());
}

#[test]
fn drafts_and_the_outbox_keep_a_merged_or_closed_pr_which_loses_its_refs_after_14_days() {
    let s = Scenario::new();
    let merged = feature_pr(&s);
    let closed =
        s.fx.open_fork_pr("main", "fork fix", vec![write("fork.txt", "from a fork\n")]);
    s.publish(closed);
    let open =
        s.fx.open_fork_pr("main", "still open", vec![write("open.txt", "open\n")]);
    s.publish(open);
    let (core, id) = s.core_with_repository();
    for pr in [merged, closed, open] {
        core.follow_pull_request(id, pr).unwrap();
    }
    let open_refs = refs_of(&s, open);
    let all_refs = s.reviewer_refs();
    // An unpublished draft on one, a queued comment on the other.
    let draft = core
        .create_draft(
            id,
            merged,
            &NewDraft {
                path: "src/lib.py".into(),
                target: DraftTarget::File,
                body: "Hm".into(),
            },
        )
        .unwrap();
    let comment = core
        .queue_outbox_item(
            id,
            closed,
            &NewOutboxItem::Comment {
                body: "Thanks".into(),
            },
        )
        .unwrap();

    s.fx.squash_merge_pr(merged);
    s.github.merge(&s.repo.pr(merged));
    s.fx.close_pr(closed);
    s.github.close(&s.repo.pr(closed));
    s.github.clear_log();

    // The next day: both are marked; they stay, with their refs and data.
    let report = core.sync_followed_pull_requests_at(day(2)).unwrap();
    assert_online(&report);
    assert_eq!(report.checked, 3);
    assert_eq!(
        report.updated,
        [
            updated(id, merged, PrState::Merged, None),
            updated(id, closed, PrState::Closed, None),
        ]
    );
    assert!(report.unfollowed.is_empty());
    assert!(report.refs_deleted.is_empty());
    assert_eq!(
        s.github.read_operations(),
        [
            OperationId::R5,
            OperationId::R6,
            OperationId::R8,
            OperationId::R9,
            OperationId::R7,
            OperationId::R10,
            OperationId::R6,
            OperationId::R8,
            OperationId::R9,
            OperationId::R7,
            // Your pending review on the PR, to adopt (ticket 19).
            OperationId::R10
        ]
    );
    assert_eq!(s.reviewer_refs(), all_refs);
    let merged_pr = core.followed_pull_request(id, merged).unwrap();
    assert_eq!(merged_pr.state, PrState::Merged);
    assert!(merged_pr.merged_at.is_some());
    assert!(merged_pr.unpublished_drafts_warning);
    assert_eq!(merged_pr.refs_deleted_at, None);
    assert_eq!(
        core.followed_pull_request(id, closed).unwrap().state,
        PrState::Closed
    );

    // 13 days after: still kept.
    let report = core.sync_followed_pull_requests_at(day(13)).unwrap();
    assert!(report.unfollowed.is_empty());
    assert!(report.refs_deleted.is_empty());
    assert_eq!(s.reviewer_refs(), all_refs);

    // 14 days after: the refs go, the stored data stays, marked.
    let report = core.sync_followed_pull_requests_at(day(15)).unwrap();
    assert_online(&report);
    assert!(report.unfollowed.is_empty());
    assert_eq!(
        report.refs_deleted,
        [followed_id(id, merged), followed_id(id, closed)]
    );
    assert_eq!(s.reviewer_refs(), open_refs);
    let merged_pr = core.followed_pull_request(id, merged).unwrap();
    assert_eq!(merged_pr.state, PrState::Merged);
    assert_eq!(merged_pr.title, "Add the feature");
    assert_eq!(
        merged_pr.refs_deleted_at.as_deref(),
        Some("2026-01-16T00:00:00.000Z")
    );
    let closed_pr = core.followed_pull_request(id, closed).unwrap();
    assert_eq!(closed_pr.state, PrState::Closed);
    assert!(closed_pr.refs_deleted_at.is_some());
    assert_eq!(core.list_followed_pull_requests().unwrap().len(), 3);
    assert_eq!(core.newer_revision(id, merged).unwrap(), None);

    // They're no longer polled; the open PR still is.
    s.github.clear_log();
    let report = core.sync_followed_pull_requests_at(day(16)).unwrap();
    assert_eq!(report.checked, 1);
    assert!(report.refs_deleted.is_empty());
    assert_eq!(s.github.read_operations(), [OperationId::R5]);
    assert_eq!(s.github.reads()[0].target, format!("acme/widgets#{open}"));
    assert_eq!(refs_of(&s, open), open_refs);

    // Once the draft and the comment are gone, the next sync unfollows them.
    core.delete_draft(draft.id).unwrap();
    core.delete_outbox_item(comment.id).unwrap();
    let report = core.sync_followed_pull_requests_at(day(17)).unwrap();
    assert_eq!(
        report.unfollowed,
        [followed_id(id, merged), followed_id(id, closed)]
    );
    assert_eq!(core.list_followed_pull_requests().unwrap().len(), 1);
}

#[test]
fn with_nothing_followed_github_isnt_asked() {
    let s = Scenario::new();
    let (core, _) = s.core_with_repository();
    s.github.clear_log();

    let report = sync(&core);

    assert_eq!(report.status, SyncStatus::Idle);
    assert_eq!(report.checked, 0);
    assert_eq!(report.last_synced_at, None);
    assert!(s.github.reads().is_empty());
}

#[test]
fn all_followed_prs_are_polled_in_one_query() {
    let s = Scenario::new();
    let first = feature_pr(&s);
    let second =
        s.fx.open_fork_pr("main", "another", vec![write("another.txt", "another\n")]);
    s.publish(second);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, first).unwrap();
    core.follow_pull_request(id, second).unwrap();
    s.github.clear_log();

    let report = sync(&core);

    assert_online(&report);
    assert_eq!(report.checked, 2);
    assert_eq!(s.github.read_operations(), [OperationId::R5]);
    assert_eq!(
        s.github.reads()[0].target,
        format!("acme/widgets#{first},acme/widgets#{second}")
    );
}

#[test]
fn reviews_on_github_set_the_review_status() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    let status = |core: &Core| core.followed_pull_request(id, pr).unwrap().review_status;
    let followed = core.follow_pull_request(id, pr).unwrap();
    assert_eq!(followed.review_status, Some(ReviewStatus::Waiting));

    let r = s.repo.pr(pr);
    s.github
        .add_review(&r, "carol", ReviewState::Commented, "A question");
    assert_online(&sync(&core));
    assert_eq!(status(&core), Some(ReviewStatus::Waiting));

    s.github
        .add_review(&r, "carol", ReviewState::Approved, "Looks good");
    assert_online(&sync(&core));
    assert_eq!(status(&core), Some(ReviewStatus::Approved));

    s.github
        .add_review(&r, "dave", ReviewState::ChangesRequested, "Not yet");
    assert_online(&sync(&core));
    assert_eq!(status(&core), Some(ReviewStatus::ChangesRequested));

    // Each reviewer's latest approval or change request counts.
    s.github
        .add_review(&r, "dave", ReviewState::Approved, "Now yes");
    assert_online(&sync(&core));
    assert_eq!(status(&core), Some(ReviewStatus::Approved));
}

#[test]
fn prs_synced_before_the_review_status_was_read_get_it_once() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    s.github
        .add_review(&s.repo.pr(pr), "carol", ReviewState::Approved, "Looks good");
    assert_online(&sync(&core));
    // As a database from before migration 0022 has it.
    rusqlite::Connection::open(core.database_path())
        .unwrap()
        .execute("UPDATE pull_request_details SET review_status = NULL", [])
        .unwrap();
    assert_eq!(
        core.followed_pull_request(id, pr).unwrap().review_status,
        None
    );

    s.github.clear_log();
    let report = sync(&core);
    assert_online(&report);
    assert!(report.updated.is_empty());
    assert_eq!(
        s.github.read_operations(),
        [OperationId::R5, OperationId::R6]
    );
    assert_eq!(
        core.followed_pull_request(id, pr).unwrap().review_status,
        Some(ReviewStatus::Approved)
    );

    s.github.clear_log();
    assert_online(&sync(&core));
    assert_eq!(s.github.read_operations(), [OperationId::R5]);
}

#[test]
fn one_pr_syncs_on_its_own_even_when_the_poll_shows_nothing_new() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    s.fx.create_branch("other", "main");
    s.fx.commit("other", "other work", vec![write("other.txt", "other\n")]);
    let other = s.fx.open_pr("other", "main");
    s.publish_with(other, |new| new.title("Other").author("bob"));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    core.follow_pull_request(id, other).unwrap();

    // A review lands (as after publishing one): this PR is read again, the other isn't polled.
    s.github
        .add_review(&s.repo.pr(pr), "carol", ReviewState::Approved, "Looks good");
    s.github.clear_log();
    let report = core.sync_followed_pull_request(id, pr).unwrap();
    assert_online(&report);
    assert_eq!(report.checked, 1);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, None)]);
    assert_eq!(s.github.reads()[0].target, format!("acme/widgets#{pr}"));
    assert_eq!(
        core.followed_pull_request(id, pr).unwrap().review_status,
        Some(ReviewStatus::Approved)
    );

    // Nothing new on GitHub: read again all the same (its `updatedAt` can lag a write).
    s.github.clear_log();
    let report = core.sync_followed_pull_request(id, pr).unwrap();
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, None)]);
    assert!(s.github.read_operations().contains(&OperationId::R6));
}

#[test]
fn the_pr_list_names_followed_prs_github_shows_at_a_revision_not_recorded_yet() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    s.fx.create_branch("other", "main");
    s.fx.commit("other", "other work", vec![write("other.txt", "other\n")]);
    let other = s.fx.open_pr("other", "main");
    s.publish_with(other, |new| new.title("Other").author("bob"));
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let all_open = reviewer_core::PrFilter::AllOpen;

    // Nothing moved: nothing to sync.
    let list = core.refresh_pull_request_list(id, all_open).unwrap();
    assert!(list.followed_moved.is_empty(), "{:?}", list.followed_moved);

    // The author pushes; a PR you don't follow moves too, and doesn't count.
    push(&s, pr, vec![write("src/lib.py", "print('more')\n")]);
    push(&s, other, vec![write("other.txt", "more\n")]);
    let list = core.refresh_pull_request_list(id, all_open).unwrap();
    assert_eq!(list.followed_moved, [pr]);
    // Only a refresh compares: the cached list doesn't.
    assert!(
        core.pull_request_list(id, all_open)
            .unwrap()
            .followed_moved
            .is_empty()
    );

    // The sync records the new revision; the list then matches it.
    let report = sync(&core);
    assert_eq!(report.updated, [updated(id, pr, PrState::Open, Some(2))]);
    assert!(core.followed_pull_request(id, pr).unwrap().has_new_revision);
    let list = core.refresh_pull_request_list(id, all_open).unwrap();
    assert!(list.followed_moved.is_empty(), "{:?}", list.followed_moved);

    // A retarget counts too: the base branch differs from the newest revision's.
    s.fx.create_branch("release", "main");
    s.fx.retarget_pr(pr, "release");
    s.github
        .retarget(&s.repo.pr(pr), "release", &s.fx.branch_tip("release"));
    let list = core.refresh_pull_request_list(id, all_open).unwrap();
    assert_eq!(list.followed_moved, [pr]);
}
