//! The diff viewer's view model, context and full-file reads, driven through the core service
//! API against `reviewer-testkit` fixture repositories (real git, no network).

use std::sync::Arc;

use reviewer_core::{
    ContextRequest, Core, CoreConfig, DiffFile, DiffFileStatus, DiffGap, DiffLine, DiffLineKind,
    DiffOptions, DiffView, FullFileRequest, RepositoryId, ToolEnv,
};
use reviewer_github::fake::FakeGitHub;
use reviewer_testkit::{
    Fixture, binary_content, delete, numbered_lines, rename, write, write_executable,
};

/// A fixture clone registered in a core that runs git with the fixture's isolated environment.
struct Setup {
    fx: Fixture,
    core: Core,
    repository: RepositoryId,
}

impl Setup {
    fn new(fx: Fixture) -> Self {
        // Registration needs a GitHub remote; the fixture's `origin` is a local path, and is the
        // only remote anything here fetches from.
        fx.clone_git(&[
            "remote",
            "add",
            "upstream",
            "https://github.com/acme/widgets.git",
        ]);
        fx.user_fetch();
        let tools = fx
            .git_env()
            .into_iter()
            .fold(ToolEnv::inherited(), |tools, (key, value)| {
                tools.var(key, value)
            });
        let config = CoreConfig::new(fx.scratch_path("app-data"))
            .tools(tools)
            .github(Arc::new(FakeGitHub::new("reviewer-tester")));
        let core = Core::open(config).expect("open core");
        let repository = core
            .register_repository(fx.clone_dir())
            .expect("register fixture clone")
            .repository
            .id;
        Self {
            fx,
            core,
            repository,
        }
    }

    fn compare(&self, base: &str, head: &str) -> DiffView {
        self.core
            .diff_between(self.repository, base, head)
            .expect("diff between refs")
    }

    fn context(
        &self,
        view: &DiffView,
        path: &str,
        old: u32,
        new: u32,
        count: u32,
    ) -> Vec<DiffLine> {
        self.core
            .diff_context(
                self.repository,
                &ContextRequest {
                    commit: view.commits.head.clone(),
                    path: path.into(),
                    old_start: old,
                    new_start: new,
                    count,
                },
            )
            .expect("read context")
    }

    fn full_file(&self, view: &DiffView, file: &DiffFile) -> Vec<Vec<DiffLine>> {
        self.core
            .diff_full_file(
                self.repository,
                &FullFileRequest {
                    commit: view.commits.head.clone(),
                    path: file.new_path.clone().expect("file has a new path"),
                    gaps: file.gaps.clone(),
                },
            )
            .expect("read full file")
    }
}

fn file<'a>(view: &'a DiffView, path: &str) -> &'a DiffFile {
    view.files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("no {path} in {:?}", paths(view)))
}

fn paths(view: &DiffView) -> Vec<&str> {
    view.files.iter().map(|f| f.path.as_str()).collect()
}

fn gap(old_start: u32, new_start: u32, lines: u32) -> DiffGap {
    DiffGap {
        old_start,
        new_start,
        lines,
    }
}

/// `(kind, old, new, text)` of each line, for compact assertions.
fn simplify(lines: &[DiffLine]) -> Vec<(DiffLineKind, Option<u32>, Option<u32>, &str)> {
    lines
        .iter()
        .map(|l| (l.kind, l.old_line, l.new_line, l.text.as_str()))
        .collect()
}

/// `(old, new, text)` of context lines.
fn numbers_and_texts(lines: &[DiffLine]) -> Vec<(u32, u32, String)> {
    lines
        .iter()
        .map(|l| {
            (
                l.old_line.expect("old number"),
                l.new_line.expect("new number"),
                l.text.clone(),
            )
        })
        .collect()
}

fn context(old: u32, new: u32, text: &str) -> (DiffLineKind, Option<u32>, Option<u32>, &str) {
    (DiffLineKind::Context, Some(old), Some(new), text)
}

/// Lines `prefix 1` … `prefix n`, edited by `edit`.
fn numbered(prefix: &str, n: u32, edit: impl FnOnce(&mut Vec<String>)) -> String {
    let mut lines: Vec<String> = numbered_lines(prefix, 1..=n)
        .lines()
        .map(str::to_owned)
        .collect();
    edit(&mut lines);
    lines.join("\n") + "\n"
}

fn app_new() -> String {
    numbered("app", 100, |lines| {
        lines[9] = "app ten".into();
        lines.remove(59);
        // After the removal, index 79 is old line 81: insert between old lines 80 and 81.
        lines.insert(79, "inserted".into());
    })
}

fn payroll_new() -> String {
    numbered("line", 30, |lines| {
        lines[9] = "line ten".into();
        lines.insert(20, "inserted".into());
    })
}

const NO_EOL_OLD: &str = "a\nb\nc\nd\ne\nf\ng\nh";
const NO_EOL_NEW: &str = "a\nB\nc\nd\ne\nf\ng\nh";

/// A branch with every kind of change, and a base that moved on after it branched off.
fn scenario() -> Setup {
    let fx = Fixture::with_initial_files(vec![
        write("src/service.py", numbered_lines("line", 1..=30)),
        write("docs/guide.md", "# Guide\n\nRead me.\n"),
        write("assets/logo.png", binary_content(1, 200)),
        write("old/legacy.txt", numbered_lines("legacy", 1..=5)),
        write("package-lock.json", numbered_lines("  \"dep\":", 1..=40)),
        write("scripts/run.sh", "#!/bin/sh\necho run\n"),
        write("src/app.py", numbered_lines("app", 1..=100)),
        write("src/tail.py", numbered_lines("tail", 1..=20)),
        write("src/no_eol.txt", NO_EOL_OLD),
    ]);
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "every kind of change",
        vec![
            rename("src/service.py", "src/services/payroll.py"),
            write("src/services/payroll.py", payroll_new()),
            rename("docs/guide.md", "docs/handbook.md"),
            write("assets/logo.png", binary_content(2, 200)),
            delete("old/legacy.txt"),
            write("src/new_module.py", "def answer():\n    return 42\n"),
            write(
                "package-lock.json",
                numbered("  \"dep\":", 40, |lines| {
                    lines[19] = "  \"dep\": 2.0".into()
                }),
            ),
            write_executable("scripts/run.sh", "#!/bin/sh\necho run\n"),
            write("src/app.py", app_new()),
            write(
                "src/tail.py",
                numbered("tail", 20, |lines| lines[18] = "tail nineteen".into()),
            ),
            write("src/no_eol.txt", NO_EOL_NEW),
        ],
    );
    // Base-only work must not show up (three-dot semantics).
    fx.commit(
        "main",
        "unrelated base work",
        vec![
            write("base-only.txt", "base\n"),
            write(
                "src/app.py",
                numbered("app", 100, |lines| lines[0] = "app one".into()),
            ),
        ],
    );
    Setup::new(fx)
}

#[test]
fn lists_every_kind_of_file_change_as_github_would() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");

    assert_eq!(
        paths(&view),
        [
            "assets/logo.png",
            "docs/handbook.md",
            "old/legacy.txt",
            "package-lock.json",
            "scripts/run.sh",
            "src/app.py",
            "src/new_module.py",
            "src/no_eol.txt",
            "src/services/payroll.py",
            "src/tail.py",
        ],
        "three-dot: base-only.txt is not part of the diff"
    );
    let fx = &setup.fx;
    assert_eq!(view.commits.head, fx.branch_tip("feature"));
    assert_eq!(view.commits.base, fx.branch_tip("main"));
    assert_eq!(view.commits.merge_base, fx.rev_parse("main~1"));
    assert_eq!(
        view.additions,
        view.files.iter().map(|f| f.additions).sum::<u32>()
    );
    assert_eq!(
        view.deletions,
        view.files.iter().map(|f| f.deletions).sum::<u32>()
    );

    // Single items: no hunks, nothing to expand.
    let binary = file(&view, "assets/logo.png");
    assert_eq!(binary.status, DiffFileStatus::Modified);
    assert!(binary.binary);
    assert!(binary.hunks.is_empty() && binary.gaps.is_empty() && !binary.hunks_omitted);

    let pure = file(&view, "docs/handbook.md");
    assert_eq!(pure.status, DiffFileStatus::Renamed);
    assert!(pure.pure_rename && !pure.binary);
    assert_eq!(pure.old_path.as_deref(), Some("docs/guide.md"));
    assert_eq!(pure.similarity, Some(100));
    assert!(pure.hunks.is_empty() && pure.gaps.is_empty());
    assert_eq!((pure.additions, pure.deletions), (0, 0));

    let mode = file(&view, "scripts/run.sh");
    assert_eq!(mode.status, DiffFileStatus::Modified);
    assert_eq!(mode.old_mode.as_deref(), Some("100644"));
    assert_eq!(mode.new_mode.as_deref(), Some("100755"));
    assert!(mode.hunks.is_empty() && mode.gaps.is_empty());

    // Whole-file changes: one hunk, nothing hidden around it.
    let deleted = file(&view, "old/legacy.txt");
    assert_eq!(deleted.status, DiffFileStatus::Deleted);
    assert_eq!(deleted.new_path, None);
    assert_eq!((deleted.additions, deleted.deletions), (0, 5));
    assert_eq!(deleted.hunks.len(), 1);
    assert!(
        deleted.hunks[0]
            .lines
            .iter()
            .all(|l| l.kind == DiffLineKind::Removed && l.new_line.is_none())
    );
    assert!(deleted.gaps.is_empty());

    let added = file(&view, "src/new_module.py");
    assert_eq!(added.status, DiffFileStatus::Added);
    assert_eq!(added.old_path, None);
    assert_eq!((added.additions, added.deletions), (2, 0));
    assert_eq!(
        simplify(&added.hunks[0].lines),
        [
            (DiffLineKind::Added, None, Some(1), "def answer():"),
            (DiffLineKind::Added, None, Some(2), "    return 42"),
        ]
    );
    assert!(added.gaps.is_empty());

    // Noise: counted, collapsed, hunks left out of the payload.
    let noise = file(&view, "package-lock.json");
    assert!(noise.noise);
    assert!(noise.hunks.is_empty() && noise.hunks_omitted && noise.gaps.is_empty());
    assert_eq!((noise.additions, noise.deletions), (1, 1));

    // Rename with edits: hunks on the new path, numbered against the old file.
    let renamed = file(&view, "src/services/payroll.py");
    assert_eq!(renamed.status, DiffFileStatus::Renamed);
    assert!(!renamed.pure_rename);
    assert_eq!(renamed.old_path.as_deref(), Some("src/service.py"));
    assert_eq!((renamed.additions, renamed.deletions), (2, 1));
    assert_eq!(renamed.hunks.len(), 2);
    assert_eq!(renamed.hunks[0].header, "@@ -7,7 +7,7 @@");
    assert_eq!(renamed.hunks[1].header, "@@ -18,6 +18,7 @@");
}

#[test]
fn numbers_lines_and_lists_the_gaps_between_hunks() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");
    let app = file(&view, "src/app.py");

    let ranges: Vec<_> = app
        .hunks
        .iter()
        .map(|h| (h.old_start, h.old_lines, h.new_start, h.new_lines))
        .collect();
    assert_eq!(ranges, [(7, 7, 7, 7), (57, 7, 57, 6), (78, 6, 77, 7)]);
    assert_eq!(
        simplify(&app.hunks[1].lines),
        [
            context(57, 57, "app 57"),
            context(58, 58, "app 58"),
            context(59, 59, "app 59"),
            (DiffLineKind::Removed, Some(60), None, "app 60"),
            context(61, 60, "app 61"),
            context(62, 61, "app 62"),
            context(63, 62, "app 63"),
        ]
    );
    assert_eq!(
        simplify(&app.hunks[2].lines[3..5]),
        [
            (DiffLineKind::Added, None, Some(80), "inserted"),
            context(81, 81, "app 81"),
        ]
    );
    // Changed lines point at their change block; the hunk lists it.
    let removed = &app.hunks[1].lines[3];
    let block = removed.block.expect("a removed line belongs to a block");
    assert_eq!(app.hunks[1].blocks, [block]);
    assert!(app.hunks[1].lines[0].block.is_none());

    // Before the first hunk, between hunks (old and new numbering drift apart after the removal)
    // and after the last hunk, up to the end of the 100-line file.
    assert_eq!(
        app.gaps,
        [
            gap(1, 1, 6),
            gap(14, 14, 43),
            gap(64, 63, 14),
            gap(84, 84, 17)
        ]
    );
    assert_eq!(app.new_line_count, Some(100));
    let hidden: u32 = app.gaps.iter().map(|g| g.lines).sum();
    let shown = app
        .hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.new_line.is_some())
        .count() as u32;
    assert_eq!(hidden + shown, 100, "gaps and hunks cover the new file");

    // The last hunk ends the file: no trailing gap, and no blob read needed to know it.
    let tail = file(&view, "src/tail.py");
    assert_eq!(tail.gaps, [gap(1, 1, 15), gap(21, 21, 0)]);
    assert_eq!(tail.new_line_count, Some(20));

    // A file without a final newline still counts its last line.
    let no_eol = file(&view, "src/no_eol.txt");
    assert_eq!(no_eol.gaps, [gap(1, 1, 0), gap(6, 6, 3)]);
    assert_eq!(no_eol.new_line_count, Some(8));
}

#[test]
fn reads_context_at_both_ends_of_a_file() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");

    // Start of the file: the whole first gap.
    let start = setup.context(&view, "src/app.py", 1, 1, 6);
    assert_eq!(
        numbers_and_texts(&start),
        (1..=6)
            .map(|n| (n, n, format!("app {n}")))
            .collect::<Vec<_>>()
    );
    assert!(
        start
            .iter()
            .all(|l| l.kind == DiffLineKind::Context && l.block.is_none())
    );

    // Expanding up from the bottom of a gap whose old and new numbers differ.
    assert_eq!(
        simplify(&setup.context(&view, "src/app.py", 75, 74, 3)),
        [
            context(75, 74, "app 75"),
            context(76, 75, "app 76"),
            context(77, 76, "app 77"),
        ]
    );

    // End of the file: asking for more than is left stops at the last line.
    let end = setup.context(&view, "src/app.py", 84, 84, 20);
    assert_eq!(end.len(), 17);
    assert_eq!(end.first().map(|l| l.text.as_str()), Some("app 84"));
    assert_eq!(simplify(&end[16..]), [context(100, 100, "app 100")]);
    assert!(end.iter().all(|l| !l.no_newline));

    // A last line without a newline says so.
    let no_eol = setup.context(&view, "src/no_eol.txt", 6, 6, 20);
    assert_eq!(
        simplify(&no_eol),
        [context(6, 6, "f"), context(7, 7, "g"), context(8, 8, "h")]
    );
    assert_eq!(
        no_eol.iter().map(|l| l.no_newline).collect::<Vec<_>>(),
        [false, false, true]
    );

    // Past the end there is nothing to read.
    assert!(setup.context(&view, "src/app.py", 101, 101, 20).is_empty());
}

#[test]
fn reads_context_of_a_renamed_file_from_its_new_path() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");
    let renamed = file(&view, "src/services/payroll.py");
    assert_eq!(renamed.gaps, [gap(1, 1, 6), gap(14, 14, 4), gap(24, 25, 7)]);

    let trailing = setup.context(&view, "src/services/payroll.py", 24, 25, 7);
    assert_eq!(
        numbers_and_texts(&trailing),
        (24..=30)
            .map(|old| (old, old + 1, format!("line {old}")))
            .collect::<Vec<_>>()
    );

    // The old path doesn't exist at the head.
    let error = setup
        .core
        .diff_context(
            setup.repository,
            &ContextRequest {
                commit: view.commits.head.clone(),
                path: "src/service.py".into(),
                old_start: 1,
                new_start: 1,
                count: 3,
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("src/service.py"), "{error}");
}

/// Stitch hunks and filled gaps back together; both sides must come out as the real files, with
/// unbroken numbering.
fn assert_full_file_matches(setup: &Setup, view: &DiffView, path: &str, old: &str, new: &str) {
    let file = file(view, path);
    let gaps = setup.full_file(view, file);
    assert_eq!(gaps.len(), file.hunks.len() + 1);
    for (filled, gap) in gaps.iter().zip(&file.gaps) {
        assert_eq!(filled.len() as u32, gap.lines, "{path}: gap {gap:?}");
    }

    let mut stream: Vec<&DiffLine> = Vec::new();
    for (index, hunk) in file.hunks.iter().enumerate() {
        stream.extend(&gaps[index]);
        stream.extend(&hunk.lines);
    }
    stream.extend(gaps.last().into_iter().flatten());

    let side = |number: fn(&DiffLine) -> Option<u32>| {
        let lines: Vec<(u32, &str)> = stream
            .iter()
            .filter_map(|l| number(l).map(|n| (n, l.text.as_str())))
            .collect();
        let numbers: Vec<u32> = lines.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            numbers,
            (1..=lines.len() as u32).collect::<Vec<_>>(),
            "{path}: numbering"
        );
        lines.iter().map(|(_, t)| *t).collect::<Vec<_>>().join("\n")
    };
    assert_eq!(
        side(|l| l.new_line),
        new.trim_end_matches('\n'),
        "{path}: new"
    );
    assert_eq!(
        side(|l| l.old_line),
        old.trim_end_matches('\n'),
        "{path}: old"
    );
}

#[test]
fn full_file_reads_fill_every_gap() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");

    assert_full_file_matches(
        &setup,
        &view,
        "src/app.py",
        &numbered_lines("app", 1..=100),
        &app_new(),
    );
    assert_full_file_matches(
        &setup,
        &view,
        "src/services/payroll.py",
        &numbered_lines("line", 1..=30),
        &payroll_new(),
    );
    assert_full_file_matches(&setup, &view, "src/no_eol.txt", NO_EOL_OLD, NO_EOL_NEW);
}

#[test]
fn a_pinned_revision_gives_the_same_diff_as_its_refs() {
    let setup = scenario();
    let fx = &setup.fx;
    let pr = fx.open_pr("feature", "main");
    // What following the PR does: fetch it into `refs/reviewer/` and pin the revision.
    let repo = reviewer_git::Repo::open(
        reviewer_git::Git::new().with_envs(fx.git_env()),
        fx.clone_dir(),
    )
    .unwrap();
    let revision = repo.fetch_pr("origin", pr, "main").unwrap();

    let pinned = setup
        .core
        .diff_revision(setup.repository, &revision)
        .unwrap();
    assert_eq!(pinned, setup.compare("origin/main", "origin/feature"));
    assert_eq!(pinned.commits.to_revision().unwrap(), revision);
}

#[test]
fn a_noise_file_loads_its_hunks_on_request() {
    let setup = scenario();
    let view = setup.compare("origin/main", "origin/feature");
    let revision = view.commits.to_revision().unwrap();

    let noise = setup
        .core
        .diff_file(setup.repository, &revision, "package-lock.json")
        .unwrap();
    assert!(noise.noise && !noise.hunks_omitted);
    assert_eq!(noise.hunks.len(), 1);
    assert_eq!(noise.hunks[0].header, "@@ -17,7 +17,7 @@");
    assert_eq!(noise.gaps, [gap(1, 1, 16), gap(24, 24, 17)]);

    // Other files come back exactly as the view listed them.
    let app = setup
        .core
        .diff_file(setup.repository, &revision, "src/app.py")
        .unwrap();
    assert_eq!(&app, file(&view, "src/app.py"));
}

#[test]
fn unknown_refs_and_missing_commits_are_explained() {
    let setup = scenario();

    let error = setup
        .core
        .diff_between(setup.repository, "origin/main", "no-such-branch")
        .unwrap_err();
    assert!(error.to_string().contains("no-such-branch"), "{error}");

    let mut commits = setup.compare("origin/main", "origin/feature").commits;
    commits.head = "1".repeat(40);
    let error = setup
        .core
        .diff_revision(setup.repository, &commits.to_revision().unwrap())
        .unwrap_err();
    assert!(error.to_string().contains(&commits.head), "{error}");

    commits.head = "not-a-commit".into();
    assert!(commits.to_revision().is_err());
}

#[test]
fn an_unchanged_branch_has_an_empty_diff() {
    let setup = Setup::new(Fixture::new());
    setup.fx.create_branch("same", "main");
    setup.fx.user_fetch();

    let view = setup.compare("origin/main", "origin/same");
    assert!(view.files.is_empty());
    assert_eq!((view.additions, view.deletions), (0, 0));
}

const HIDE_WHITESPACE: DiffOptions = DiffOptions {
    ignore_whitespace: true,
};

/// `(kind, old, new, text, block)` of a changed line.
type Change<'a> = (
    DiffLineKind,
    Option<u32>,
    Option<u32>,
    &'a str,
    Option<usize>,
);

/// The removed and added lines of a file.
fn changes(file: &DiffFile) -> Vec<Change<'_>> {
    file.hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind != DiffLineKind::Context)
        .map(|l| (l.kind, l.old_line, l.new_line, l.text.as_str(), l.block))
        .collect()
}

#[test]
fn hiding_whitespace_shows_real_changes_on_the_normal_blocks() {
    let setup = Setup::new(Fixture::with_initial_files(vec![
        write("src/indent.py", "def f():\n  return 1\n"),
        write(
            "src/mixed.py",
            numbered("    body", 30, |lines| lines[0] = "def run():".into()),
        ),
    ]));
    setup.fx.create_branch("feature", "main");
    setup.fx.commit(
        "feature",
        "reformat and fix",
        vec![
            // Whitespace only.
            write("src/indent.py", "def f():\n    return 1\n"),
            // One block re-indents line 2 and edits line 3; line 25 only gains a trailing space.
            write(
                "src/mixed.py",
                numbered("    body", 30, |lines| {
                    lines[0] = "def run():".into();
                    lines[1] = "        body 2".into();
                    lines[2] = "    body three".into();
                    lines[24] = "    body 25 ".into();
                }),
            ),
        ],
    );
    setup.fx.user_fetch();
    let normal = setup.compare("origin/main", "origin/feature");
    let hidden = setup
        .core
        .diff_between_with(
            setup.repository,
            "origin/main",
            "origin/feature",
            HIDE_WHITESPACE,
        )
        .expect("diff hiding whitespace");

    assert!(!normal.options.ignore_whitespace);
    assert!(hidden.options.ignore_whitespace);
    assert_eq!(paths(&hidden), paths(&normal), "every file stays listed");
    // The same change blocks in both modes, so applying addresses the same identities.
    for (n, h) in normal.files.iter().zip(&hidden.files) {
        assert_eq!(h.blocks, n.blocks, "{}", n.path);
    }
    // Cached diffs are kept per option: asking again gives each mode its own hunks.
    assert_eq!(setup.compare("origin/main", "origin/feature"), normal);

    // A whitespace-only file: listed, nothing to show.
    let indent = file(&hidden, "src/indent.py");
    assert!(indent.hunks.is_empty() && indent.gaps.is_empty());
    assert_eq!((indent.additions, indent.deletions), (0, 0));
    assert_eq!(file(&normal, "src/indent.py").hunks.len(), 1);

    // Normal: block 0 rewrites lines 2–3, block 1 line 25.
    let before = file(&normal, "src/mixed.py");
    assert_eq!(before.hunks.len(), 2);
    assert_eq!(
        changes(before),
        [
            (DiffLineKind::Removed, Some(2), None, "    body 2", Some(0)),
            (DiffLineKind::Removed, Some(3), None, "    body 3", Some(0)),
            (
                DiffLineKind::Added,
                None,
                Some(2),
                "        body 2",
                Some(0)
            ),
            (
                DiffLineKind::Added,
                None,
                Some(3),
                "    body three",
                Some(0)
            ),
            (
                DiffLineKind::Removed,
                Some(25),
                None,
                "    body 25",
                Some(1)
            ),
            (DiffLineKind::Added, None, Some(25), "    body 25 ", Some(1)),
        ]
    );
    // Hidden: only the real edit, still on block 0; block 1 isn't shown.
    let mixed = file(&hidden, "src/mixed.py");
    assert_eq!(mixed.hunks.len(), 1);
    assert_eq!(
        changes(mixed),
        [
            (DiffLineKind::Removed, Some(3), None, "    body 3", Some(0)),
            (
                DiffLineKind::Added,
                None,
                Some(3),
                "    body three",
                Some(0)
            ),
        ]
    );
    assert_eq!(mixed.hunks[0].blocks, [0]);
    assert_eq!(mixed.hunks[0].header, "@@ -1,6 +1,6 @@");
    assert_eq!((mixed.additions, mixed.deletions), (1, 1));
    assert_eq!((hidden.additions, hidden.deletions), (1, 1));

    // The gaps follow the shown hunk, and read like any other context.
    assert_eq!(mixed.gaps, [gap(1, 1, 0), gap(7, 7, 24)]);
    let after = setup.context(&hidden, "src/mixed.py", 24, 24, 2);
    assert_eq!(
        numbers_and_texts(&after),
        [
            (24, 24, "    body 24".to_owned()),
            (25, 25, "    body 25 ".to_owned())
        ]
    );

    // Loading a file on its own takes the view's options.
    let revision = hidden.commits.to_revision().unwrap();
    let alone = setup
        .core
        .diff_file_with(setup.repository, &revision, "src/mixed.py", hidden.options)
        .unwrap();
    assert_eq!(&alone, mixed);
}
