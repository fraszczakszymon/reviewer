//! Moving a review to a newer revision (ticket 11), driven through the core service API against
//! real fixture repositories (rebases, squash-merges, retargets and force-pushes scripted with
//! git) and the fake GitHub. Each scenario checks which blocks stay applied, which reopen (with
//! what changed since they were viewed) and which are new.

mod support;

use reviewer_core::{Core, CoreError, MoveReport, ReopenedBlock, RepositoryId, SinceChange};
use reviewer_testkit::{numbered_lines, rename, write};
use support::review::{self, Text, applied, reopened, set, sync_new_revision, text, view};
use support::scenario::Scenario;

use SinceChange::{Added, Removed, Unchanged};

/// `prefix 1..=60` with some lines replaced.
fn edited(prefix: &str, replace: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = numbered_lines(prefix, 1..=60)
        .lines()
        .map(str::to_owned)
        .collect();
    for (index, line) in replace {
        lines[*index - 1] = (*line).to_owned();
    }
    lines.join("\n") + "\n"
}

fn base_files(s: &Scenario) {
    s.fx.commit(
        "main",
        "app",
        vec![
            write("app/models.py", numbered_lines("line", 1..=60)),
            write("app/views.py", numbered_lines("view", 1..=60)),
        ],
    );
}

/// main ← #lower (one) ← #upper (two), both published. #upper edits line 11, right below
/// #lower's line 10, plus line 40 and `app/views.py` line 30.
fn two_stack(s: &Scenario) -> (u64, u64) {
    base_files(s);
    let prs = s.fx.stack(
        "main",
        vec![
            (
                "one",
                vec![
                    write("app/models.py", edited("line", &[(10, "line ten")])),
                    write("app/lower.py", "def lower():\n    pass\n"),
                ],
            ),
            (
                "two",
                vec![
                    write(
                        "app/models.py",
                        edited(
                            "line",
                            &[(10, "line ten"), (11, "line eleven"), (40, "line forty")],
                        ),
                    ),
                    write("app/views.py", edited("view", &[(30, "view thirty")])),
                ],
            ),
        ],
    );
    s.publish_with(prs[0], |pr| pr.title("Lower"));
    s.publish_with(prs[1], |pr| pr.title("Upper"));
    (prs[0], prs[1])
}

fn line_eleven() -> Text {
    text("app/models.py", "-line 11\n+line eleven\n")
}
fn line_forty() -> Text {
    text("app/models.py", "-line 40\n+line forty\n")
}
fn view_thirty() -> Text {
    text("app/views.py", "-view 30\n+view thirty\n")
}
fn lower_file() -> Text {
    text("app/lower.py", "+def lower():\n+    pass\n")
}

/// Follows `pr` and applies `texts` of its pinned revision.
fn follow_and_apply(core: &Core, id: RepositoryId, pr: u64, texts: &[&Text]) {
    core.follow_pull_request(id, pr).unwrap();
    let view = view(core, id, pr);
    core.apply_blocks(id, pr, &review::ids(&view, texts))
        .unwrap();
}

/// Moves `pr` to its newest revision and checks what every move promises: the review is pinned
/// to it, the banner is gone, and nothing was sent to GitHub.
fn move_to_latest(s: &Scenario, core: &Core, id: RepositoryId, pr: u64) -> MoveReport {
    let followed = core.followed_pull_request(id, pr).unwrap();
    assert!(followed.has_new_revision);
    assert!(core.newer_revision(id, pr).unwrap().is_some());
    let report = core
        .move_to_revision(id, pr, followed.latest_revision)
        .unwrap();
    assert_eq!(report.from, followed.pinned_revision);
    assert_eq!(report.to, followed.latest);
    let now = core.followed_pull_request(id, pr).unwrap();
    assert_eq!(report.pull_request, now);
    assert_eq!(now.pinned_revision, followed.latest);
    assert!(!now.has_new_revision);
    assert_eq!(core.newer_revision(id, pr).unwrap(), None);
    assert!(s.github.writes().is_empty());
    report
}

/// `(carried, reopened, new, total)`.
fn counts(report: &MoveReport) -> (u32, u32, u32, u32) {
    (report.carried, report.reopened, report.new, report.total)
}

/// What changed in a reopened block since it was viewed: `(change, code, line now)`.
fn since(block: &ReopenedBlock) -> Vec<(SinceChange, &str, Option<u32>)> {
    block
        .since
        .iter()
        .map(|line| (line.change, line.text.as_str(), line.new_line))
        .collect()
}

#[test]
fn a_rebase_onto_a_moved_base_keeps_every_applied_block() {
    let s = Scenario::new();
    base_files(&s);
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![
            write("app/models.py", edited("line", &[(10, "line ten")])),
            write("app/views.py", edited("view", &[(30, "view thirty")])),
            write("app/forms.py", "class Form:\n    pass\n"),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    let ten = text("app/models.py", "-line 10\n+line ten\n");
    // forms.py stays unread.
    follow_and_apply(&core, id, pr, &[&ten, &view_thirty()]);
    let first = core.followed_pull_request(id, pr).unwrap().pinned_revision;

    // The base gains lines above both changes, and changes elsewhere; the PR is rebased.
    let mut models = String::from("import a\nimport b\nimport c\n");
    models.push_str(&numbered_lines("line", 1..=60));
    s.fx.commit(
        "main",
        "base work",
        vec![
            write("app/models.py", models),
            write("app/views.py", edited("view", &[(5, "view five")])),
        ],
    );
    let head = s.fx.rebase_pr(pr);
    s.github.push(&s.repo.pr(pr), &head);
    assert_eq!(sync_new_revision(&core, pr), 2);
    // Nothing moves on its own.
    assert_eq!(
        core.followed_pull_request(id, pr).unwrap().pinned_revision,
        first
    );

    // Moving works offline: both revisions are in the clone.
    s.set_offline(true);
    let report = move_to_latest(&s, &core, id, pr);
    assert_eq!(counts(&report), (2, 0, 0, 3));

    let after = view(&core, id, pr);
    let state = core.review_state(id, pr).unwrap();
    assert_eq!(applied(&after, &state), set(&[&ten, &view_thirty()]));
    assert!(state.reopened.is_empty());
    // They were applied at the previous revision: that's what the badge names.
    for block in &state.applied {
        assert_eq!(
            (block.source.number, block.source.revision),
            (pr, first.number)
        );
        assert_eq!(block.source.head_oid, first.head_oid);
    }
    assert_eq!(
        (state.progress.applied_blocks, state.progress.total_blocks),
        (2, 3)
    );
}

#[test]
fn a_squash_merge_of_the_lower_pr_then_a_rebase_keeps_the_upper_blocks() {
    let s = Scenario::new();
    let (lower, upper) = two_stack(&s);
    let (core, id) = s.core_with_repository();
    follow_and_apply(
        &core,
        id,
        upper,
        &[&line_eleven(), &line_forty(), &view_thirty()],
    );

    let lower_head = s.fx.pr_head(lower);
    let squash = s.fx.squash_merge_pr(lower);
    s.github.merge(&s.repo.pr(lower));
    s.fx.retarget_pr(upper, "main");
    let head = s.fx.rebase_pr_onto(upper, "refs/heads/main", &lower_head);
    s.github.retarget(&s.repo.pr(upper), "main", &squash);
    s.github.push(&s.repo.pr(upper), &head);
    sync_new_revision(&core, upper);

    let report = move_to_latest(&s, &core, id, upper);
    assert_eq!(counts(&report), (3, 0, 0, 3));
    let after = view(&core, id, upper);
    let state = core.review_state(id, upper).unwrap();
    assert_eq!(
        applied(&after, &state),
        set(&[&line_eleven(), &line_forty(), &view_thirty()])
    );
    assert_eq!(state.progress.applied_files, 2);
}

#[test]
fn a_retarget_to_the_default_branch_reopens_the_block_that_grew_into_the_lower_change() {
    let s = Scenario::new();
    let (lower, upper) = two_stack(&s);
    let (core, id) = s.core_with_repository();
    // In the lower PR, only `lower.py` was read; the whole upper PR was.
    follow_and_apply(&core, id, lower, &[&lower_file()]);
    follow_and_apply(
        &core,
        id,
        upper,
        &[&line_eleven(), &line_forty(), &view_thirty()],
    );
    let upper_first = core
        .followed_pull_request(id, upper)
        .unwrap()
        .pinned_revision;

    // Retargeted onto main without a rebase: the three-dot diff now spans both PRs.
    s.fx.retarget_pr(upper, "main");
    s.github
        .retarget(&s.repo.pr(upper), "main", &s.fx.branch_tip("main"));
    sync_new_revision(&core, upper);

    let report = move_to_latest(&s, &core, id, upper);
    // Lines 10 and 11 are one contiguous change now: a new identity where line 11 was read.
    let combined = text(
        "app/models.py",
        "-line 10\n-line 11\n+line ten\n+line eleven\n",
    );
    let after = view(&core, id, upper);
    assert_eq!(
        review::texts(&after),
        set(&[&combined, &line_forty(), &view_thirty(), &lower_file()])
    );
    assert_eq!(counts(&report), (3, 1, 0, 4));

    let state = core.review_state(id, upper).unwrap();
    assert_eq!(
        applied(&after, &state),
        set(&[&line_forty(), &view_thirty(), &lower_file()]),
        "lower.py was read in the lower PR"
    );
    let lower_source = state
        .applied
        .iter()
        .find(|block| block.id == review::id(&after, &lower_file()))
        .unwrap();
    assert_eq!(lower_source.source.number, lower);
    assert_eq!(lower_source.source.title.as_deref(), Some("Lower"));

    assert_eq!(reopened(&after, &state), set(&[&combined]));
    let block = &state.reopened[0];
    assert_eq!(block.previous, "-line 11\n+line eleven\n");
    assert_eq!(block.current, combined.1);
    assert_eq!(
        since(block),
        [
            // Line 10 was the lower PR's base then; now this block changes it too.
            (Removed, "line 10", None),
            (Added, "line ten", Some(10)),
            (Unchanged, "line eleven", Some(11)),
        ]
    );
    assert_eq!(block.source.number, upper);
    assert_eq!(block.source.head_oid, upper_first.head_oid);
    assert_eq!(block.source.title.as_deref(), Some("Upper"));
    // A reopened block is not applied.
    assert_eq!(
        (state.progress.applied_blocks, state.progress.total_blocks),
        (3, 4)
    );

    // Applying it again clears the reopened state, for good.
    let state = core
        .apply_blocks(id, upper, std::slice::from_ref(&block.id))
        .unwrap();
    assert!(state.reopened.is_empty());
    assert_eq!(state.progress.applied_blocks, 4);
    let core = s.open_core();
    let state = core.review_state(id, upper).unwrap();
    assert!(state.reopened.is_empty());
    assert_eq!(state.progress.applied_files, 3);
}

#[test]
fn a_force_push_that_edits_one_block_reopens_only_that_block_until_it_is_applied() {
    let s = Scenario::new();
    let (_, upper) = two_stack(&s);
    let (core, id) = s.core_with_repository();
    follow_and_apply(
        &core,
        id,
        upper,
        &[&line_eleven(), &line_forty(), &view_thirty()],
    );

    let amended = s.fx.amend_pr(
        upper,
        vec![write(
            "app/models.py",
            edited(
                "line",
                &[(10, "line ten"), (11, "line eleven"), (40, "line FORTY")],
            ),
        )],
    );
    s.github.push(&s.repo.pr(upper), &amended);
    sync_new_revision(&core, upper);
    let report = move_to_latest(&s, &core, id, upper);
    assert_eq!(counts(&report), (2, 1, 0, 3));

    let forty = text("app/models.py", "-line 40\n+line FORTY\n");
    let after = view(&core, id, upper);
    let state = core.review_state(id, upper).unwrap();
    assert_eq!(
        applied(&after, &state),
        set(&[&line_eleven(), &view_thirty()])
    );
    assert_eq!(reopened(&after, &state), set(&[&forty]));
    let expected = [
        (Removed, "line forty", None),
        (Added, "line FORTY", Some(40)),
    ];
    assert_eq!(since(&state.reopened[0]), expected);

    // Another push that leaves line 40 alone: it stays reopened against what was applied, and
    // the new change is new.
    let pushed = s.fx.push_to_pr(
        upper,
        "more views",
        vec![write(
            "app/views.py",
            edited("view", &[(30, "view thirty"), (50, "view fifty")]),
        )],
    );
    s.github.push(&s.repo.pr(upper), &pushed);
    sync_new_revision(&core, upper);
    let report = move_to_latest(&s, &core, id, upper);
    assert_eq!(counts(&report), (2, 1, 1, 4));
    let state = core.review_state(id, upper).unwrap();
    assert_eq!(state.reopened.len(), 1);
    assert_eq!(state.reopened[0].previous, "-line 40\n+line forty\n");
    assert_eq!(since(&state.reopened[0]), expected);

    // The author edits it once more: still reopened against what was applied, not against the
    // version in between.
    let edited_again = s.fx.push_to_pr(
        upper,
        "forty again",
        vec![write(
            "app/models.py",
            edited(
                "line",
                &[(10, "line ten"), (11, "line eleven"), (40, "line 4-0")],
            ),
        )],
    );
    s.github.push(&s.repo.pr(upper), &edited_again);
    sync_new_revision(&core, upper);
    let report = move_to_latest(&s, &core, id, upper);
    assert_eq!(counts(&report), (2, 1, 0, 4));
    let state = core.review_state(id, upper).unwrap();
    assert_eq!(
        since(&state.reopened[0]),
        [(Removed, "line forty", None), (Added, "line 4-0", Some(40))]
    );
}

#[test]
fn a_whitespace_only_edit_reopens_the_block() {
    let s = Scenario::new();
    s.fx.commit(
        "main",
        "service",
        vec![write("svc.py", "def run():\n    return 1\n")],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![write(
            "svc.py",
            "def run():\n    if ready:\n        return 2\n    return 1\n",
        )],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let before = view(&core, id, pr);
    core.apply_blocks(id, pr, &review::all(&before)).unwrap();

    let amended = s.fx.amend_pr(
        pr,
        vec![write(
            "svc.py",
            "def run():\n    if ready:\n      return 2\n    return 1\n",
        )],
    );
    s.github.push(&s.repo.pr(pr), &amended);
    sync_new_revision(&core, pr);
    let report = move_to_latest(&s, &core, id, pr);
    assert_eq!(counts(&report), (0, 1, 0, 1));

    let state = core.review_state(id, pr).unwrap();
    assert_eq!(
        since(&state.reopened[0]),
        [
            (Unchanged, "    if ready:", Some(2)),
            (Removed, "        return 2", None),
            (Added, "      return 2", Some(3)),
        ]
    );
}

#[test]
fn a_rework_that_only_changes_blank_lines_stays_viewed() {
    let s = Scenario::new();
    s.fx.commit(
        "main",
        "service",
        vec![write("svc.py", "def run():\n    return 1\n")],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![write(
            "svc.py",
            "def run():\n    return 1\n\ndef go():\n    pass\n",
        )],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    let before = view(&core, id, pr);
    core.apply_blocks(id, pr, &review::all(&before)).unwrap();

    // Another text (a trailing blank line), the same code to read.
    let amended = s.fx.amend_pr(
        pr,
        vec![write(
            "svc.py",
            "def run():\n    return 1\n\ndef go():\n    pass\n\n",
        )],
    );
    s.github.push(&s.repo.pr(pr), &amended);
    sync_new_revision(&core, pr);
    let report = move_to_latest(&s, &core, id, pr);
    assert_eq!(counts(&report), (1, 0, 0, 1));
    let state = core.review_state(id, pr).unwrap();
    assert!(state.reopened.is_empty());
    assert_eq!(
        (state.progress.applied_blocks, state.progress.total_blocks),
        (1, 1)
    );
}

#[test]
fn a_rename_in_the_base_keeps_the_blocks_of_the_renamed_file_applied() {
    let s = Scenario::new();
    base_files(&s);
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature",
        vec![
            write("app/views.py", edited("view", &[(30, "view thirty")])),
            write("app/models.py", edited("line", &[(10, "line ten")])),
        ],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish(pr);
    let (core, id) = s.core_with_repository();
    let ten = text("app/models.py", "-line 10\n+line ten\n");
    follow_and_apply(&core, id, pr, &[&view_thirty(), &ten]);
    let first = core.followed_pull_request(id, pr).unwrap().pinned_revision;

    // The base renames the file (the block's identity has its path); the PR is rebased.
    s.fx.commit(
        "main",
        "rename",
        vec![rename("app/views.py", "app/screens.py")],
    );
    let head = s.fx.rebase_pr(pr);
    s.github.push(&s.repo.pr(pr), &head);
    sync_new_revision(&core, pr);
    let report = move_to_latest(&s, &core, id, pr);
    // Its text is what was applied: nothing to re-read.
    assert_eq!(counts(&report), (2, 0, 0, 2));

    let after = view(&core, id, pr);
    let state = core.review_state(id, pr).unwrap();
    let thirty = text("app/screens.py", "-view 30\n+view thirty\n");
    assert_eq!(applied(&after, &state), set(&[&thirty, &ten]));
    assert!(state.reopened.is_empty());
    assert_eq!(state.progress.applied_blocks, 2);
    // Where it was applied is still what the badge names.
    let renamed = state
        .applied
        .iter()
        .find(|block| block.id.path == "app/screens.py")
        .unwrap();
    assert_eq!(renamed.source.head_oid, first.head_oid);

    // Moving again (to the same revision) keeps it so.
    let pinned = core.followed_pull_request(id, pr).unwrap().pinned_revision;
    let report = core.move_to_revision(id, pr, pinned.number).unwrap();
    assert_eq!(counts(&report), (2, 0, 0, 2));

    // Un-applying it works like any other block, and applying it again records it.
    let ids = review::ids(&after, &[&thirty]);
    let state = core.unapply_blocks(id, pr, &ids).unwrap();
    assert_eq!(applied(&after, &state), set(&[&ten]));
    assert!(state.reopened.is_empty());
    let state = core.apply_blocks(id, pr, &ids).unwrap();
    assert_eq!(applied(&after, &state), set(&[&thirty, &ten]));
}

#[test]
fn moving_is_explicit_and_checked() {
    let s = Scenario::new();
    let (_, upper) = two_stack(&s);
    let (core, id) = s.core_with_repository();
    follow_and_apply(&core, id, upper, &[&line_forty()]);

    // Moving to the pinned revision changes nothing.
    let report = core.move_to_revision(id, upper, 1).unwrap();
    assert_eq!(counts(&report), (1, 0, 0, 3));
    assert_eq!(report.from, report.to);

    let error = core.move_to_revision(id, upper, 2).unwrap_err();
    assert!(
        matches!(error, CoreError::RevisionNotFound { number, revision: 2 } if number == upper),
        "{error:?}"
    );
    core.unfollow_pull_request(id, upper).unwrap();
    let error = core.move_to_revision(id, upper, 1).unwrap_err();
    assert!(matches!(error, CoreError::NotFollowed { .. }), "{error:?}");
}

#[test]
fn moving_back_to_an_earlier_revision_reopens_against_what_was_applied_there() {
    let s = Scenario::new();
    let (_, upper) = two_stack(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, upper).unwrap();
    let amended = s.fx.amend_pr(
        upper,
        vec![write(
            "app/models.py",
            edited(
                "line",
                &[(10, "line ten"), (11, "line eleven"), (40, "line FORTY")],
            ),
        )],
    );
    s.github.push(&s.repo.pr(upper), &amended);
    sync_new_revision(&core, upper);
    move_to_latest(&s, &core, id, upper);
    let forty = text("app/models.py", "-line 40\n+line FORTY\n");
    let latest = view(&core, id, upper);
    core.apply_blocks(id, upper, &[review::id(&latest, &forty)])
        .unwrap();

    let report = core.move_to_revision(id, upper, 1).unwrap();
    assert_eq!(counts(&report), (0, 1, 0, 3));
    let first = view(&core, id, upper);
    let state = core.review_state(id, upper).unwrap();
    assert_eq!(reopened(&first, &state), set(&[&line_forty()]));
    assert_eq!(state.reopened[0].previous, forty.1);
    assert!(
        core.followed_pull_request(id, upper)
            .unwrap()
            .has_new_revision
    );
}
