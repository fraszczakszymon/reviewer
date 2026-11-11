//! Ordering: dependencies first within layers, cycles, hops through unchanged code,
//! wrong-direction flags, depth fallback, the direction toggle, split files, determinism.

mod support;

use reviewer_structure::{Direction, Hop, LayerRef, StructureOptions};
use support::fixtures::{no_preset, python_clean_architecture, ts_frontend};
use support::{
    Fixture, depends_on, layer_names, layer_node_ids, node, node_ids, position, used_by,
};

/// Unchanged files that make the Python preset apply.
fn python_layout(f: Fixture) -> Fixture {
    f.unchanged("modules/numbers/application/__init__.py", "")
        .unchanged("modules/numbers/domain/__init__.py", "")
}

#[test]
fn the_payroll_change_reads_from_the_domain_up() {
    let s = python_clean_architecture().build();
    assert_eq!(
        node_ids(&s),
        [
            "modules/payroll/domain/shift.py#module",
            "modules/payroll/domain/shift.py#method:ShiftCalculator.compute",
            "modules/payroll/application/compute_payroll.py#method:ComputePayroll.execute",
            "modules/payroll/infrastructure/migrations/0002_overtime.sql#file",
            "modules/payroll/infrastructure/sql_repository.py#method:SqlShiftRepository.for_employee",
            "modules/payroll/presentation/api.py#function:get_payroll",
        ]
    );
    assert_eq!(
        depends_on(
            &s,
            "modules/payroll/presentation/api.py#function:get_payroll"
        ),
        ["modules/payroll/application/compute_payroll.py#method:ComputePayroll.execute"]
    );
    assert_eq!(
        used_by(
            &s,
            "modules/payroll/application/compute_payroll.py#method:ComputePayroll.execute"
        ),
        ["modules/payroll/presentation/api.py#function:get_payroll"]
    );
}

#[test]
fn within_a_layer_what_is_used_comes_before_what_uses_it() {
    let fixture = python_layout(Fixture::new())
        .modified(
            "modules/numbers/application/a_service.py",
            r#"
from modules.numbers.application.b_rules import check


def handle(cmd):
    return validate(cmd) and store(cmd)


def validate(cmd):
    return check(cmd)


def store(cmd):
    return cmd
"#,
            r#"
from modules.numbers.application.b_rules import check


def handle(cmd):
    return validate(cmd) and store(cmd) and True


def validate(cmd):
    return check(cmd) is not None


def store(cmd):
    return [cmd]
"#,
        )
        .modified(
            "modules/numbers/application/b_rules.py",
            "def check(cmd):\n    return cmd\n",
            "def check(cmd):\n    return cmd or None\n",
        );
    let s = fixture.build();
    // b_rules.py comes before a_service.py although its path sorts after; `handle`, first in
    // its file, comes after the two functions it calls.
    assert_eq!(
        layer_node_ids(&s, "application"),
        [
            "modules/numbers/application/b_rules.py#function:check",
            "modules/numbers/application/a_service.py#function:validate",
            "modules/numbers/application/a_service.py#function:store",
            "modules/numbers/application/a_service.py#function:handle",
        ]
    );

    // Entry points first: what uses comes before what's used; ties still read top to bottom.
    let s = fixture.entry_points_first();
    assert_eq!(
        layer_node_ids(&s, "application"),
        [
            "modules/numbers/application/a_service.py#function:handle",
            "modules/numbers/application/a_service.py#function:validate",
            "modules/numbers/application/a_service.py#function:store",
            "modules/numbers/application/b_rules.py#function:check",
        ]
    );
}

#[test]
fn a_cycle_is_collapsed_into_one_group() {
    let fixture = python_layout(Fixture::new())
        .modified(
            "modules/numbers/domain/even.py",
            "from modules.numbers.domain.odd import is_odd\n\n\ndef is_even(n):\n    return n == 0 or is_odd(n - 1)\n",
            "from modules.numbers.domain.odd import is_odd\n\n\ndef is_even(n):\n    return n <= 0 or is_odd(n - 1)\n",
        )
        .modified(
            "modules/numbers/domain/odd.py",
            "from modules.numbers.domain.even import is_even\n\n\ndef is_odd(n):\n    return n != 0 and is_even(n - 1)\n",
            "from modules.numbers.domain.even import is_even\n\n\ndef is_odd(n):\n    return n > 0 and is_even(n - 1)\n",
        )
        .modified(
            "modules/numbers/domain/describe.py",
            "from modules.numbers.domain.even import is_even\n\n\ndef parity(n):\n    return 'even' if is_even(n) else 'odd'\n",
            "from modules.numbers.domain.even import is_even\n\n\ndef parity(n):\n    return 'E' if is_even(n) else 'O'\n",
        );
    let s = fixture.build();
    let even = "modules/numbers/domain/even.py#function:is_even";
    let odd = "modules/numbers/domain/odd.py#function:is_odd";
    let parity = "modules/numbers/domain/describe.py#function:parity";
    assert_eq!(layer_node_ids(&s, "domain"), [even, odd, parity]);
    assert_eq!(node(&s, even).cycle, Some(1));
    assert_eq!(node(&s, odd).cycle, Some(1));
    assert_eq!(node(&s, parity).cycle, None);

    let s = fixture.entry_points_first();
    assert_eq!(layer_node_ids(&s, "domain"), [parity, even, odd]);
}

#[test]
fn dependencies_are_followed_through_up_to_two_unchanged_symbols() {
    let fixture = Fixture::new()
        .modified("app/core.py", "def target():\n    return 1\n", "def target():\n    return 2\n")
        .unchanged(
            "app/helpers.py",
            r#"
from app.core import target


def x1():
    return target()


def y1():
    return y2()


def y2():
    return target()


def z1():
    return z2()


def z2():
    return z3()


def z3():
    return target()
"#,
        )
        .modified(
            "app/entry.py",
            "from app.helpers import x1, y1, z1\n\n\ndef one_hop():\n    return x1()\n\n\ndef two_hops():\n    return y1()\n\n\ndef three_hops():\n    return z1()\n",
            "from app.helpers import x1, y1, z1\n\n\ndef one_hop():\n    return x1() + 1\n\n\ndef two_hops():\n    return y1() + 1\n\n\ndef three_hops():\n    return z1() + 1\n",
        );
    let s = fixture.build();
    let hop = |symbol: &str| Hop {
        path: "app/helpers.py".into(),
        symbol: symbol.into(),
    };
    let link = |id: &str| node(&s, id).depends_on.clone();

    let one = link("app/entry.py#function:one_hop");
    assert_eq!(
        (one.len(), one[0].node.as_str()),
        (1, "app/core.py#function:target")
    );
    assert_eq!(one[0].via, [hop("x1")]);
    let two = link("app/entry.py#function:two_hops");
    assert_eq!(two[0].via, [hop("y1"), hop("y2")]);
    assert!(link("app/entry.py#function:three_hops").is_empty());

    // The dependency side lists the same paths.
    let users = &node(&s, "app/core.py#function:target").used_by;
    assert_eq!(
        users.iter().map(|l| l.node.as_str()).collect::<Vec<_>>(),
        [
            "app/entry.py#function:one_hop",
            "app/entry.py#function:two_hops"
        ]
    );
    assert_eq!(users[1].via, [hop("y1"), hop("y2")]);

    // The payroll use case reaches the calculator through the unchanged overtime policy.
    let s = python_clean_architecture().build();
    let execute = node(
        &s,
        "modules/payroll/application/compute_payroll.py#method:ComputePayroll.execute",
    );
    assert_eq!(
        execute.depends_on[0].node,
        "modules/payroll/domain/shift.py#method:ShiftCalculator.compute"
    );
    assert_eq!(
        execute.depends_on[0].via,
        [Hop {
            path: "modules/payroll/domain/policies.py".into(),
            symbol: "apply_overtime_policy".into()
        }]
    );
}

#[test]
fn a_dependency_against_the_layer_order_is_flagged() {
    let fixture = Fixture::new()
        .modified(
            "modules/payroll/domain/shift.py",
            "class Shift:\n    def is_current(self):\n        return True\n",
            "from modules.payroll.infrastructure.clock import utc_now\n\n\nclass Shift:\n    def is_current(self):\n        return self.ends_at > utc_now()\n",
        )
        .modified("modules/payroll/infrastructure/clock.py", "def utc_now():\n    return 0\n", "def utc_now():\n    return 1\n")
        .modified(
            "modules/payroll/presentation/api.py",
            "from modules.payroll.infrastructure.clock import utc_now\n\n\ndef status():\n    return utc_now()\n",
            "from modules.payroll.infrastructure.clock import utc_now\n\n\ndef status():\n    return {'now': utc_now()}\n",
        );
    let s = fixture.build();
    assert_eq!(
        layer_names(&s),
        ["domain", "infrastructure", "presentation"]
    );

    let shift = node(
        &s,
        "modules/payroll/domain/shift.py#method:Shift.is_current",
    );
    assert!(shift.wrong_direction);
    assert_eq!(shift.depends_on.len(), 1);
    assert!(shift.depends_on[0].wrong_direction);

    // Presentation → infrastructure follows the layer order.
    let status = node(&s, "modules/payroll/presentation/api.py#function:status");
    assert!(!status.wrong_direction);
    let clock = node(
        &s,
        "modules/payroll/infrastructure/clock.py#function:utc_now",
    );
    assert!(!clock.wrong_direction);
    let flags: Vec<(&str, bool)> = clock
        .used_by
        .iter()
        .map(|l| (l.node.as_str(), l.wrong_direction))
        .collect();
    assert_eq!(
        flags,
        [
            (
                "modules/payroll/domain/shift.py#method:Shift.is_current",
                true
            ),
            ("modules/payroll/presentation/api.py#function:status", false),
        ]
    );
}

#[test]
fn files_matching_no_rule_are_placed_by_graph_depth() {
    let s = no_preset().build();
    assert_eq!(
        layer_node_ids(&s, "depth 1"),
        [
            "README.md#file",
            "tool/report.py#function:title",
            "tool/storage.py#function:load_rows"
        ]
    );
    assert_eq!(
        layer_node_ids(&s, "depth 2"),
        ["tool/report.py#function:run_report"]
    );
    assert_eq!(layer_node_ids(&s, "depth 3"), ["tool/cli.py#function:main"]);
    // Grouped by module within a layer: the root, then `tool`.
    let modules: Vec<&str> = s.layers[0]
        .modules
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(modules, ["(root)", "tool"]);
}

#[test]
fn unmatched_files_follow_the_rule_layers() {
    let fixture = python_clean_architecture().modified(
        "app/main.py",
        r#"
from fastapi import FastAPI

from modules.payroll.presentation.api import router

app = FastAPI()
app.include_router(router)
"#,
        r#"
from fastapi import FastAPI

from modules.payroll.presentation.api import router

app = FastAPI(title="Payroll")
app.include_router(router)
"#,
    );
    let s = fixture.build();
    assert_eq!(
        layer_names(&s),
        [
            "domain",
            "application",
            "infrastructure",
            "presentation",
            "depth 1"
        ]
    );
    assert_eq!(layer_node_ids(&s, "depth 1"), ["app/main.py#module"]);
    assert_eq!(s.layers[4].rank, 4);
}

#[test]
fn entry_points_first_reverses_layers_and_dependencies() {
    let fixture = python_clean_architecture();
    let s = fixture.entry_points_first();
    assert_eq!(s.direction, Direction::EntryPointsFirst);
    assert_eq!(
        layer_names(&s),
        ["presentation", "infrastructure", "application", "domain"]
    );
    assert_eq!(
        s.layers.iter().map(|l| l.number).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(
        layer_node_ids(&s, "domain"),
        [
            "modules/payroll/domain/shift.py#method:ShiftCalculator.compute",
            "modules/payroll/domain/shift.py#module"
        ]
    );
    // Ranks and flags don't depend on the reading direction.
    assert_eq!(s.layers[0].rank, 3);

    let s = no_preset().entry_points_first();
    assert_eq!(layer_names(&s), ["depth 3", "depth 2", "depth 1"]);
    assert!(
        position(&s, "tool/cli.py#function:main")
            < position(&s, "tool/storage.py#function:load_rows")
    );
}

#[test]
fn a_file_split_across_layers_shows_its_own_nodes_with_also_in_links() {
    let s = no_preset().build();
    let file_in = |layer: usize| {
        s.layers[layer]
            .modules
            .iter()
            .flat_map(|m| &m.files)
            .find(|f| f.path == "tool/report.py")
            .expect("report.py")
    };
    let first = file_in(0);
    assert_eq!(
        first
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["tool/report.py#function:title"]
    );
    assert_eq!(
        first.also_in,
        [LayerRef {
            number: 2,
            name: "depth 2".into()
        }]
    );
    assert_eq!(first.nodes[0].also_in, first.also_in);
    let second = file_in(1);
    assert_eq!(
        second
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["tool/report.py#function:run_report"]
    );
    assert_eq!(
        second.also_in,
        [LayerRef {
            number: 1,
            name: "depth 1".into()
        }]
    );
    // Files in one layer only have no links.
    assert!(node(&s, "tool/cli.py#function:main").also_in.is_empty());

    // Layer numbers follow reading order.
    let s = no_preset().entry_points_first();
    let report_title = node(&s, "tool/report.py#function:title");
    assert_eq!(
        report_title.also_in,
        [LayerRef {
            number: 2,
            name: "depth 2".into()
        }]
    );
    assert_eq!(
        s.layer_of("tool/report.py#function:title")
            .map(|l| l.number),
        Some(3)
    );
}

#[test]
fn the_same_input_always_gives_the_same_output() {
    for fixture in [python_clean_architecture(), ts_frontend(), no_preset()] {
        for direction in [Direction::DependenciesFirst, Direction::EntryPointsFirst] {
            let options = StructureOptions {
                direction,
                layer_rules: None,
            };
            let first = serde_json::to_string(&fixture.build_with(&options)).expect("json");
            let mut shuffled = fixture.clone();
            shuffled.files.reverse();
            shuffled.files.rotate_left(1);
            for _ in 0..3 {
                assert_eq!(
                    serde_json::to_string(&shuffled.build_with(&options)).expect("json"),
                    first
                );
            }
        }
    }
}
