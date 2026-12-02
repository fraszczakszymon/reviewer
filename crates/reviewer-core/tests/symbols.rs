//! ⌘O's symbol index and search (story 197): every source file at a followed PR's pinned head
//! indexed by blob (once, offline), definitions ranked by how their name matches, `git grep`
//! over the whole tree for text, files by path (⌘⇧O, story 199), and a file read for the viewer;
//! all of it also at the commit the main clone has checked out, with no PR followed (story 201).
//! Driven through the core service API on real fixture repositories.

mod support;

use reviewer_core::{CodeAt, Core, RepositoryId};
use reviewer_structure::DefinitionKind;
use reviewer_testkit::write;
use support::review::sync_new_revision;
use support::scenario::Scenario;

const MODELS: &str = r#"class KYCDocumentRequirement(Base):
    white_label: Mapped[str]
    minimum_validity_months: Mapped[int | None]

    def describe(self):
        return self.white_label
"#;

const SERVICES: &str = r#"from app.models import KYCDocumentRequirement


def plan_shifts(requirement):
    return requirement.describe()
"#;

const TESTS: &str = r#"from app.services import plan_shifts


def plan_shifts_helper():
    return plan_shifts(None)
"#;

const HOOK: &str = r#"export interface Shift {
  id: string;
}

export function useShifts(): Shift[] {
  return [];
}
"#;

struct Pr {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    number: u64,
}

fn pr() -> Pr {
    let s = Scenario::new();
    s.fx.commit(
        "main",
        "base",
        vec![
            write("app/models.py", MODELS),
            write("app/services.py", SERVICES),
            write("app/tests/test_services.py", TESTS),
            write("web/src/useShifts.ts", HOOK),
            write("README.md", "Call plan_shifts to plan.\n"),
            // Noise: never indexed nor searched.
            write("package-lock.json", "{\"plan_shifts\": 1}\n"),
        ],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![write(
            "app/services.py",
            format!("{SERVICES}\n\ndef evaluate_onboarding():\n    return plan_shifts(None)\n"),
        )],
    );
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, number).unwrap();
    Pr {
        s,
        core,
        id,
        number,
    }
}

impl Pr {
    fn at(&self) -> CodeAt {
        CodeAt::PullRequest(self.number)
    }
}

fn names(pr: &Pr, query: &str) -> Vec<(String, String)> {
    pr.core
        .search_symbols(pr.id, pr.at(), query, 50)
        .unwrap()
        .symbols
        .into_iter()
        .map(|symbol| (symbol.qualified, symbol.path))
        .collect()
}

#[test]
fn every_source_file_is_indexed_once_by_blob_offline() {
    let pr = pr();
    pr.s.set_offline(true);
    let first = pr.core.index_symbols(pr.id, pr.at()).unwrap();
    // The Python and TS files; not the README nor the lockfile.
    assert_eq!((first.files, first.parsed), (4, 4));
    assert_eq!(
        first.head,
        pr.core
            .pinned_revision(pr.id, pr.number)
            .unwrap()
            .head
            .to_string()
    );
    // A class, its two fields and method; two functions, a test helper; an interface, a hook.
    assert_eq!(first.symbols, 9);
    // In memory now, and stored: a fresh core reads nothing again.
    assert_eq!(pr.core.index_symbols(pr.id, pr.at()).unwrap().parsed, 0);
    let fresh = pr.s.open_core();
    let again = fresh.index_symbols(pr.id, pr.at()).unwrap();
    assert_eq!(
        (again.files, again.symbols, again.parsed),
        (4, first.symbols, 0)
    );

    // A new revision reads only the file it changed.
    pr.s.set_offline(false);
    let head = pr.s.fx.amend_pr(
        pr.number,
        vec![write(
            "web/src/useShifts.ts",
            format!("{HOOK}export const LIMIT = 3;\n"),
        )],
    );
    pr.s.github.push(&pr.s.repo.pr(pr.number), &head);
    let latest = sync_new_revision(&fresh, pr.number);
    fresh.move_to_revision(pr.id, pr.number, latest).unwrap();
    let moved = fresh.index_symbols(pr.id, pr.at()).unwrap();
    assert_eq!((moved.files, moved.parsed), (4, 1));
    assert_eq!(moved.symbols, first.symbols + 1);
}

#[test]
fn symbols_rank_by_how_their_name_matches() {
    let pr = pr();
    let found = pr
        .core
        .search_symbols(pr.id, pr.at(), "minimum_validity", 50)
        .unwrap();
    let field = &found.symbols[0];
    assert_eq!(
        field.qualified,
        "KYCDocumentRequirement.minimum_validity_months"
    );
    assert_eq!(field.kind, DefinitionKind::Field);
    assert_eq!(
        (field.path.as_str(), field.start_line),
        ("app/models.py", 3)
    );
    assert_eq!(field.matched, (0..16).collect::<Vec<u32>>());
    assert_eq!(found.index.files, 4);

    // Letters in order from word starts; a dotted query matches the dotted name.
    assert_eq!(names(&pr, "kdr")[0].0, "KYCDocumentRequirement");
    assert_eq!(
        names(&pr, "Requirement.desc")[0].0,
        "KYCDocumentRequirement.describe"
    );
    // The definition before the test helper that starts the same way; new code is indexed.
    let plans = names(&pr, "plan_shifts");
    assert_eq!(plans[0], ("plan_shifts".into(), "app/services.py".into()));
    assert!(plans.iter().any(|(name, _)| name == "plan_shifts_helper"));
    assert_eq!(names(&pr, "evaluate")[0].0, "evaluate_onboarding");
    // TS interfaces and hooks.
    let shifts = pr.core.search_symbols(pr.id, pr.at(), "shift", 50).unwrap();
    let kinds: Vec<DefinitionKind> = shifts.symbols.iter().map(|s| s.kind).collect();
    assert_eq!(kinds[0], DefinitionKind::Interface);
    assert!(kinds.contains(&DefinitionKind::Hook));
    assert!(names(&pr, "").is_empty());
    assert!(names(&pr, "nothing_like_it").is_empty());
}

#[test]
fn text_matches_come_from_every_file_but_noise() {
    let pr = pr();
    pr.s.set_offline(true);
    let found = pr.core.search_text(pr.id, pr.at(), "plan_shifts").unwrap();
    let lines: Vec<(&str, u32)> = found
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line))
        .collect();
    assert!(lines.contains(&("README.md", 1)));
    assert!(lines.contains(&("app/services.py", 4)));
    assert!(!lines.iter().any(|(path, _)| *path == "package-lock.json"));
    let readme = found
        .matches
        .iter()
        .find(|m| m.path == "README.md")
        .unwrap();
    assert_eq!(readme.text, "Call plan_shifts to plan.");
    assert!(found.ignore_case && !found.truncated);

    // A capital letter makes case matter; too short a query finds nothing.
    let exact = pr.core.search_text(pr.id, pr.at(), "Call PLAN").unwrap();
    assert!(exact.matches.is_empty() && !exact.ignore_case);
    assert!(
        pr.core
            .search_text(pr.id, pr.at(), "pl")
            .unwrap()
            .matches
            .is_empty()
    );
}

#[test]
fn the_viewer_reads_a_file_at_the_pinned_head() {
    let pr = pr();
    pr.s.set_offline(true);
    let file = pr
        .core
        .symbol_file(pr.id, pr.at(), "app/services.py")
        .unwrap();
    assert_eq!(file.lines[3], "def plan_shifts(requirement):");
    assert!(
        file.lines
            .iter()
            .any(|line| line.contains("evaluate_onboarding"))
    );
    assert!(!file.binary);
    let missing = pr
        .core
        .symbol_file(pr.id, pr.at(), "app/gone.py")
        .unwrap_err();
    assert_eq!(missing.code(), "file_not_in_revision");
}

fn paths(pr: &Pr, query: &str) -> Vec<String> {
    pr.core
        .search_files(pr.id, pr.at(), query, 50)
        .unwrap()
        .files
        .into_iter()
        .map(|file| file.path)
        .collect()
}

#[test]
fn files_rank_by_how_their_path_matches() {
    let pr = pr();
    pr.s.set_offline(true);
    // The file named so first, then one with the name as a word; every file at the head counts.
    let found = pr
        .core
        .search_files(pr.id, pr.at(), "services", 50)
        .unwrap();
    let listed: Vec<&str> = found.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(listed, ["app/services.py", "app/tests/test_services.py"]);
    assert_eq!(found.files[0].matched, (4..12).collect::<Vec<u32>>());
    assert_eq!((found.total, found.searched, found.line), (2, 6, None));

    // Directory parts narrow it; letters in order from word starts; `:line` is kept.
    assert_eq!(paths(&pr, "tests/serv"), ["app/tests/test_services.py"]);
    assert_eq!(paths(&pr, "uss")[0], "web/src/useShifts.ts");
    let at = pr
        .core
        .search_files(pr.id, pr.at(), "services.py:4", 50)
        .unwrap();
    assert_eq!(
        (at.files[0].path.as_str(), at.line),
        ("app/services.py", Some(4))
    );

    // Noise files are found, marked, after the others.
    let noise = pr.core.search_files(pr.id, pr.at(), "package", 50).unwrap();
    assert_eq!(noise.files[0].path, "package-lock.json");
    assert!(noise.files[0].noise);
    assert!(paths(&pr, "").is_empty());
    assert!(paths(&pr, "nothing_like_it").is_empty());
}

#[test]
fn the_main_clone_is_searched_at_the_commit_it_has_checked_out() {
    let pr = pr();
    let (core, id) = (&pr.core, pr.id);
    let main = || CodeAt::MainClone;
    // The clone has `main` as it was cloned: only the README.
    assert!(
        core.search_files(id, main(), "services", 50)
            .unwrap()
            .files
            .is_empty()
    );

    pr.s.fx.user_fetch();
    pr.s.fx
        .clone_git(&["merge", "--quiet", "--ff-only", "origin/main"]);
    pr.s.set_offline(true);
    let index = core.index_symbols(id, main()).unwrap();
    assert_eq!(index.head, pr.s.fx.clone_rev_parse("HEAD"));
    // The PR's head was indexed already: its files that `main` shares aren't read again.
    core.index_symbols(id, pr.at()).unwrap();
    let names = |at: CodeAt, query: &str| -> Vec<String> {
        core.search_symbols(id, at, query, 50)
            .unwrap()
            .symbols
            .into_iter()
            .map(|symbol| symbol.qualified)
            .collect()
    };
    assert_eq!(
        names(main(), "plan_shifts"),
        ["plan_shifts", "plan_shifts_helper"]
    );
    assert!(names(main(), "evaluate_onboarding").is_empty());
    assert_eq!(
        names(pr.at(), "evaluate_onboarding"),
        ["evaluate_onboarding"]
    );
    let found = core.search_files(id, main(), "services", 50).unwrap();
    assert_eq!(found.files[0].path, "app/services.py");
    assert_eq!(found.head, index.head);
    let lines = |at: CodeAt| {
        core.search_text(id, at, "onboarding")
            .unwrap()
            .matches
            .len()
    };
    assert_eq!((lines(main()), lines(pr.at())), (0, 1));
    let file = core.symbol_file(id, main(), "app/services.py").unwrap();
    assert_eq!(file.head, index.head);
    assert!(
        !file
            .lines
            .iter()
            .any(|line| line.contains("evaluate_onboarding"))
    );

    // Checking out another branch there is seen at the next search.
    pr.s.fx
        .clone_git(&["checkout", "--quiet", "--detach", "origin/feature"]);
    assert_eq!(
        names(main(), "evaluate_onboarding"),
        ["evaluate_onboarding"]
    );
    let moved = core.index_symbols(id, main()).unwrap();
    assert_eq!(
        (moved.head, moved.parsed),
        (pr.s.fx.clone_rev_parse("HEAD"), 0)
    );
}

#[test]
fn a_commit_is_searched_as_it_left_the_code() {
    let pr = pr();
    let (core, id) = (&pr.core, pr.id);
    pr.s.set_offline(true);
    let pinned = core.pinned_revision(id, pr.number).unwrap();
    let names = |commit: &reviewer_git::Oid, query: &str| -> Vec<String> {
        core.search_symbols(id, CodeAt::Commit(commit.clone()), query, 50)
            .unwrap()
            .symbols
            .into_iter()
            .map(|symbol| symbol.qualified)
            .collect()
    };
    // The PR's one commit adds the function; its parent (the merge base) doesn't have it.
    assert_eq!(
        names(&pinned.head, "evaluate_onboarding"),
        ["evaluate_onboarding"]
    );
    assert!(names(&pinned.merge_base, "evaluate_onboarding").is_empty());
    let before = CodeAt::Commit(pinned.merge_base.clone());
    let file = core
        .symbol_file(id, before.clone(), "app/services.py")
        .unwrap();
    assert_eq!(file.head, pinned.merge_base.to_string());
    assert!(
        core.search_text(id, before, "onboarding")
            .unwrap()
            .matches
            .is_empty()
    );

    // The app's commands name it by its id; one the clone doesn't have is explained.
    let hex = pinned.head.to_string();
    assert_eq!(
        CodeAt::from_args(Some(pr.number), Some(&hex)).unwrap(),
        CodeAt::Commit(pinned.head.clone())
    );
    assert_eq!(
        CodeAt::from_args(Some(pr.number), None).unwrap(),
        CodeAt::PullRequest(pr.number)
    );
    assert!(CodeAt::from_args(None, Some("HEAD")).is_err());
    let missing = "1".repeat(40);
    let error = core
        .index_symbols(id, CodeAt::from_args(None, Some(&missing)).unwrap())
        .unwrap_err();
    assert!(error.to_string().contains(&missing), "{error}");
}
