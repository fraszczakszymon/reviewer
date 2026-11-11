//! Small synthetic repositories shaped like the layouts the presets are built for.

use super::Fixture;

/// A Python modular monolith (`modules/<name>/{domain,application,infrastructure,presentation}`):
/// a PR adding overtime to payroll.
pub fn python_clean_architecture() -> Fixture {
    Fixture::new()
        .unchanged(
            "pyproject.toml",
            r#"
[project]
name = "payroll-service"
"#,
        )
        .unchanged(
            "app/main.py",
            r#"
from fastapi import FastAPI

from modules.payroll.presentation.api import router

app = FastAPI()
app.include_router(router)
"#,
        )
        .unchanged("modules/__init__.py", "")
        .unchanged("modules/payroll/__init__.py", "")
        .unchanged("modules/payroll/domain/__init__.py", "")
        .modified(
            "modules/payroll/domain/shift.py",
            r#"
from dataclasses import dataclass
from datetime import datetime

OVERTIME_THRESHOLD = 40


@dataclass(frozen=True)
class Shift:
    starts_at: datetime
    ends_at: datetime

    def hours(self) -> float:
        return (self.ends_at - self.starts_at).total_seconds() / 3600


class ShiftCalculator:
    def __init__(self, rate: float) -> None:
        self.rate = rate

    def compute(self, shifts: list[Shift]) -> float:
        return sum(s.hours() for s in shifts) * self.rate
"#,
            r#"
from dataclasses import dataclass
from datetime import datetime
from decimal import Decimal

OVERTIME_THRESHOLD = 38


@dataclass(frozen=True)
class Shift:
    starts_at: datetime
    ends_at: datetime

    def hours(self) -> float:
        return (self.ends_at - self.starts_at).total_seconds() / 3600


class ShiftCalculator:
    def __init__(self, rate: float) -> None:
        self.rate = rate

    def compute(self, shifts: list[Shift]) -> Decimal:
        hours = sum(s.hours() for s in shifts)
        overtime = max(0, hours - OVERTIME_THRESHOLD)
        return Decimal(hours * self.rate + overtime * self.rate * 0.5)
"#,
        )
        .unchanged(
            "modules/payroll/domain/policies.py",
            r#"
from .shift import Shift, ShiftCalculator


def apply_overtime_policy(calculator: ShiftCalculator, shifts: list[Shift]):
    return calculator.compute(shifts)
"#,
        )
        .unchanged(
            "modules/payroll/application/ports.py",
            r#"
from typing import Protocol

from modules.payroll.domain.shift import Shift


class ShiftRepository(Protocol):
    def for_employee(self, employee_id: str) -> list[Shift]: ...
"#,
        )
        .modified(
            "modules/payroll/application/compute_payroll.py",
            r#"
from modules.payroll.application.ports import ShiftRepository
from modules.payroll.domain.shift import ShiftCalculator


class ComputePayroll:
    def __init__(self, shifts: ShiftRepository, calculator: ShiftCalculator) -> None:
        self.shifts = shifts
        self.calculator = calculator

    def execute(self, employee_id: str) -> float:
        return self.calculator.compute(self.shifts.for_employee(employee_id))
"#,
            r#"
from modules.payroll.application.ports import ShiftRepository
from modules.payroll.domain.policies import apply_overtime_policy
from modules.payroll.domain.shift import ShiftCalculator


class ComputePayroll:
    def __init__(self, shifts: ShiftRepository, calculator: ShiftCalculator) -> None:
        self.shifts = shifts
        self.calculator = calculator

    def execute(self, employee_id: str):
        shifts = self.shifts.for_employee(employee_id)
        return apply_overtime_policy(self.calculator, shifts)
"#,
        )
        .modified(
            "modules/payroll/infrastructure/sql_repository.py",
            r#"
from modules.payroll.application.ports import ShiftRepository
from modules.payroll.domain.shift import Shift


class SqlShiftRepository(ShiftRepository):
    def __init__(self, session) -> None:
        self.session = session

    def for_employee(self, employee_id: str) -> list[Shift]:
        rows = self.session.execute(SELECT_SHIFTS, {"id": employee_id})
        return [Shift(starts_at=r.starts_at, ends_at=r.ends_at) for r in rows]


SELECT_SHIFTS = "select starts_at, ends_at from shifts where employee_id = :id"
"#,
            r#"
from modules.payroll.application.ports import ShiftRepository
from modules.payroll.domain.shift import Shift


class SqlShiftRepository(ShiftRepository):
    def __init__(self, session) -> None:
        self.session = session

    def for_employee(self, employee_id: str) -> list[Shift]:
        rows = self.session.execute(SELECT_SHIFTS, {"id": employee_id, "include_overtime": True})
        return [Shift(starts_at=r.starts_at, ends_at=r.ends_at) for r in rows]


SELECT_SHIFTS = "select starts_at, ends_at from shifts where employee_id = :id"
"#,
        )
        .added(
            "modules/payroll/infrastructure/migrations/0002_overtime.sql",
            r#"
ALTER TABLE shifts ADD COLUMN overtime BOOLEAN NOT NULL DEFAULT FALSE;
"#,
        )
        .modified(
            "modules/payroll/presentation/api.py",
            r#"
from fastapi import APIRouter

from modules.payroll.application.compute_payroll import ComputePayroll

router = APIRouter()


@router.get("/payroll/{employee_id}")
def get_payroll(employee_id: str, use_case: ComputePayroll) -> dict:
    return {"total": use_case.execute(employee_id)}
"#,
            r#"
from fastapi import APIRouter

from modules.payroll.application.compute_payroll import ComputePayroll

router = APIRouter()


@router.get("/payroll/{employee_id}")
def get_payroll(employee_id: str, use_case: ComputePayroll) -> dict:
    return {"total": str(use_case.execute(employee_id)), "currency": "EUR"}
"#,
        )
        .unchanged(
            "modules/attendance/domain/clock.py",
            r#"
from datetime import datetime


def now() -> datetime:
    return datetime.now()
"#,
        )
}

/// A TS monorepo with an app and a shared package, organised by
/// `types|schemas → api|services → hooks|providers → components → routes`.
pub fn ts_frontend() -> Fixture {
    Fixture::new()
        .unchanged("package.json", r#"{ "name": "acme-frontend", "private": true }"#)
        .unchanged("apps/web/package.json", r#"{ "name": "@acme/web" }"#)
        .unchanged("packages/core/package.json", r#"{ "name": "@acme/core" }"#)
        .unchanged("packages/core/src/index.ts", "export * from './schemas';\nexport * from './components/Badge';\n")
        .unchanged("packages/core/src/schemas/index.ts", "export * from './shift';\n")
        .modified(
            "packages/core/src/schemas/shift.ts",
            r#"
import { z } from 'zod';

export const ShiftSchema = z.object({
  id: z.string(),
  startsAt: z.string(),
  endsAt: z.string(),
});

export type Shift = z.infer<typeof ShiftSchema>;
"#,
            r#"
import { z } from 'zod';

export const ShiftSchema = z.object({
  id: z.string(),
  startsAt: z.string(),
  endsAt: z.string(),
  overtime: z.boolean(),
});

export type Shift = z.infer<typeof ShiftSchema>;
"#,
        )
        .unchanged(
            "packages/core/src/components/Badge.tsx",
            r#"
export function Badge({ label }: { label: string }) {
  return <span className="badge">{label}</span>;
}
"#,
        )
        .unchanged("apps/web/src/api/index.ts", "export * from './shifts';\n")
        .modified(
            "apps/web/src/api/shifts.ts",
            r#"
import { ShiftSchema, type Shift } from '@acme/core/schemas';

export async function fetchShifts(employeeId: string): Promise<Shift[]> {
  const response = await fetch(`/api/employees/${employeeId}/shifts`);
  return ShiftSchema.array().parse(await response.json());
}
"#,
            r#"
import { ShiftSchema, type Shift } from '@acme/core/schemas';

export async function fetchShifts(employeeId: string): Promise<Shift[]> {
  const response = await fetch(`/api/employees/${employeeId}/shifts?overtime=1`);
  return ShiftSchema.array().parse(await response.json());
}
"#,
        )
        .modified(
            "apps/web/src/hooks/useShifts.ts",
            r#"
import { useQuery } from '@tanstack/react-query';

import { fetchShifts } from '@/api';

export function useShifts(employeeId: string) {
  return useQuery({ queryKey: ['shifts', employeeId], queryFn: () => fetchShifts(employeeId) });
}
"#,
            r#"
import { useQuery } from '@tanstack/react-query';

import { fetchShifts } from '@/api';

export function useShifts(employeeId: string) {
  return useQuery({ queryKey: ['shifts', employeeId], queryFn: () => fetchShifts(employeeId), staleTime: 60_000 });
}
"#,
        )
        .modified(
            "apps/web/src/components/ShiftTable.tsx",
            r#"
import { Badge, type Shift } from '@acme/core';

export function ShiftTable({ shifts }: { shifts: Shift[] }) {
  return (
    <table>
      <tbody>
        {shifts.map((shift) => (
          <tr key={shift.id}>
            <td>{shift.startsAt}</td>
            <td>{shift.endsAt}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
"#,
            r#"
import { Badge, type Shift } from '@acme/core';

export function ShiftTable({ shifts }: { shifts: Shift[] }) {
  return (
    <table>
      <tbody>
        {shifts.map((shift) => (
          <tr key={shift.id}>
            <td>{shift.startsAt}</td>
            <td>{shift.endsAt}</td>
            <td>{shift.overtime ? <Badge label="Overtime" /> : null}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
"#,
        )
        .modified(
            "apps/web/src/routes/shifts.tsx",
            r#"
import { ShiftTable } from '../components/ShiftTable';
import { useShifts } from '../hooks/useShifts';

export const ShiftsRoute = ({ employeeId }: { employeeId: string }) => {
  const { data, isLoading } = useShifts(employeeId);
  if (isLoading) return <p>Loading…</p>;
  return <ShiftTable shifts={data ?? []} />;
};
"#,
            r#"
import { ShiftTable } from '../components/ShiftTable';
import { useShifts } from '../hooks/useShifts';

export const ShiftsRoute = ({ employeeId }: { employeeId: string }) => {
  const { data, isLoading } = useShifts(employeeId);
  if (isLoading) return <p>Loading shifts…</p>;
  return <ShiftTable shifts={data ?? []} />;
};
"#,
        )
}

/// A small CLI tool with no recognisable layering: everything is placed by graph depth.
/// `tool/report.py` has one leaf change and one deeper change, so it splits across layers.
pub fn no_preset() -> Fixture {
    Fixture::new()
        .modified(
            "README.md",
            "\n# Report tool\n\nPrints a report.\n",
            "\n# Report tool\n\nPrints a weekly report.\n",
        )
        .modified(
            "tool/storage.py",
            r#"
import json


def load_rows(path):
    with open(path) as f:
        return json.load(f)
"#,
            r#"
import json


def load_rows(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)
"#,
        )
        .modified(
            "tool/report.py",
            r#"
from tool.storage import load_rows


def title():
    return "Report"


def run_report(path):
    rows = load_rows(path)
    return title() + "\n" + "\n".join(str(r) for r in rows)
"#,
            r#"
from tool.storage import load_rows


def title():
    return "Weekly report"


def run_report(path):
    rows = load_rows(path)
    return title() + "\n" + "\n".join(str(r) for r in sorted(rows))
"#,
        )
        .modified(
            "tool/cli.py",
            r#"
import sys

from tool.report import run_report


def main():
    print(run_report(sys.argv[1]))
"#,
            r#"
import sys

from tool.report import run_report


def main():
    print(run_report(sys.argv[1]), end="")
"#,
        )
}
