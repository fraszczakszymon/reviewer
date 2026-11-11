//! Applying change blocks of a followed PR, driven through the core service API against real
//! fixture repositories and the fake GitHub.

mod support;

use reviewer_core::{
    AppliedState, BlockId, Core, CoreError, DiffBlockKind, DiffFile, DiffView, FileProgress,
    RepositoryId, ReviewState,
};
use reviewer_testkit::{binary_content, numbered_lines, rename, write};
use support::scenario::Scenario;

use AppliedState::{Applied, PartiallyApplied, Unapplied};

/// `src/app.py` before the PR: 40 numbered lines.
fn app_py() -> String {
    numbered_lines("line", 1..=40)
}

/// `src/dup.py`: the same line twice, far enough apart to land in separate hunks.
fn dup_py(flag: &str) -> String {
    let mut lines: Vec<String> = (1..=30).map(|n| format!("step({n})")).collect();
    lines[4] = format!("flag = {flag}");
    lines[24] = format!("flag = {flag}");
    lines.join("\n") + "\n"
}

/// `package-lock.json` (a noise file) with `changed` lines rewritten.
fn lockfile(changed: &[u32]) -> String {
    (1..=60)
        .map(|n| {
            if changed.contains(&n) {
                format!("  \"dep-{n}\": \"2.0.0\",\n")
            } else {
                format!("  \"dep-{n}\": \"1.0.0\",\n")
            }
        })
        .collect()
}

/// A followed PR with one file of each kind:
/// - `src/app.py`: two display hunks, the second holding two blocks (lines 30 and 32);
/// - `src/dup.py`: two identical blocks in separate hunks;
/// - `assets/logo.png`: a binary change;
/// - `docs/new.md`: a pure rename of `docs/old.md`;
/// - `package-lock.json`: a noise file with two hunks;
/// - `src/new.py`: an added file.
struct Review {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
}

impl Review {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base files",
            vec![
                write("src/app.py", app_py()),
                write("src/dup.py", dup_py("False")),
                write("assets/logo.png", binary_content(1, 300)),
                write("docs/old.md", "# Notes\n\nSome notes.\n"),
                write("package-lock.json", lockfile(&[])),
            ],
        );
        s.fx.create_branch("feature", "main");
        let app = app_py()
            .replace("line 5\n", "line five\n")
            .replace("line 30\n", "line thirty\n")
            .replace("line 32\n", "line thirty-two\n");
        s.fx.commit(
            "feature",
            "feature work",
            vec![
                write("src/app.py", app),
                write("src/dup.py", dup_py("True")),
                write("assets/logo.png", binary_content(2, 300)),
                rename("docs/old.md", "docs/new.md"),
                write("package-lock.json", lockfile(&[3, 50])),
                write("src/new.py", "print('new')\n"),
            ],
        );
        let pr = s.fx.open_pr("feature", "main");
        s.publish(pr);
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow the PR");
        Self { s, core, id, pr }
    }

    fn view(&self) -> DiffView {
        let revision = self.core.pinned_revision(self.id, self.pr).unwrap();
        self.core.diff_revision(self.id, &revision).unwrap()
    }

    fn state(&self) -> ReviewState {
        self.core.review_state(self.id, self.pr).unwrap()
    }

    fn apply(&self, blocks: &[BlockId]) -> ReviewState {
        self.core.apply_blocks(self.id, self.pr, blocks).unwrap()
    }

    fn unapply(&self, blocks: &[BlockId]) -> ReviewState {
        self.core.unapply_blocks(self.id, self.pr, blocks).unwrap()
    }
}

fn file<'a>(view: &'a DiffView, path: &str) -> &'a DiffFile {
    view.files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("no {path} in the diff"))
}

/// The identities of a display hunk's blocks, as the UI sends them.
fn hunk_blocks(view: &DiffView, path: &str, hunk: usize) -> Vec<BlockId> {
    let file = file(view, path);
    file.hunks[hunk]
        .blocks
        .iter()
        .map(|&index| file.blocks[index].id.clone())
        .collect()
}

fn file_blocks(view: &DiffView, path: &str) -> Vec<BlockId> {
    file(view, path)
        .blocks
        .iter()
        .map(|block| block.id.clone())
        .collect()
}

fn progress<'a>(state: &'a ReviewState, path: &str) -> &'a FileProgress {
    state
        .progress
        .files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("no progress for {path}"))
}

fn applied_ids(state: &ReviewState) -> Vec<BlockId> {
    state.applied.iter().map(|block| block.id.clone()).collect()
}

/// `(state, hunk states, applied/total hunks)` of a file.
fn summary(state: &ReviewState, path: &str) -> (AppliedState, Vec<AppliedState>, (u32, u32)) {
    let file = progress(state, path);
    (
        file.state,
        file.hunks.clone(),
        (file.applied_hunks, file.total_hunks),
    )
}

#[test]
fn applying_and_unapplying_a_hunk() {
    let r = Review::new();
    let view = r.view();
    let initial = r.state();
    assert!(initial.applied.is_empty());
    assert_eq!(initial.commits, view.commits);
    assert_eq!(
        summary(&initial, "src/app.py"),
        (Unapplied, vec![Unapplied, Unapplied], (0, 2))
    );

    let hunk = hunk_blocks(&view, "src/app.py", 0);
    assert_eq!(hunk.len(), 1);
    let applied = r.apply(&hunk);
    assert_eq!(applied_ids(&applied), hunk);
    let source = &applied.applied[0].source;
    assert_eq!((source.number, source.revision), (r.pr, 1));
    assert_eq!(source.head_oid, r.s.fx.pr_head(r.pr));
    assert!(!source.applied_at.is_empty());
    assert_eq!(
        summary(&applied, "src/app.py"),
        (PartiallyApplied, vec![Applied, Unapplied], (1, 2))
    );
    let app = progress(&applied, "src/app.py");
    assert_eq!((app.applied_blocks, app.total_blocks), (1, 3));
    // Reading it back gives the same state.
    assert_eq!(r.state(), applied);

    // Applying again changes nothing; identities that aren't in the revision are ignored.
    let unknown = BlockId {
        path: "src/app.py".into(),
        hash: "0".repeat(64),
        occurrence: 0,
    };
    assert_eq!(r.apply(&[hunk[0].clone(), unknown]), applied);

    let unapplied = r.unapply(&hunk);
    assert!(unapplied.applied.is_empty());
    assert_eq!(
        summary(&unapplied, "src/app.py"),
        (Unapplied, vec![Unapplied, Unapplied], (0, 2))
    );

    // Applied state stays on this machine.
    assert!(r.s.github.writes().is_empty());
}

#[test]
fn applying_and_unapplying_a_file() {
    let r = Review::new();
    let view = r.view();
    let blocks = file_blocks(&view, "src/app.py");
    assert_eq!(blocks.len(), 3);

    let applied = r.apply(&blocks);
    assert_eq!(applied_ids(&applied), blocks);
    assert_eq!(
        summary(&applied, "src/app.py"),
        (Applied, vec![Applied, Applied], (2, 2))
    );
    // Other files are untouched.
    assert_eq!(
        summary(&applied, "src/dup.py"),
        (Unapplied, vec![Unapplied, Unapplied], (0, 2))
    );
    assert_eq!(applied.progress.applied_files, 1);

    let unapplied = r.unapply(&blocks);
    assert_eq!(
        summary(&unapplied, "src/app.py"),
        (Unapplied, vec![Unapplied, Unapplied], (0, 2))
    );
    assert_eq!(unapplied.progress.applied_files, 0);
    assert!(r.s.github.writes().is_empty());
}

#[test]
fn applied_state_persists_across_restarts() {
    let r = Review::new();
    let view = r.view();
    let hunk = hunk_blocks(&view, "src/app.py", 1);
    let file = file_blocks(&view, "src/new.py");
    let before = r.apply(&[hunk.clone(), file.clone()].concat());
    drop(r.core);

    let core = r.s.open_core();
    let after = core.review_state(r.id, r.pr).unwrap();
    assert_eq!(after, before);
    assert_eq!(applied_ids(&after), [hunk, file].concat());
    assert_eq!(
        summary(&after, "src/app.py"),
        (PartiallyApplied, vec![Unapplied, Applied], (1, 2))
    );
}

#[test]
fn progress_counts_hunks_files_and_blocks() {
    let r = Review::new();
    let view = r.view();
    let initial = r.state();
    let totals = |state: &ReviewState| {
        let p = &state.progress;
        (
            (p.applied_files, p.total_files),
            (p.applied_hunks, p.total_hunks),
            (p.applied_blocks, p.total_blocks),
        )
    };
    // app 2 hunks/3 blocks, dup 2/2, new.py 1/1, and the binary, rename and noise files 1/1 each.
    assert_eq!(initial.progress.files.len(), view.files.len());
    assert_eq!(totals(&initial), ((0, 6), (0, 8), (0, 9)));

    // One of the two blocks of app.py's second hunk: the hunk is only partially applied.
    let second = hunk_blocks(&view, "src/app.py", 1);
    assert_eq!(second.len(), 2);
    let partial = r.apply(&second[..1]);
    assert_eq!(
        summary(&partial, "src/app.py"),
        (PartiallyApplied, vec![Unapplied, PartiallyApplied], (0, 2))
    );
    assert_eq!(totals(&partial), ((0, 6), (0, 8), (1, 9)));

    // A whole file and the rest of that hunk.
    let state = r.apply(&[file_blocks(&view, "src/new.py"), second[1..].to_vec()].concat());
    assert_eq!(totals(&state), ((1, 6), (2, 8), (3, 9)));
    assert_eq!(
        summary(&state, "src/new.py"),
        (Applied, vec![Applied], (1, 1))
    );
    assert_eq!(r.core.review_progress(r.id, r.pr).unwrap(), state.progress);
}

#[test]
fn a_block_stays_applied_after_a_rebase_that_only_shifts_lines() {
    let r = Review::new();
    let view = r.view();
    let first = hunk_blocks(&view, "src/app.py", 0);
    r.apply(&first);

    // The base gains lines just above the change, so its line numbers and its context move.
    let base = app_py().replace("line 2\n", "line 2\nnew a\nnew b\nnew c\n");
    r.s.fx.commit(
        "main",
        "lines above the change",
        vec![write("src/app.py", base)],
    );
    r.s.fx.rebase_pr(r.pr);
    let rebased = r
        .core
        .open_git_repo(r.id)
        .unwrap()
        .fetch_pr("origin", r.pr, "main")
        .unwrap();
    assert_ne!(rebased, r.core.pinned_revision(r.id, r.pr).unwrap());

    let moved = r.core.diff_revision(r.id, &rebased).unwrap();
    let (old_hunk, new_hunk) = (
        &file(&view, "src/app.py").hunks[0],
        &file(&moved, "src/app.py").hunks[0],
    );
    assert_eq!(new_hunk.new_start, old_hunk.new_start + 3);
    assert_ne!(
        new_hunk.lines.first().map(|l| &l.text),
        old_hunk.lines.first().map(|l| &l.text),
        "the context changed too"
    );
    assert_eq!(hunk_blocks(&moved, "src/app.py", 0), first);

    let state = r.core.review_state_at(r.id, r.pr, &rebased).unwrap();
    assert_eq!(applied_ids(&state), first);
    assert_eq!(state.applied[0].source.revision, 1);
    assert_eq!(
        summary(&state, "src/app.py"),
        (PartiallyApplied, vec![Applied, Unapplied], (1, 2))
    );
}

#[test]
fn identical_blocks_are_applied_independently() {
    let r = Review::new();
    let view = r.view();
    let (first, second) = (
        hunk_blocks(&view, "src/dup.py", 0),
        hunk_blocks(&view, "src/dup.py", 1),
    );
    assert_eq!(first[0].hash, second[0].hash);
    assert_eq!((first[0].occurrence, second[0].occurrence), (0, 1));

    let state = r.apply(&first);
    assert_eq!(
        summary(&state, "src/dup.py"),
        (PartiallyApplied, vec![Applied, Unapplied], (1, 2))
    );

    r.apply(&second);
    let state = r.unapply(&first);
    assert_eq!(
        summary(&state, "src/dup.py"),
        (PartiallyApplied, vec![Unapplied, Applied], (1, 2))
    );
    assert_eq!(applied_ids(&state), second);
}

#[test]
fn binary_renames_and_noise_files_count_as_one_block() {
    let r = Review::new();
    let view = r.view();
    for (path, kind) in [
        ("assets/logo.png", DiffBlockKind::Binary),
        ("docs/new.md", DiffBlockKind::PureRename),
        ("package-lock.json", DiffBlockKind::Noise),
    ] {
        let shown = file(&view, path);
        let kinds: Vec<DiffBlockKind> = shown.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [kind], "{path}");
        assert!(shown.hunks.is_empty(), "{path} is shown as a single item");
        assert_eq!(shown.blocks[0].id.path, path);
    }
    // The noise file's diff, once loaded, has two hunks that both show its one block.
    let revision = r.core.pinned_revision(r.id, r.pr).unwrap();
    let lockfile = r
        .core
        .diff_file(r.id, &revision, "package-lock.json")
        .unwrap();
    let hunk_blocks: Vec<&[usize]> = lockfile.hunks.iter().map(|h| h.blocks.as_slice()).collect();
    assert_eq!(hunk_blocks, [&[0][..], &[0][..]]);
    assert_eq!(lockfile.blocks, file(&view, "package-lock.json").blocks);

    let initial = r.state();
    for path in ["assets/logo.png", "docs/new.md", "package-lock.json"] {
        assert_eq!(
            summary(&initial, path),
            (Unapplied, vec![], (0, 1)),
            "{path}"
        );
        let file = progress(&initial, path);
        assert_eq!((file.applied_blocks, file.total_blocks), (0, 1));
    }

    let state = r.apply(
        &["assets/logo.png", "docs/new.md", "package-lock.json"]
            .iter()
            .flat_map(|path| file_blocks(&view, path))
            .collect::<Vec<_>>(),
    );
    for path in ["assets/logo.png", "docs/new.md", "package-lock.json"] {
        assert_eq!(summary(&state, path), (Applied, vec![], (1, 1)), "{path}");
    }
    assert_eq!(state.progress.applied_files, 3);
    assert_eq!(state.progress.applied_hunks, 3);
}

#[test]
fn only_followed_prs_have_a_review_state() {
    let r = Review::new();
    let view = r.view();
    let blocks = file_blocks(&view, "src/app.py");
    r.core.unfollow_pull_request(r.id, r.pr).unwrap();

    for error in [
        r.core.review_state(r.id, r.pr).unwrap_err(),
        r.core.apply_blocks(r.id, r.pr, &blocks).unwrap_err(),
        r.core.unapply_blocks(r.id, r.pr, &blocks).unwrap_err(),
    ] {
        assert!(
            matches!(error, CoreError::NotFollowed { number, .. } if number == r.pr),
            "{error:?}"
        );
    }
}
