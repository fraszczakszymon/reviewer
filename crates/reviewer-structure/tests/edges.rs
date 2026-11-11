//! Dependency edges: how references are resolved to changed nodes.

mod support;

use support::fixtures::ts_frontend;
use support::{Fixture, depends_on};

#[test]
fn ts_imports_resolve_through_aliases_index_files_reexports_and_workspace_packages() {
    let s = ts_frontend().build();
    // Relative imports.
    assert_eq!(
        depends_on(&s, "apps/web/src/routes/shifts.tsx#component:ShiftsRoute"),
        [
            "apps/web/src/components/ShiftTable.tsx#component:ShiftTable",
            "apps/web/src/hooks/useShifts.ts#hook:useShifts"
        ]
    );
    // `@/api` → `src/api/index.ts` → `export * from './shifts'`.
    assert_eq!(
        depends_on(&s, "apps/web/src/hooks/useShifts.ts#hook:useShifts"),
        ["apps/web/src/api/shifts.ts#function:fetchShifts"]
    );
    // `@acme/core/schemas` → `packages/core/src/schemas/index.ts` → `shift.ts`, whose schema is
    // module-level code.
    assert_eq!(
        depends_on(&s, "apps/web/src/api/shifts.ts#function:fetchShifts"),
        ["packages/core/src/schemas/shift.ts#module"]
    );
    // `@acme/core` → `packages/core/src/index.ts` → `./schemas` → `./shift`.
    assert_eq!(
        depends_on(
            &s,
            "apps/web/src/components/ShiftTable.tsx#component:ShiftTable"
        ),
        ["packages/core/src/schemas/shift.ts#module"]
    );
}

#[test]
fn ts_default_named_and_namespace_imports_and_this_calls() {
    let fixture = Fixture::new()
        .modified(
            "src/lib/format.ts",
            "export default function format(x: number) {\n  return `${x}`;\n}\n",
            "export default function format(x: number) {\n  return `${x}h`;\n}\n",
        )
        .modified(
            "src/lib/math.ts",
            "export function round(x: number) {\n  return x;\n}\n",
            "export function round(x: number) {\n  return Math.round(x);\n}\n",
        )
        .unchanged(
            "src/lib/index.ts",
            "export { default as fmt } from './format';\nexport * as math from './math';\n",
        )
        .modified(
            "src/store.ts",
            r#"
import * as lib from './lib';
import { fmt } from './lib/index';

export class Store {
  label(x: number) {
    return fmt(x);
  }

  rounded(x: number) {
    return lib.math.round(x);
  }

  show(x: number) {
    return this.label(x);
  }
}
"#,
            r#"
import * as lib from './lib';
import { fmt } from './lib/index';

export class Store {
  label(x: number) {
    return fmt(x) + '!';
  }

  rounded(x: number) {
    return lib.math.round(x) + 0;
  }

  show(x: number) {
    return this.label(x).trim();
  }
}
"#,
        );
    let s = fixture.build();
    assert_eq!(
        depends_on(&s, "src/store.ts#method:Store.label"),
        ["src/lib/format.ts#function:format"]
    );
    assert_eq!(
        depends_on(&s, "src/store.ts#method:Store.rounded"),
        ["src/lib/math.ts#function:round"]
    );
    assert_eq!(
        depends_on(&s, "src/store.ts#method:Store.show"),
        ["src/store.ts#method:Store.label"]
    );
}

#[test]
fn python_relative_package_and_dotted_imports_resolve() {
    let fixture = Fixture::new()
        .unchanged("src/billing/__init__.py", "")
        .unchanged(
            "src/billing/domain/__init__.py",
            "from .money import Money\n",
        )
        .modified(
            "src/billing/domain/money.py",
            "class Money:\n    def add(self, other):\n        return self\n",
            "class Money:\n    def add(self, other):\n        return Money()\n",
        )
        .modified(
            "src/billing/domain/tax.py",
            "def vat(x):\n    return x\n",
            "def vat(x):\n    return x * 1.2\n",
        )
        .modified(
            "src/billing/service.py",
            r#"
import billing.domain.tax
from billing.domain import Money
from . import domain


class Invoice:
    def total(self):
        return Money().add(None)

    def taxed(self):
        return billing.domain.tax.vat(self.total())

    def via_package(self):
        return domain.Money


def legacy():
    return None
"#,
            r#"
import billing.domain.tax
from billing.domain import Money
from . import domain


class Invoice:
    def total(self):
        return Money().add(Money())

    def taxed(self):
        return billing.domain.tax.vat(self.total()) + 0

    def via_package(self):
        return domain.Money or None


def legacy():
    return Invoice().total()
"#,
        );
    let s = fixture.build();
    // `from billing.domain import Money` goes through the package's `__init__.py`; a class
    // whose method changed stands for that method.
    assert_eq!(
        depends_on(&s, "src/billing/service.py#method:Invoice.total"),
        ["src/billing/domain/money.py#method:Money.add"]
    );
    // `import billing.domain.tax` then `billing.domain.tax.vat(…)`, plus `self.total()`.
    assert_eq!(
        depends_on(&s, "src/billing/service.py#method:Invoice.taxed"),
        [
            "src/billing/domain/tax.py#function:vat",
            "src/billing/service.py#method:Invoice.total"
        ]
    );
    // `from . import domain` then `domain.Money`.
    assert_eq!(
        depends_on(&s, "src/billing/service.py#method:Invoice.via_package"),
        ["src/billing/domain/money.py#method:Money.add"]
    );
    // `Invoice().total()`: the class stands for its changed members.
    assert_eq!(
        depends_on(&s, "src/billing/service.py#function:legacy"),
        [
            "src/billing/service.py#method:Invoice.total",
            "src/billing/service.py#method:Invoice.taxed",
            "src/billing/service.py#method:Invoice.via_package",
        ]
    );
}

#[test]
fn whole_file_nodes_can_be_depended_on() {
    let fixture = Fixture::new()
        .noise("web/src/api/generated.ts", "export const v = 1;\n", "export const v = 2;\n")
        .modified(
            "web/src/client.ts",
            "import { v } from './api/generated';\n\nexport function version() {\n  return v;\n}\n",
            "import { v } from './api/generated';\n\nexport function version() {\n  return `v${v}`;\n}\n",
        );
    let s = fixture.build();
    assert_eq!(
        depends_on(&s, "web/src/client.ts#function:version"),
        ["web/src/api/generated.ts#file"]
    );
}
