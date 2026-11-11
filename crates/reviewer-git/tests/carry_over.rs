//! Block identity carry-over across the stacked-PR workflows: rebases,
//! squash-merges of the lower PR, retargets, merges into the parent branch
//! and force-pushes. Each test states which blocks keep their identity (stay
//! applied) and which change (reopen).

mod common;

use std::collections::BTreeSet;

use common::{diff, file, follow, ids, open};
use reviewer_git::{BlockId, Diff};
use reviewer_testkit::{Fixture, numbered_lines, write};

/// `prefix 1..=60` with some lines replaced.
fn edited(prefix: &str, replace: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = numbered_lines(prefix, 1..=60)
        .lines()
        .map(str::to_owned)
        .collect();
    for (index, text) in replace {
        lines[*index - 1] = (*text).to_owned();
    }
    lines.join("\n") + "\n"
}

fn fixture() -> Fixture {
    Fixture::with_initial_files(vec![
        write("app/models.py", numbered_lines("line", 1..=60)),
        write("app/views.py", numbered_lines("view", 1..=60)),
    ])
}

/// The block of `path` whose normalized text is `text`.
fn block(diff: &Diff, path: &str, text: &str) -> BlockId {
    file(diff, path)
        .blocks
        .iter()
        .find(|b| b.normalized == text)
        .unwrap_or_else(|| {
            panic!(
                "no block {text:?} in {path}: {:?}",
                common::texts(diff, path)
            )
        })
        .id
        .clone()
}

fn set(ids: &[&BlockId]) -> BTreeSet<BlockId> {
    ids.iter().map(|id| (*id).clone()).collect()
}

/// main ← #1 (one) ← #2 (two). #2 edits line 11 right below #1's line 10.
fn two_stack(fx: &Fixture) -> (u64, u64) {
    let prs = fx.stack(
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
    (prs[0], prs[1])
}

#[test]
fn rebase_onto_a_moved_base_keeps_every_block() {
    let fx = fixture();
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "feature",
        vec![
            write("app/models.py", edited("line", &[(10, "line ten")])),
            write("app/views.py", edited("view", &[(30, "view thirty")])),
            write("app/forms.py", "class Form:\n    pass\n"),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let rev1 = follow(&fx, &repo, pr);
    let before = diff(&repo, &rev1);

    let mut models = String::from("import a\nimport b\nimport c\n");
    models.push_str(&numbered_lines("line", 1..=60));
    fx.commit(
        "main",
        "base work",
        vec![
            write("app/models.py", models),
            write("app/views.py", edited("view", &[(5, "view five")])),
            write("docs.md", "docs\n"),
        ],
    );
    fx.rebase_pr(pr);
    let rev2 = follow(&fx, &repo, pr);
    assert_ne!(rev2.head, rev1.head);
    assert_ne!(rev2.merge_base, rev1.merge_base);
    let after = diff(&repo, &rev2);

    let delta = before.delta(&after);
    assert_eq!(delta.unchanged, ids(&before));
    assert!(delta.added.is_empty() && delta.removed.is_empty() && delta.changed_files.is_empty());
}

#[test]
fn squash_merge_of_the_lower_pr_then_rebase_keeps_the_upper_blocks() {
    let fx = fixture();
    let (lower, upper) = two_stack(&fx);
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, upper));
    assert_eq!(ids(&before).len(), 3, "line 11, line 40 and view 30");

    let lower_head = fx.pr_head(lower);
    fx.squash_merge_pr(lower);
    fx.retarget_pr(upper, "main");
    fx.rebase_pr_onto(upper, "refs/heads/main", &lower_head);
    let rev2 = follow(&fx, &repo, upper);
    assert_eq!(rev2.merge_base, rev2.base, "rebased onto the squash commit");
    let after = diff(&repo, &rev2);

    assert_eq!(ids(&after), ids(&before), "every upper block stays applied");
}

#[test]
fn retarget_to_the_default_branch_adds_the_lower_blocks() {
    let fx = fixture();
    let (lower, upper) = two_stack(&fx);
    let repo = open(&fx);
    let lower_diff = diff(&repo, &follow(&fx, &repo, lower));
    let before = diff(&repo, &follow(&fx, &repo, upper));

    // Retargeted without a rebase: the three-dot diff now spans both PRs.
    fx.retarget_pr(upper, "main");
    let after = diff(&repo, &follow(&fx, &repo, upper));

    let line_ten = block(&lower_diff, "app/models.py", "-line 10\n+line ten\n");
    let lower_file = block(&lower_diff, "app/lower.py", "+def lower():\n+    pass\n");
    let line_eleven = block(&before, "app/models.py", "-line 11\n+line eleven\n");
    let line_forty = block(&before, "app/models.py", "-line 40\n+line forty\n");
    let view_thirty = block(&before, "app/views.py", "-view 30\n+view thirty\n");
    // Lines 10 and 11 are now one contiguous change: a new block.
    let combined = block(
        &after,
        "app/models.py",
        "-line 10\n-line 11\n+line ten\n+line eleven\n",
    );

    assert_eq!(
        ids(&after),
        set(&[&lower_file, &line_forty, &view_thirty, &combined]),
        "carried: lower.py from #1, line 40 and view 30 from #2; new: lines 10–11"
    );
    let delta = before.delta(&after);
    assert_eq!(delta.removed, set(&[&line_eleven]));
    assert_eq!(delta.added, set(&[&lower_file, &combined]));
    assert!(!ids(&after).contains(&line_ten));
}

#[test]
fn merging_upper_prs_into_their_parents_collects_the_stack_in_the_bottom_pr() {
    let fx = fixture();
    let views_with_detail = |ret: &str| {
        let mut v = numbered_lines("view", 1..=60);
        v.push_str(&format!("def detail():\n    {ret}\n"));
        v
    };
    let prs = fx.stack(
        "main",
        vec![
            (
                "one",
                vec![write("app/models.py", edited("line", &[(10, "line ten")]))],
            ),
            (
                "two",
                vec![write("app/views.py", views_with_detail("return 1"))],
            ),
            (
                "three",
                vec![
                    write("app/views.py", views_with_detail("return 2")),
                    write(
                        "app/models.py",
                        edited("line", &[(10, "line ten"), (50, "line fifty")]),
                    ),
                ],
            ),
        ],
    );
    let (bottom, middle, top) = (prs[0], prs[1], prs[2]);
    let repo = open(&fx);
    let bottom_before = diff(&repo, &follow(&fx, &repo, bottom));
    let middle_diff = diff(&repo, &follow(&fx, &repo, middle));
    let top_diff = diff(&repo, &follow(&fx, &repo, top));

    let line_ten = block(&bottom_before, "app/models.py", "-line 10\n+line ten\n");
    let detail_v1 = block(
        &middle_diff,
        "app/views.py",
        "+def detail():\n+    return 1\n",
    );
    let return_two = block(&top_diff, "app/views.py", "-    return 1\n+    return 2\n");
    let line_fifty = block(&top_diff, "app/models.py", "-line 50\n+line fifty\n");

    // The top PR is merged into the middle branch, then the middle into the bottom.
    fx.merge_pr(top);
    fx.merge_pr(middle);
    let bottom_after = diff(&repo, &follow(&fx, &repo, bottom));

    let detail_v2 = block(
        &bottom_after,
        "app/views.py",
        "+def detail():\n+    return 2\n",
    );
    assert_eq!(
        ids(&bottom_after),
        set(&[&line_ten, &line_fifty, &detail_v2]),
        "carried: line 10 (bottom), line 50 (top); new: detail() as finally written"
    );
    assert!(!ids(&bottom_after).contains(&detail_v1));
    assert!(!ids(&bottom_after).contains(&return_two));
}

#[test]
fn force_push_that_edits_one_block_reopens_only_that_block() {
    let fx = fixture();
    let (_, upper) = two_stack(&fx);
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, upper));

    fx.amend_pr(
        upper,
        vec![write(
            "app/models.py",
            edited(
                "line",
                &[(10, "line ten"), (11, "line eleven"), (40, "line FORTY")],
            ),
        )],
    );
    let after = diff(&repo, &follow(&fx, &repo, upper));

    let delta = before.delta(&after);
    assert_eq!(
        delta.removed,
        set(&[&block(&before, "app/models.py", "-line 40\n+line forty\n")])
    );
    assert_eq!(
        delta.added,
        set(&[&block(&after, "app/models.py", "-line 40\n+line FORTY\n")])
    );
    assert_eq!(delta.unchanged.len(), 2);
    assert_eq!(
        delta.changed_files,
        BTreeSet::from(["app/models.py".to_owned()])
    );
}

#[test]
fn whitespace_only_edit_reopens_the_block() {
    let fx = Fixture::with_initial_files(vec![write("svc.py", "def run():\n    return 1\n")]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "feature",
        vec![write(
            "svc.py",
            "def run():\n    if ready:\n        return 2\n    return 1\n",
        )],
    );
    let pr = fx.open_pr("feature", "main");
    let repo = open(&fx);
    let before = diff(&repo, &follow(&fx, &repo, pr));

    fx.amend_pr(
        pr,
        vec![write(
            "svc.py",
            "def run():\n    if ready:\n      return 2\n    return 1\n",
        )],
    );
    let after = diff(&repo, &follow(&fx, &repo, pr));
    let delta = before.delta(&after);
    assert_eq!(
        (
            delta.removed.len(),
            delta.added.len(),
            delta.unchanged.len()
        ),
        (1, 1, 0)
    );
}
