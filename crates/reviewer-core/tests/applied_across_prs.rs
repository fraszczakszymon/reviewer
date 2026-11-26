//! Applied state across the PRs of a repository (ticket 09), driven through the core service API
//! against real fixture repositories and the fake GitHub: the stack whose upper PRs are merged
//! into their parent, the matching-scope setting, inherited sources and local overrides.

mod support;

use reviewer_core::{
    Core, CoreError, DraftTarget, MatchScope, NewDraft, NewOutboxItem, RepositoryId, ReviewData,
};
use reviewer_testkit::{numbered_lines, write};
use support::review::{self, Text, applied, id, set, text, view};
use support::scenario::Scenario;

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

/// main ← #1 one ← #2 two ← #3 three, every PR followed:
/// - #1 changes line 10 of `app/models.py`;
/// - #2 adds `app/forms.py` and changes line 30 of `app/views.py`;
/// - #3 changes line 50 of `app/models.py` and reworks #2's line 30.
struct Stack {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    bottom: u64,
    middle: u64,
    top: u64,
}

fn line_ten() -> Text {
    text("app/models.py", "-line 10\n+line ten\n")
}
fn forms() -> Text {
    text("app/forms.py", "+class Form:\n+    pass\n")
}
fn view_thirty() -> Text {
    text("app/views.py", "-view 30\n+view thirty\n")
}
fn view_thirty_reworked() -> Text {
    text("app/views.py", "-view thirty\n+view THIRTY\n")
}
fn line_fifty() -> Text {
    text("app/models.py", "-line 50\n+line fifty\n")
}

impl Stack {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "app",
            vec![
                write("app/models.py", numbered_lines("line", 1..=60)),
                write("app/views.py", numbered_lines("view", 1..=60)),
            ],
        );
        let prs = s.fx.stack(
            "main",
            vec![
                (
                    "one",
                    vec![write("app/models.py", edited("line", &[(10, "line ten")]))],
                ),
                (
                    "two",
                    vec![
                        write("app/forms.py", "class Form:\n    pass\n"),
                        write("app/views.py", edited("view", &[(30, "view thirty")])),
                    ],
                ),
                (
                    "three",
                    vec![
                        write(
                            "app/models.py",
                            edited("line", &[(10, "line ten"), (50, "line fifty")]),
                        ),
                        write("app/views.py", edited("view", &[(30, "view THIRTY")])),
                    ],
                ),
            ],
        );
        let (bottom, middle, top) = (prs[0], prs[1], prs[2]);
        s.publish_with(bottom, |pr| pr.title("Models"));
        s.publish_with(middle, |pr| pr.title("Forms and views"));
        s.publish_with(top, |pr| pr.title("Polish the views"));
        let (core, id) = s.core_with_repository();
        for pr in [bottom, middle, top] {
            core.follow_pull_request(id, pr).unwrap();
        }
        Self {
            s,
            core,
            id,
            bottom,
            middle,
            top,
        }
    }

    /// Applies every block of `pr`'s pinned revision.
    fn apply_all(&self, pr: u64) {
        let view = view(&self.core, self.id, pr);
        self.core
            .apply_blocks(self.id, pr, &review::all(&view))
            .unwrap();
    }

    /// #3 is merged into `two`, then #2 into `one`: the bottom PR now holds the whole stack. The
    /// bottom PR's review moves to the revision that brings.
    fn merge_into_parents(&self) {
        let pr = |number| self.s.repo.pr(number);
        self.s.fx.merge_pr(self.top);
        self.s.github.merge(&pr(self.top));
        self.s
            .github
            .push(&pr(self.middle), &self.s.fx.pr_head(self.middle));
        self.s.fx.merge_pr(self.middle);
        self.s.github.merge(&pr(self.middle));
        self.s
            .github
            .push(&pr(self.bottom), &self.s.fx.pr_head(self.bottom));
        let revision = review::sync_new_revision(&self.core, self.bottom);
        self.core
            .move_to_revision(self.id, self.bottom, revision)
            .unwrap();
    }
}

#[test]
fn blocks_applied_in_upper_prs_stay_applied_once_they_are_merged_into_the_bottom_pr() {
    let st = Stack::new();
    assert_eq!(
        st.core.applied_match_scope(st.id).unwrap(),
        MatchScope::Repository,
        "repository-wide by default"
    );
    for pr in [st.bottom, st.middle, st.top] {
        st.apply_all(pr);
    }
    let top_view = view(&st.core, st.id, st.top);
    assert_eq!(
        review::texts(&top_view),
        set(&[&line_fifty(), &view_thirty_reworked()])
    );
    // Before the merges, nothing of the upper PRs is in the bottom PR's diff.
    let before = view(&st.core, st.id, st.bottom);
    assert_eq!(review::texts(&before), set(&[&line_ten()]));

    st.merge_into_parents();

    let after = view(&st.core, st.id, st.bottom);
    assert_eq!(
        review::texts(&after),
        set(&[
            &line_ten(),
            &line_fifty(),
            &forms(),
            // #2's line 30 as #3 reworked it: a block nobody applied.
            &text("app/views.py", "-view 30\n+view THIRTY\n"),
        ])
    );
    let state = st.core.review_state(st.id, st.bottom).unwrap();
    assert_eq!(
        applied(&after, &state),
        set(&[&line_ten(), &line_fifty(), &forms()]),
        "everything read in the upper PRs stays applied"
    );

    // Where each block was applied, for the badge.
    let source = |text: &Text| {
        let block = id(&after, text);
        state
            .applied
            .iter()
            .find(|applied| applied.id == block)
            .map(|applied| applied.source.clone())
            .unwrap()
    };
    let pinned_head = |pr| {
        st.core
            .followed_pull_request(st.id, pr)
            .unwrap()
            .pinned_revision
            .head_oid
    };
    let fifty = source(&line_fifty());
    assert_eq!(fifty.number, st.top);
    assert_eq!(fifty.head_oid, pinned_head(st.top));
    assert_eq!(fifty.revision, 1);
    assert_eq!(fifty.title.as_deref(), Some("Polish the views"));
    let form = source(&forms());
    assert_eq!(
        (form.number, form.title.as_deref()),
        (st.middle, Some("Forms and views"))
    );
    assert_eq!(form.head_oid, pinned_head(st.middle));
    let ten = source(&line_ten());
    assert_eq!(ten.number, st.bottom, "applied in this PR, at revision 1");
    assert_ne!(ten.head_oid, pinned_head(st.bottom));

    // Once #3 is unfollowed, its title is still known from when the block was applied.
    st.core.unfollow_pull_request(st.id, st.top).unwrap();
    let state = st.core.review_state(st.id, st.bottom).unwrap();
    assert_eq!(
        applied(&after, &state).len(),
        3,
        "records outlive unfollowing"
    );
    let fifty = state
        .applied
        .iter()
        .find(|block| block.id == id(&after, &line_fifty()))
        .unwrap();
    assert_eq!(fifty.source.title.as_deref(), Some("Polish the views"));
    assert!(st.s.github.writes().is_empty(), "applied state stays local");
}

#[test]
fn same_pr_only_matching_ignores_blocks_applied_in_other_prs() {
    let st = Stack::new();
    for pr in [st.bottom, st.middle, st.top] {
        st.apply_all(pr);
    }
    assert_eq!(
        st.core
            .set_applied_match_scope(st.id, MatchScope::SamePr)
            .unwrap(),
        MatchScope::SamePr
    );
    st.merge_into_parents();

    let after = view(&st.core, st.id, st.bottom);
    let state = st.core.review_state(st.id, st.bottom).unwrap();
    assert_eq!(applied(&after, &state), set(&[&line_ten()]));
    assert_eq!(
        (state.progress.applied_blocks, state.progress.total_blocks),
        (1, 4)
    );

    // The setting is per repository, kept across restarts, and switching back loses nothing.
    let core = st.s.open_core();
    assert_eq!(core.applied_match_scope(st.id).unwrap(), MatchScope::SamePr);
    core.set_applied_match_scope(st.id, MatchScope::Repository)
        .unwrap();
    let state = core.review_state(st.id, st.bottom).unwrap();
    assert_eq!(
        applied(&after, &state),
        set(&[&line_ten(), &line_fifty(), &forms()])
    );

    let missing = RepositoryId(st.id.0 + 100);
    for error in [
        core.applied_match_scope(missing).unwrap_err(),
        core.set_applied_match_scope(missing, MatchScope::SamePr)
            .unwrap_err(),
    ] {
        assert!(
            matches!(error, CoreError::RepositoryNotFound { .. }),
            "{error:?}"
        );
    }
}

#[test]
fn unapplying_an_inherited_block_overrides_it_in_this_pr_only() {
    let st = Stack::new();
    for pr in [st.bottom, st.middle, st.top] {
        st.apply_all(pr);
    }
    st.merge_into_parents();
    let after = view(&st.core, st.id, st.bottom);
    let form = id(&after, &forms());

    let state = st
        .core
        .unapply_blocks(st.id, st.bottom, std::slice::from_ref(&form))
        .unwrap();
    assert_eq!(applied(&after, &state), set(&[&line_ten(), &line_fifty()]));
    // The PR it was applied in keeps its state.
    let middle_view = view(&st.core, st.id, st.middle);
    let middle = st.core.review_state(st.id, st.middle).unwrap();
    assert_eq!(
        applied(&middle_view, &middle),
        set(&[&forms(), &view_thirty()])
    );
    // The override survives a restart, and with it the bottom PR's state.
    let core = st.s.open_core();
    let state = core.review_state(st.id, st.bottom).unwrap();
    assert_eq!(applied(&after, &state), set(&[&line_ten(), &line_fifty()]));

    // Applying it here again records it in this PR.
    let state = core
        .apply_blocks(st.id, st.bottom, std::slice::from_ref(&form))
        .unwrap();
    let source = &state
        .applied
        .iter()
        .find(|block| block.id == form)
        .unwrap()
        .source;
    assert_eq!(source.number, st.bottom);
    assert_eq!(
        source.head_oid,
        core.followed_pull_request(st.id, st.bottom)
            .unwrap()
            .pinned_revision
            .head_oid
    );
    assert_eq!(source.title.as_deref(), Some("Models"));

    // A block only this PR applied is simply forgotten.
    let ten = id(&after, &line_ten());
    core.unapply_blocks(st.id, st.bottom, std::slice::from_ref(&ten))
        .unwrap();
    let state = core.review_state(st.id, st.bottom).unwrap();
    assert!(!applied(&after, &state).contains(&line_ten()));
}

#[test]
fn applying_a_file_keeps_the_source_of_its_inherited_blocks() {
    let st = Stack::new();
    st.apply_all(st.top);
    st.merge_into_parents();
    let after = view(&st.core, st.id, st.bottom);
    let models: Vec<_> = review::blocks(&after)
        .into_iter()
        .filter(|(_, (path, _))| path == "app/models.py")
        .map(|(id, _)| id)
        .collect();
    assert_eq!(models.len(), 2);

    let state = st.core.apply_blocks(st.id, st.bottom, &models).unwrap();
    let source_of = |text: &Text| {
        let block = id(&after, text);
        state
            .applied
            .iter()
            .find(|applied| applied.id == block)
            .unwrap()
            .source
            .number
    };
    assert_eq!(source_of(&line_ten()), st.bottom);
    assert_eq!(source_of(&line_fifty()), st.top, "still inherited from #3");
}

#[test]
fn clearing_a_prs_review_forgets_what_was_done_in_it_but_keeps_the_pr() {
    let st = Stack::new();
    st.apply_all(st.middle);
    st.apply_all(st.top);
    st.core
        .create_draft(
            st.id,
            st.top,
            &NewDraft {
                path: "app/models.py".into(),
                target: DraftTarget::File,
                body: "Why fifty?".into(),
            },
        )
        .unwrap();
    st.core
        .queue_outbox_item(
            st.id,
            st.top,
            &NewOutboxItem::Comment {
                body: "Looks good".into(),
            },
        )
        .unwrap();
    let recorded = ReviewData {
        viewed: 2,
        inherited: 0,
        reopened: 0,
        drafts: 1,
        outbox: 1,
    };
    assert_eq!(st.core.review_data(st.id, st.top).unwrap(), recorded);

    assert_eq!(st.core.clear_review_data(st.id, st.top).unwrap(), recorded);

    assert!(st.core.review_data(st.id, st.top).unwrap().is_empty());
    let top = view(&st.core, st.id, st.top);
    let state = st.core.review_state(st.id, st.top).unwrap();
    assert!(
        applied(&top, &state).is_empty(),
        "nothing viewed in #3 any more"
    );
    assert!(
        st.core
            .pull_request_drafts(st.id, st.top)
            .unwrap()
            .is_empty()
    );
    assert!(
        st.core
            .pull_request_outbox(st.id, st.top)
            .unwrap()
            .is_empty()
    );
    // Still followed; the other PRs keep their own review.
    assert_eq!(
        st.core.followed_pull_request(st.id, st.top).unwrap().drafts,
        0
    );
    let middle = view(&st.core, st.id, st.middle);
    let state = st.core.review_state(st.id, st.middle).unwrap();
    assert_eq!(applied(&middle, &state), set(&[&forms(), &view_thirty()]));

    // An unfollowed PR keeps the blocks viewed in it (following it again restores them) until
    // they're cleared.
    st.core.unfollow_pull_request(st.id, st.middle).unwrap();
    assert_eq!(st.core.review_data(st.id, st.middle).unwrap().viewed, 2);
    assert_eq!(
        st.core.clear_review_data(st.id, st.middle).unwrap().viewed,
        2
    );
    st.core.follow_pull_request(st.id, st.middle).unwrap();
    let middle = view(&st.core, st.id, st.middle);
    let state = st.core.review_state(st.id, st.middle).unwrap();
    assert!(applied(&middle, &state).is_empty());
}

#[test]
fn clearing_a_bottom_pr_unviews_what_it_inherited_from_its_upper_prs_here_only() {
    let st = Stack::new();
    for pr in [st.bottom, st.middle, st.top] {
        st.apply_all(pr);
    }
    st.merge_into_parents();
    let after = view(&st.core, st.id, st.bottom);
    // #1 viewed line ten itself; line fifty and the forms show as viewed through #3 and #2.
    let recorded = ReviewData {
        viewed: 1,
        inherited: 2,
        ..ReviewData::default()
    };
    assert_eq!(st.core.review_data(st.id, st.bottom).unwrap(), recorded);

    assert_eq!(
        st.core.clear_review_data(st.id, st.bottom).unwrap(),
        recorded
    );

    let state = st.core.review_state(st.id, st.bottom).unwrap();
    assert!(
        applied(&after, &state).is_empty(),
        "nothing reads as viewed in #1 any more"
    );
    assert_eq!(state.progress.applied_blocks, 0);
    assert!(
        st.core.review_data(st.id, st.bottom).unwrap().is_empty(),
        "nothing left to clear"
    );
    // The upper PRs keep what was viewed in them.
    let middle_view = view(&st.core, st.id, st.middle);
    let middle = st.core.review_state(st.id, st.middle).unwrap();
    assert_eq!(
        applied(&middle_view, &middle),
        set(&[&forms(), &view_thirty()])
    );
    let top_view = view(&st.core, st.id, st.top);
    let top = st.core.review_state(st.id, st.top).unwrap();
    assert_eq!(
        applied(&top_view, &top),
        set(&[&line_fifty(), &view_thirty_reworked()])
    );

    // Viewing an inherited block in #1 again records it there.
    let form = id(&after, &forms());
    let state = st
        .core
        .apply_blocks(st.id, st.bottom, std::slice::from_ref(&form))
        .unwrap();
    assert_eq!(applied(&after, &state), set(&[&forms()]));
    assert_eq!(st.core.review_data(st.id, st.bottom).unwrap().viewed, 1);
    assert!(st.s.github.writes().is_empty(), "applied state stays local");
}
