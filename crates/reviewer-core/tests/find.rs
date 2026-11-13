//! ⌘F across a PR: the unchanged lines of the changed files that hold a phrase, found with
//! `git grep` on the diff's head commit, driven through the core service API against a
//! `reviewer-testkit` fixture (real git, no network).

use std::sync::Arc;

use reviewer_core::{
    Core, CoreConfig, DiffView, FindRequest, FindResult, FoundLine, RepositoryId, ToolEnv,
};
use reviewer_github::fake::FakeGitHub;
use reviewer_testkit::{Fixture, numbered_lines, write};

struct Setup {
    fx: Fixture,
    core: Core,
    repository: RepositoryId,
}

impl Setup {
    /// `main` has two long files; `feature` changes one line in each and adds a file, so most of
    /// both files is unchanged context the viewer doesn't have.
    fn new() -> Self {
        let fx = Fixture::with_initial_files(vec![
            write("src/app.py", numbered_lines("app", 1..=60)),
            write("src/util.py", numbered_lines("util", 1..=60)),
        ]);
        fx.create_branch("feature", "main");
        let mut app: Vec<String> = numbered_lines("app", 1..=60)
            .lines()
            .map(str::to_owned)
            .collect();
        app[29] = "app thirty, rewritten".into();
        app[49] = "Needle in the app, and another needle".into();
        let mut util: Vec<String> = numbered_lines("util", 1..=60)
            .lines()
            .map(str::to_owned)
            .collect();
        util[4] = "util five, rewritten".into();
        fx.commit(
            "feature",
            "changes",
            vec![
                write("src/app.py", app.join("\n") + "\n"),
                write("src/util.py", util.join("\n") + "\n"),
                write("src/new.py", "needle\n"),
            ],
        );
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

    fn view(&self) -> DiffView {
        self.core
            .diff_between(self.repository, "origin/main", "origin/feature")
            .expect("diff")
    }

    fn find(&self, view: &DiffView, paths: &[&str], phrase: &str, case: bool) -> FindResult {
        self.core
            .find_in_revision(
                self.repository,
                &FindRequest {
                    commit: view.commits.head.clone(),
                    paths: paths.iter().map(|p| p.to_string()).collect(),
                    phrase: phrase.into(),
                    case_sensitive: case,
                    max_files: None,
                },
            )
            .expect("find")
    }
}

fn line(line: u32, count: u32) -> FoundLine {
    FoundLine { line, count }
}

#[test]
fn finds_lines_of_the_changed_files_at_the_head_commit() {
    let setup = Setup::new();
    let view = setup.view();
    let before = setup.fx.snapshot(setup.fx.clone_dir());

    // The files with hidden context, in the order the viewer shows them.
    let found = setup.find(&view, &["src/util.py", "src/app.py"], "NEEDLE", false);
    assert_eq!(found.files.len(), 1);
    assert_eq!(found.files[0].path, "src/app.py");
    assert_eq!(
        found.files[0].lines,
        vec![line(50, 2)],
        "the head's version, both occurrences"
    );
    assert!(!found.truncated);

    let unchanged = setup.find(&view, &["src/util.py", "src/app.py"], "util 4", false);
    let lines: Vec<u32> = unchanged.files[0].lines.iter().map(|l| l.line).collect();
    assert_eq!(unchanged.files[0].path, "src/util.py");
    assert_eq!(
        lines,
        [4, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49],
        "unchanged lines too"
    );

    let exact = setup.find(&view, &["src/app.py"], "Needle", true);
    assert_eq!(exact.files[0].lines, vec![line(50, 1)]);
    assert!(
        setup
            .find(&view, &["src/app.py"], "NEEDLE", true)
            .files
            .is_empty()
    );

    assert_eq!(
        setup.fx.snapshot(setup.fx.clone_dir()),
        before,
        "nothing is checked out"
    );
}

#[test]
fn finds_nothing_for_an_empty_phrase_and_rejects_unknown_commits() {
    let setup = Setup::new();
    let view = setup.view();
    assert_eq!(
        setup.find(&view, &["src/app.py"], "", false),
        FindResult::default()
    );
    assert_eq!(setup.find(&view, &[], "app", false), FindResult::default());

    let request = |commit: &str| FindRequest {
        commit: commit.into(),
        paths: vec!["src/app.py".into()],
        phrase: "app".into(),
        case_sensitive: false,
        max_files: Some(1),
    };
    let not_an_id = setup
        .core
        .find_in_revision(setup.repository, &request("main"))
        .unwrap_err();
    assert!(
        not_an_id.to_string().contains("isn't a commit id"),
        "{not_an_id}"
    );
    let missing = setup
        .core
        .find_in_revision(setup.repository, &request(&"1".repeat(40)))
        .unwrap_err();
    assert!(
        missing.to_string().contains("isn't in your local clone"),
        "{missing}"
    );
}
