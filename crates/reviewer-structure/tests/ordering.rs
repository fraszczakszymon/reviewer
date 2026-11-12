//! Ordering: what's used before what uses it, both reading directions, cycles, hops through
//! unchanged code, determinism.

mod support;

use reviewer_structure::{Direction, Hop, StructureOptions};
use support::fixtures::{no_preset, python_clean_architecture, ts_frontend};
use support::{Fixture, depends_on, node, node_ids, section_node_ids, sections, used_by};

fn python_layout(f: Fixture) -> Fixture {
    f.unchanged("modules/numbers/application/__init__.py", "")
        .unchanged("modules/numbers/domain/__init__.py", "")
}

#[test]
fn the_payroll_change_reads_as_one_thread_from_its_foundations_up() {
    let s = python_clean_architecture().build();
    assert_eq!(
        sections(&s),
        [
            "thread: get_payroll",
            "thread: SqlShiftRepository.for_employee",
            "resources: Resources"
        ]
    );
    // The calculator's file shows its module-level changes (its preamble) first.
    assert_eq!(
        node_ids(&s),
        [
            "modules/payroll/domain/shift.py#module",
            "modules/payroll/domain/shift.py#method:ShiftCalculator.compute",
            "modules/payroll/application/compute_payroll.py#method:ComputePayroll.execute",
            "modules/payroll/presentation/api.py#function:get_payroll",
            "modules/payroll/infrastructure/sql_repository.py#method:SqlShiftRepository.for_employee",
            "modules/payroll/infrastructure/migrations/0002_overtime.sql#file",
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
fn a_thread_reads_what_is_used_first_or_from_its_entry_point_down() {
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
    // b_rules.py comes before a_service.py's functions that use it, although its path sorts
    // after; `handle`, first in its file, comes after the two functions it calls.
    assert_eq!(
        section_node_ids(&s, "thread: handle"),
        [
            "modules/numbers/application/b_rules.py#function:check",
            "modules/numbers/application/a_service.py#function:validate",
            "modules/numbers/application/a_service.py#function:store",
            "modules/numbers/application/a_service.py#function:handle",
        ]
    );
    let s = fixture.entry_points_first();
    assert_eq!(
        section_node_ids(&s, "thread: handle"),
        [
            "modules/numbers/application/a_service.py#function:handle",
            "modules/numbers/application/a_service.py#function:validate",
            "modules/numbers/application/b_rules.py#function:check",
            "modules/numbers/application/a_service.py#function:store",
        ]
    );
}

#[test]
fn a_ts_change_reads_from_its_types_to_its_route() {
    let s = ts_frontend().build();
    assert_eq!(
        section_node_ids(&s, "thread: ShiftsRoute"),
        [
            "packages/core/src/schemas/shift.ts#module",
            "apps/web/src/components/ShiftTable.tsx#component:ShiftTable",
            "apps/web/src/api/shifts.ts#function:fetchShifts",
            "apps/web/src/hooks/useShifts.ts#hook:useShifts",
            "apps/web/src/routes/shifts.tsx#component:ShiftsRoute",
        ]
    );
}

#[test]
fn a_cycle_is_marked_and_read_together() {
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
    assert_eq!(section_node_ids(&s, "thread: parity"), [odd, even, parity]);
    assert_eq!(node(&s, even).cycle, node(&s, odd).cycle);
    assert!(node(&s, even).cycle.is_some());
    assert_eq!(node(&s, parity).cycle, None);

    let s = fixture.entry_points_first();
    assert_eq!(section_node_ids(&s, "thread: parity"), [parity, even, odd]);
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
fn the_same_input_always_gives_the_same_output() {
    for fixture in [python_clean_architecture(), ts_frontend(), no_preset()] {
        for direction in [Direction::DependenciesFirst, Direction::EntryPointsFirst] {
            let options = StructureOptions {
                direction,
                ..Default::default()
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
