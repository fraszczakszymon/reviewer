//! The Guided view's structure of a followed PR, built offline from its pinned revision: the
//! flow's sections, nodes whose blocks map back to the revision's diff, noise files as
//! whole-file nodes, old-side edges from the merge base, and a deterministic result. Driven
//! through the core service API on real fixture repositories.

mod support;

use std::collections::BTreeMap;

use reviewer_core::{
    Core, DiffBlockKind, DiffView, PrStructure, ReadingDirection, RepositoryId, Structure,
};
use reviewer_testkit::{rename, write};
use support::scenario::Scenario;

struct Pr {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    number: u64,
}

impl Pr {
    /// Commits `base` to `main`, `changes` to a feature branch, and follows the PR.
    fn new(base: Vec<reviewer_testkit::Change>, changes: Vec<reviewer_testkit::Change>) -> Self {
        let s = Scenario::new();
        s.fx.commit("main", "base", base);
        s.fx.create_branch("feature", "main");
        s.fx.commit("feature", "feature work", changes);
        let number = s.fx.open_pr("feature", "main");
        s.publish(number);
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, number).expect("follow the PR");
        Self {
            s,
            core,
            id,
            number,
        }
    }

    fn structure(&self, direction: ReadingDirection) -> PrStructure {
        self.core
            .pr_structure(self.id, self.number, direction)
            .expect("build the structure")
    }

    fn view(&self) -> DiffView {
        let revision = self.core.pinned_revision(self.id, self.number).unwrap();
        self.core.diff_revision(self.id, &revision).unwrap()
    }
}

/// Per section (`kind: name`), its files in reading order (a file once per run of steps).
fn section_files(structure: &Structure) -> Vec<(String, Vec<&str>)> {
    structure
        .sections
        .iter()
        .map(|section| {
            let files = section
                .modules
                .iter()
                .flat_map(|m| &m.files)
                .map(|f| f.path.as_str())
                .collect();
            let kind = serde_json::to_value(section.kind).unwrap();
            (
                format!("{}: {}", kind.as_str().unwrap(), section.name),
                files,
            )
        })
        .collect()
}

// ─── Fixtures ────────────────────────────────────────────────────────────────

const SHIFT: &str = "\
class Shift:
    def __init__(self, hours):
        self.hours = hours

    def is_overtime(self):
        return self.hours > 8
";

const COMPUTE_PAY: &str = "\
from modules.payroll.domain.shift import Shift


def compute_pay(hours, rate):
    shift = Shift(hours)
    return hours * rate
";

const REPOSITORY: &str = "\
from modules.payroll.domain.shift import Shift


class ShiftRepository:
    def load(self, row):
        return Shift(row[\"hours\"])
";

const API: &str = "\
from modules.payroll.application.compute_pay import compute_pay


def pay_endpoint(request):
    return {\"pay\": compute_pay(request[\"hours\"], request[\"rate\"])}
";

const HELPERS: &str = "\
def money(amount):
    return f\"{amount:.2f}\"
";

const REPORT: &str = "\
from scripts.helpers import money


def report(total):
    print(money(total))
";

/// A Python modular monolith (`modules/<name>/{domain,application,infrastructure,presentation}`)
/// whose PR touches every layer, a migration (SQL, not parsed), a lockfile (noise), two scripts
/// outside every layer (one using the other) and a pure rename.
fn python_pr() -> Pr {
    Pr::new(
        vec![
            write("modules/payroll/__init__.py", ""),
            write("modules/payroll/domain/shift.py", SHIFT),
            write("modules/payroll/application/compute_pay.py", COMPUTE_PAY),
            write("modules/payroll/infrastructure/repository.py", REPOSITORY),
            write("modules/payroll/presentation/api.py", API),
            write("scripts/helpers.py", HELPERS),
            write("scripts/report.py", REPORT),
            write(
                "poetry.lock",
                "[[package]]\nname = \"a\"\nversion = \"1.0\"\n",
            ),
            write("docs/old.md", "# Payroll\n\nNotes.\n"),
        ],
        vec![
            write(
                "modules/payroll/domain/shift.py",
                SHIFT.replace("> 8", "> 10")
                    + "\n    def overtime_hours(self):\n        return max(0, self.hours - 10)\n",
            ),
            write(
                "modules/payroll/application/compute_pay.py",
                COMPUTE_PAY.replace(
                    "    return hours * rate\n",
                    "    return hours * rate + shift.overtime_hours() * rate / 2\n",
                ),
            ),
            write(
                "modules/payroll/infrastructure/repository.py",
                REPOSITORY.replace("row[\"hours\"]", "row[\"worked_hours\"]"),
            ),
            write(
                "modules/payroll/infrastructure/migrations/0002_worked_hours.sql",
                "ALTER TABLE shifts RENAME COLUMN hours TO worked_hours;\n",
            ),
            write(
                "modules/payroll/presentation/api.py",
                API.replace("{\"pay\":", "{\"currency\": \"EUR\", \"pay\":"),
            ),
            write("scripts/helpers.py", HELPERS.replace(".2f", ".3f")),
            write(
                "scripts/report.py",
                REPORT.replace("print(money(total))", "print(\"Total:\", money(total))"),
            ),
            write(
                "poetry.lock",
                "[[package]]\nname = \"a\"\nversion = \"2.0\"\n",
            ),
            rename("docs/old.md", "docs/new.md"),
        ],
    )
}

const USER_TYPE: &str = "export interface User {\n  id: string;\n  name: string;\n}\n";

const USERS_API: &str = "\
import type { User } from \"../types/user\";

export async function fetchUser(id: string): Promise<User> {
  const response = await fetch(`/users/${id}`);
  return response.json();
}
";

const USE_USER: &str = "\
import { useEffect, useState } from \"react\";
import { fetchUser } from \"../api/users\";
import type { User } from \"../types/user\";

export function useUser(id: string) {
  const [user, setUser] = useState<User | null>(null);
  useEffect(() => {
    fetchUser(id).then(setUser);
  }, [id]);
  return user;
}
";

const USER_CARD: &str = "\
import { useUser } from \"../hooks/useUser\";

export function UserCard({ id }: { id: string }) {
  const user = useUser(id);
  return <div className=\"card\">{user?.name}</div>;
}
";

const PROFILE_ROUTE: &str = "\
import { UserCard } from \"../components/UserCard\";

export function ProfileRoute() {
  return <UserCard id=\"me\" />;
}
";

/// A TS frontend (`types → api → hooks → components → routes`) whose PR touches every layer and
/// its lockfile.
fn ts_pr() -> Pr {
    Pr::new(
        vec![
            write("web/package.json", "{ \"name\": \"web\" }\n"),
            write("web/package-lock.json", "{ \"lockfileVersion\": 3 }\n"),
            write("web/src/types/user.ts", USER_TYPE),
            write("web/src/api/users.ts", USERS_API),
            write("web/src/hooks/useUser.ts", USE_USER),
            write("web/src/components/UserCard.tsx", USER_CARD),
            write("web/src/routes/profile.tsx", PROFILE_ROUTE),
        ],
        vec![
            write(
                "web/package-lock.json",
                "{ \"lockfileVersion\": 3, \"packages\": {} }\n",
            ),
            write(
                "web/src/types/user.ts",
                USER_TYPE.replace("  name: string;\n", "  name: string;\n  email: string;\n"),
            ),
            write(
                "web/src/api/users.ts",
                USERS_API.replace("`/users/${id}`", "`/api/users/${id}`"),
            ),
            write(
                "web/src/hooks/useUser.ts",
                USE_USER.replace("  return user;\n", "  return { user, loading: !user };\n"),
            ),
            write(
                "web/src/components/UserCard.tsx",
                USER_CARD
                    .replace("const user = useUser(id);", "const { user } = useUser(id);")
                    .replace("{user?.name}", "{user?.name} · {user?.email}"),
            ),
            write(
                "web/src/routes/profile.tsx",
                PROFILE_ROUTE.replace("id=\"me\"", "id=\"current\""),
            ),
        ],
    )
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[test]
fn a_python_pr_reads_docs_then_its_thread_then_the_rest() {
    let pr = python_pr();
    let structure = pr.structure(ReadingDirection::DependenciesFirst).structure;
    let expected: Vec<(String, Vec<&str>)> = vec![
        ("intro: Intro".into(), vec!["docs/new.md"]),
        (
            "thread: pay_endpoint".into(),
            vec![
                "modules/payroll/domain/shift.py",
                "modules/payroll/application/compute_pay.py",
                "modules/payroll/presentation/api.py",
            ],
        ),
        // The helper before its user.
        (
            "thread: report".into(),
            vec!["scripts/helpers.py", "scripts/report.py"],
        ),
        (
            "thread: ShiftRepository.load".into(),
            vec!["modules/payroll/infrastructure/repository.py"],
        ),
        (
            "resources: Resources".into(),
            vec!["modules/payroll/infrastructure/migrations/0002_worked_hours.sql"],
        ),
        ("noise: Generated and noise".into(), vec!["poetry.lock"]),
    ];
    assert_eq!(section_files(&structure), expected);
    assert_eq!(
        structure
            .sections
            .iter()
            .map(|s| s.number)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6]
    );
    assert_eq!(structure.sections[1].modules[0].name, "payroll");

    // The SQL migration is a whole-file node.
    let migration = structure
        .node("modules/payroll/infrastructure/migrations/0002_worked_hours.sql#file")
        .expect("the migration is a whole-file node");
    assert_eq!(migration.blocks.len(), 1);
}

#[test]
fn entry_points_first_reads_each_thread_from_its_entry_point() {
    let pr = python_pr();
    let structure = pr.structure(ReadingDirection::EntryPointsFirst).structure;
    let threads: Vec<(String, Vec<&str>)> = section_files(&structure)
        .into_iter()
        .filter(|(name, _)| name.starts_with("thread"))
        .collect();
    let expected: Vec<(String, Vec<&str>)> = vec![
        (
            "thread: pay_endpoint".into(),
            vec![
                "modules/payroll/presentation/api.py",
                "modules/payroll/application/compute_pay.py",
                "modules/payroll/domain/shift.py",
            ],
        ),
        (
            "thread: report".into(),
            vec!["scripts/report.py", "scripts/helpers.py"],
        ),
        (
            "thread: ShiftRepository.load".into(),
            vec!["modules/payroll/infrastructure/repository.py"],
        ),
    ];
    assert_eq!(threads, expected);
    assert_eq!(structure.direction, ReadingDirection::EntryPointsFirst);
}

#[test]
fn a_ts_frontend_pr_reads_from_its_types_to_its_route() {
    let pr = ts_pr();
    let structure = pr.structure(ReadingDirection::DependenciesFirst).structure;
    let expected: Vec<(String, Vec<&str>)> = vec![
        (
            "thread: ProfileRoute".into(),
            vec![
                "web/src/types/user.ts",
                "web/src/api/users.ts",
                "web/src/hooks/useUser.ts",
                "web/src/components/UserCard.tsx",
                "web/src/routes/profile.tsx",
            ],
        ),
        (
            "noise: Generated and noise".into(),
            vec!["web/package-lock.json"],
        ),
    ];
    assert_eq!(section_files(&structure), expected);
    // Changed symbols are nodes, labelled with their kind.
    let ids: Vec<&str> = structure.nodes().map(|n| n.id.as_str()).collect();
    assert!(
        ids.contains(&"web/src/hooks/useUser.ts#hook:useUser"),
        "{ids:?}"
    );
    assert!(
        ids.contains(&"web/src/components/UserCard.tsx#component:UserCard"),
        "{ids:?}"
    );
}

#[test]
fn node_blocks_map_back_to_the_diffs_blocks() {
    for pr in [python_pr(), ts_pr()] {
        let built = pr.structure(ReadingDirection::DependenciesFirst);
        let view = pr.view();
        assert_eq!(built.commits, view.commits);

        // Every block of every node is located in the diff, and every block of the diff belongs
        // to exactly one node.
        let mut owners: BTreeMap<(usize, usize), &str> = BTreeMap::new();
        for node in built.structure.nodes() {
            for key in &node.blocks {
                let at = built
                    .blocks
                    .get(key)
                    .unwrap_or_else(|| panic!("block {key} of {} isn't located", node.id));
                let file = &view.files[at.file];
                assert_eq!(file.blocks[at.block].id, at.id, "{key}");
                assert_eq!(file.path, node.path, "{key}");
                assert_eq!(at.id.path, node.path, "{key}");
                if let Some(hunk) = at.hunk {
                    assert!(file.hunks[hunk].blocks.contains(&at.block), "{key}");
                }
                assert!(
                    owners.insert((at.file, at.block), &node.id).is_none(),
                    "block {key} is in two nodes"
                );
            }
        }
        let total: usize = view.files.iter().map(|f| f.blocks.len()).sum();
        assert_eq!(owners.len(), total, "every diff block is in a node");
        assert_eq!(built.blocks.len(), total);
    }
}

#[test]
fn noise_files_pure_renames_and_unparsed_files_are_whole_file_nodes() {
    let pr = python_pr();
    let built = pr.structure(ReadingDirection::DependenciesFirst);
    let view = pr.view();

    for (path, kind) in [
        ("poetry.lock", DiffBlockKind::Noise),
        ("docs/new.md", DiffBlockKind::PureRename),
    ] {
        let nodes: Vec<_> = built.structure.nodes().filter(|n| n.path == path).collect();
        assert_eq!(nodes.len(), 1, "{path}");
        assert_eq!(nodes[0].id, format!("{path}#file"));
        assert_eq!(nodes[0].blocks.len(), 1, "{path}");
        let at = &built.blocks[&nodes[0].blocks[0]];
        assert_eq!(view.files[at.file].blocks[at.block].kind, kind, "{path}");
        assert_eq!(at.hunk, None, "{path}");
    }
    // Parsed files of the same PR have symbol nodes (one block spans both of `Shift`'s
    // methods, so it goes to the class).
    for id in [
        "modules/payroll/domain/shift.py#class:Shift",
        "modules/payroll/infrastructure/repository.py#method:ShiftRepository.load",
    ] {
        assert!(built.structure.node(id).is_some(), "no node {id}");
    }
}

#[test]
fn the_structure_is_deterministic_and_built_offline() {
    let pr = python_pr();
    let first = pr.structure(ReadingDirection::DependenciesFirst);
    // Cached, then rebuilt from scratch by a fresh core, offline.
    assert_eq!(pr.structure(ReadingDirection::DependenciesFirst), first);
    pr.s.set_offline(true);
    let fresh = pr.s.open_core();
    let rebuilt = fresh
        .pr_structure(pr.id, pr.number, ReadingDirection::DependenciesFirst)
        .expect("build offline");
    assert_eq!(rebuilt, first);
    assert_eq!(
        serde_json::to_string(&rebuilt).unwrap(),
        serde_json::to_string(&first).unwrap()
    );
}

#[test]
fn an_unfollowed_pr_has_no_structure() {
    let pr = python_pr();
    let error = pr
        .core
        .pr_structure(pr.id, pr.number + 1, ReadingDirection::DependenciesFirst)
        .unwrap_err();
    assert_eq!(error.code(), "not_followed");
}
