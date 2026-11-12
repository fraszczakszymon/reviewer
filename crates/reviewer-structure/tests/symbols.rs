//! Symbol nodes: which node each change block lands on.

mod support;

use reviewer_structure::{LineSpan, NodeKind, Side};
use support::fixtures::python_clean_architecture;
use support::{Fixture, depends_on, node, node_ids};

const PAYSLIP_OLD: &str = r#"
import functools


def retry(times):
    def decorator(fn):
        @functools.wraps(fn)
        def wrapper(*args, **kwargs):
            return fn(*args, **kwargs)

        return wrapper

    return decorator


class Payslip:
    class Meta:
        table = "payslips"

        def describe(self):
            return "payslip"

    # Gross pay before deductions.
    @property
    def gross(self):
        return 100

    @retry(times=3)
    def send(self):
        return True

    def legacy_total(self):
        return self.gross
"#;

const PAYSLIP_NEW: &str = r#"
import functools


def retry(times):
    def decorator(fn):
        @functools.wraps(fn)
        def wrapper(*args, **kwargs):
            return fn(*args, **kwargs) or None

        return wrapper

    return decorator


class Payslip:
    class Meta:
        table = "payslip"

        def describe(self):
            return "monthly payslip"

    # Gross pay before tax.
    @property
    def gross(self):
        return 100

    @retry(times=5)
    def send(self):
        return True
"#;

#[test]
fn python_blocks_attach_to_the_smallest_enclosing_symbol() {
    let fixture = Fixture::new().modified("billing/payslip.py", PAYSLIP_OLD, PAYSLIP_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids("billing/payslip.py");
    let attached = |id: &str| node(&s, id).blocks.clone();

    // A change inside a nested function belongs to the module-level function around it.
    assert_eq!(
        attached("billing/payslip.py#function:retry"),
        [blocks[0].clone()]
    );
    // Class attributes of a nested class, and a method of the nested class.
    assert_eq!(
        attached("billing/payslip.py#class:Payslip.Meta"),
        [blocks[1].clone()]
    );
    assert_eq!(
        attached("billing/payslip.py#method:Payslip.Meta.describe"),
        [blocks[2].clone()]
    );
    // A comment directly above a method, and a decorator argument.
    assert_eq!(
        attached("billing/payslip.py#method:Payslip.gross"),
        [blocks[3].clone()]
    );
    assert_eq!(
        attached("billing/payslip.py#method:Payslip.send"),
        [blocks[4].clone()]
    );
    // A deleted method keeps its old-side span.
    let deleted = node(&s, "billing/payslip.py#method:Payslip.legacy_total");
    assert_eq!(deleted.blocks, [blocks[5].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 31,
            end: 32
        })
    );
    assert_eq!(deleted.symbol.as_deref(), Some("Payslip.legacy_total"));
    assert_eq!(blocks.len(), 6);
    assert_eq!(
        node(&s, "billing/payslip.py#method:Payslip.send").span,
        Some(LineSpan {
            side: Side::New,
            start: 27,
            end: 29
        })
    );
}

#[test]
fn react_components_and_hooks_are_recognised() {
    let old = r#"
import { useEffect, useState } from 'react';

import { formatHours } from './format';

/** Hours worked this week. */
export function useWeeklyHours(employeeId: string) {
  const [hours, setHours] = useState(0);
  useEffect(() => {
    setHours(40);
  }, [employeeId]);
  return hours;
}

export const HoursBadge = ({ hours }: { hours: number }) => <span className="badge">{formatHours(hours)}</span>;

export function WeeklySummary({ employeeId }: { employeeId: string }) {
  const hours = useWeeklyHours(employeeId);
  return (
    <section>
      <HoursBadge hours={hours} />
    </section>
  );
}

export function totalHours(days: number[]): number {
  return days.reduce((a, b) => a + b, 0);
}

export class HoursStore {
  load() {
    return totalHours([]);
  }
}
"#;
    let new = old
        .replace("setHours(40)", "setHours(42)")
        .replace("className=\"badge\"", "className=\"badge badge--hours\"")
        .replace("    <section>", "    <section className=\"summary\">")
        .replace("a + b, 0", "a + b, 0.0")
        .replace("return totalHours([]);", "return totalHours([8]);")
        .replace(
            "/** Hours worked this week. */",
            "/** Hours worked this calendar week. */",
        );
    let fixture = Fixture::new()
        .unchanged(
            "src/format.ts",
            "export const formatHours = (h: number) => `${h}h`;\n",
        )
        .modified("src/WeeklySummary.tsx", old, &new);
    let s = fixture.build();
    // No preset matches: one layer, dependencies before what uses them, then file position.
    let kinds: Vec<(String, NodeKind)> = s
        .nodes()
        .map(|n| (n.symbol.clone().unwrap_or_default(), n.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("useWeeklyHours".to_string(), NodeKind::Hook),
            ("HoursBadge".to_string(), NodeKind::Component),
            ("WeeklySummary".to_string(), NodeKind::Component),
            ("totalHours".to_string(), NodeKind::Function),
            ("HoursStore.load".to_string(), NodeKind::Method),
        ]
    );
    // The JSDoc change belongs to the hook it documents.
    assert_eq!(
        node(&s, "src/WeeklySummary.tsx#hook:useWeeklyHours")
            .blocks
            .len(),
        2
    );
    assert_eq!(
        depends_on(&s, "src/WeeklySummary.tsx#component:WeeklySummary"),
        [
            "src/WeeklySummary.tsx#hook:useWeeklyHours",
            "src/WeeklySummary.tsx#component:HoursBadge"
        ]
    );
    assert_eq!(
        depends_on(&s, "src/WeeklySummary.tsx#method:HoursStore.load"),
        ["src/WeeklySummary.tsx#function:totalHours"]
    );
}

#[test]
fn import_only_blocks_attach_to_the_first_changed_symbol_using_them() {
    let old = r#"
import json

from .formatting import money


def render(total):
    return money(total)


def export(rows):
    return json.dumps(rows)
"#;
    let new = r#"
import csv
import json

from .formatting import money, percent


def render(total, ratio):
    return money(total) + " " + percent(ratio)


def export(rows):
    return json.dumps(rows, indent=2)
"#;
    let fixture = Fixture::new()
        .unchanged(
            "report/formatting.py",
            "def money(x):\n    return x\n\n\ndef percent(x):\n    return x\n",
        )
        .modified("report/render.py", old, new);
    let s = fixture.build();
    let blocks = fixture.block_ids("report/render.py");
    assert_eq!(blocks.len(), 4);

    // `percent` is newly imported and used by `render`; `money` was already imported, so it
    // doesn't pull the block to anything else.
    assert_eq!(
        node(&s, "report/render.py#function:render").blocks,
        [blocks[1].clone(), blocks[2].clone()]
    );
    assert_eq!(
        node(&s, "report/render.py#function:export").blocks,
        [blocks[3].clone()]
    );
    // `csv` isn't used by any changed symbol.
    assert_eq!(
        node(&s, "report/render.py#module").blocks,
        [blocks[0].clone()]
    );
    assert_eq!(node(&s, "report/render.py#module").kind, NodeKind::Module);

    // In the payroll fixture, `from decimal import Decimal` goes with the method that uses it.
    let fixture = python_clean_architecture();
    let s = fixture.build();
    let shift_blocks = fixture.block_ids("modules/payroll/domain/shift.py");
    assert_eq!(
        node(
            &s,
            "modules/payroll/domain/shift.py#method:ShiftCalculator.compute"
        )
        .blocks,
        [shift_blocks[0].clone(), shift_blocks[2].clone()]
    );
    assert_eq!(
        node(&s, "modules/payroll/domain/shift.py#module").blocks,
        [shift_blocks[1].clone()]
    );
}

#[test]
fn files_that_cannot_be_split_into_symbols_are_whole_file_nodes() {
    let fixture = Fixture::new()
        .modified(
            "svc/broken.py",
            "def ok():\n    return 1\n",
            "def broken(:\n    return 1\n",
        )
        .modified(
            "svc/fine.tsx",
            "export const A = () => <a />;\n",
            "export const A = () => <b />;\n",
        )
        .added(
            "modules/payroll/infrastructure/migrations/0003_rates.sql",
            "CREATE TABLE rates (id INT);\n",
        )
        .modified("deploy/values.yaml", "replicas: 1\n", "replicas: 2\n")
        .noise(
            "web/src/api/generated.ts",
            "export const v = 1;\n",
            "export const v = 2;\n",
        )
        .renamed("svc/moved.py", "def moved():\n    return 1\n");
    let s = fixture.build();
    let whole: Vec<&str> = s
        .nodes()
        .filter(|n| n.kind == NodeKind::File)
        .map(|n| n.id.as_str())
        .collect();
    let mut expected = vec![
        "deploy/values.yaml#file",
        "modules/payroll/infrastructure/migrations/0003_rates.sql#file",
        "svc/broken.py#file",
        "svc/moved.py#file",
        "web/src/api/generated.ts#file",
    ];
    let mut whole_sorted = whole.clone();
    whole_sorted.sort();
    expected.sort();
    assert_eq!(whole_sorted, expected);
    // A whole-file node carries every block of its file and spans the file.
    assert_eq!(
        node(&s, "svc/broken.py#file").blocks,
        fixture.block_ids("svc/broken.py")
    );
    assert_eq!(
        node(&s, "svc/broken.py#file").span,
        Some(LineSpan {
            side: Side::New,
            start: 1,
            end: 2
        })
    );
    assert!(node_ids(&s).contains(&"svc/fine.tsx#component:A".to_string()));
}

#[test]
fn deleted_files_use_their_old_side() {
    let old =
        "class Legacy:\n    def run(self):\n        return 1\n\n\ndef helper():\n    return 2\n";
    let fixture = Fixture::new()
        .deleted("svc/legacy.py", old)
        .deleted("docs/legacy.md", "# Legacy\n");
    let s = fixture.build();
    // The whole deletion is one block, enclosed by no single symbol.
    assert_eq!(
        node_ids(&s),
        ["docs/legacy.md#file", "svc/legacy.py#module"]
    );
    assert_eq!(
        node(&s, "docs/legacy.md#file").span,
        Some(LineSpan {
            side: Side::Old,
            start: 1,
            end: 1
        })
    );
}

#[test]
fn an_added_file_is_one_module_node_that_stands_for_its_symbols() {
    // An added file is a single change block, so it can't be split into symbols; references
    // to its symbols still land on it, and its symbols' references still count.
    let fixture = Fixture::new()
        .added(
            "svc/overtime.py",
            r#"
from svc.rates import base_rate


def overtime_rate():
    return base_rate() * 1.5


class OvertimePolicy:
    def applies(self, hours):
        return hours > 40
"#,
        )
        .modified("svc/rates.py", "def base_rate():\n    return 10\n", "def base_rate():\n    return 12\n")
        .modified(
            "svc/payroll.py",
            "from svc.overtime import OvertimePolicy, overtime_rate\n\n\ndef pay(hours):\n    return hours\n",
            "from svc.overtime import OvertimePolicy, overtime_rate\n\n\ndef pay(hours):\n    return hours * overtime_rate() if OvertimePolicy().applies(hours) else hours\n",
        );
    let s = fixture.build();
    assert_eq!(
        node(&s, "svc/overtime.py#module").blocks,
        fixture.block_ids("svc/overtime.py")
    );
    assert_eq!(
        depends_on(&s, "svc/overtime.py#module"),
        ["svc/rates.py#function:base_rate"]
    );
    assert_eq!(
        depends_on(&s, "svc/payroll.py#function:pay"),
        ["svc/overtime.py#module"]
    );
}
