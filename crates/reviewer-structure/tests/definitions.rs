//! A file's definitions for the symbol index (story 197).

use reviewer_structure::{DefinitionKind, definitions, indexes_definitions};

use DefinitionKind::*;

fn listed(path: &str, text: &str) -> Vec<(DefinitionKind, String, u32, u32)> {
    definitions(path, text)
        .expect("a language the engine parses")
        .into_iter()
        .map(|d| (d.kind, d.qualified, d.start_line, d.end_line))
        .collect()
}

#[test]
fn python_classes_functions_methods_fields_and_constants() {
    let text = r#"MAX_SHIFTS = 3
shift_ids, others = [], []


class Shift(Base):
    starts_at: Mapped[datetime] = mapped_column()
    note: str

    @property
    def length(self):
        return 1


def plan(shifts):
    def inner():
        return 0
    return inner
"#;
    assert_eq!(
        listed("app/shifts.py", text),
        [
            (Variable, "MAX_SHIFTS".into(), 1, 1),
            (Variable, "shift_ids".into(), 2, 2),
            (Variable, "others".into(), 2, 2),
            (Class, "Shift".into(), 5, 11),
            (Field, "Shift.starts_at".into(), 6, 6),
            (Field, "Shift.note".into(), 7, 7),
            (Method, "Shift.length".into(), 9, 11),
            (Function, "plan".into(), 14, 17),
        ]
    );
    let names: Vec<String> = definitions("app/shifts.py", text)
        .unwrap()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert!(names.contains(&"starts_at".to_owned()));
}

#[test]
fn typescript_declarations_with_their_kinds() {
    let text = r#"export interface Shift {
  id: string;
}
export type ShiftId = string;
export enum Kind { Day, Night }
export const LIMIT = 3;
export function useShifts() {
  return [];
}
export const ShiftRow = () => <div />;
class Planner {
  plan() {
    return 1;
  }
}
"#;
    let found = listed("src/shifts.tsx", text);
    let kinds: Vec<(DefinitionKind, &str)> = found
        .iter()
        .map(|(kind, name, _, _)| (*kind, name.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (Interface, "Shift"),
            (Type, "ShiftId"),
            (Enum, "Kind"),
            (Variable, "LIMIT"),
            (Hook, "useShifts"),
            (Component, "ShiftRow"),
            (Class, "Planner"),
            (Method, "Planner.plan"),
        ]
    );
    assert_eq!(found[0].2..=found[0].3, 1..=3);
}

#[test]
fn a_part_that_does_not_parse_keeps_the_rest() {
    let text = "def ok():\n    return 1\n\n\ndef broken(:\n    pass\n\n\nclass Fine:\n    pass\n";
    let found = listed("app/mixed.py", text);
    assert!(
        found
            .iter()
            .any(|(kind, name, ..)| *kind == Function && name == "ok")
    );
    assert!(
        found
            .iter()
            .any(|(kind, name, ..)| *kind == Class && name == "Fine")
    );
    let text = "package app\n\nfunc ok() int {\n\treturn 1\n}\n\nfunc broken( {\n}\n\ntype Fine struct{}\n";
    let found = listed("app/mixed.go", text);
    assert!(
        found
            .iter()
            .any(|(kind, name, ..)| *kind == Function && name == "ok")
    );
}

#[test]
fn only_languages_the_engine_parses() {
    assert!(indexes_definitions("app/models.py"));
    assert!(indexes_definitions("web/src/App.tsx"));
    assert!(indexes_definitions("cmd/main.go"));
    assert!(indexes_definitions("infra/main.tf"));
    assert!(!indexes_definitions("README.md"));
    assert_eq!(definitions("config.yaml", "a: 1\n"), None);
}

/// Asserts `expected` are among the definitions of `text` (as `path`), as (kind, qualified).
#[track_caller]
fn finds(path: &str, text: &str, expected: &[(DefinitionKind, &str)]) {
    let found = listed(path, text);
    for (kind, qualified) in expected {
        assert!(
            found.iter().any(|(k, q, ..)| k == kind && q == qualified),
            "{path}: no {kind:?} {qualified} in {found:?}"
        );
    }
}

#[test]
fn java_types_members_and_fields() {
    let text = r#"package billing;

/** A bill. */
@Entity
public class Invoice {
  private final int total, tax;

  public Invoice(int total) { this.total = total; }

  public int total() { return total; }

  static class Line {}
}

enum Status { DRAFT, SENT; String label() { return ""; } }

record Line(int cents) {}

interface Payable { int LIMIT = 3; void pay(); }

@interface Audited { String value(); }
"#;
    assert_eq!(
        listed("src/Invoice.java", text),
        [
            (Class, "Invoice".into(), 4, 13),
            (Field, "Invoice.total".into(), 6, 6),
            (Field, "Invoice.tax".into(), 6, 6),
            (Method, "Invoice.Invoice".into(), 8, 8),
            (Method, "Invoice.total".into(), 10, 10),
            (Class, "Invoice.Line".into(), 12, 12),
            (Enum, "Status".into(), 15, 15),
            (Method, "Status.label".into(), 15, 15),
            (Field, "Status.DRAFT".into(), 15, 15),
            (Field, "Status.SENT".into(), 15, 15),
            (Class, "Line".into(), 17, 17),
            (Interface, "Payable".into(), 19, 19),
            (Method, "Payable.pay".into(), 19, 19),
            (Field, "Payable.LIMIT".into(), 19, 19),
            (Interface, "Audited".into(), 21, 21),
            (Method, "Audited.value".into(), 21, 21),
        ]
    );
}

#[test]
fn kotlin_classes_objects_functions_and_properties() {
    // A one-line class body with a member is an error to kotlin-ng; its members still count.
    let text = r#"class Invoice(val total: Int, note: String) {
    val lines = 1

    fun pay() {}

    constructor() : this(0, "")

    companion object Factory {
        fun empty() = Invoice(0)
    }
}

interface Payable { fun pay() }

enum class Status { DRAFT, SENT }

object Registry

val LIMIT = 3

typealias Cents = Int

fun issue() = Invoice(1)
"#;
    assert_eq!(
        listed("app/Invoice.kt", text),
        [
            (Field, "Invoice.total".into(), 1, 1),
            (Class, "Invoice".into(), 1, 11),
            (Field, "Invoice.lines".into(), 2, 2),
            (Method, "Invoice.pay".into(), 4, 4),
            (Method, "Invoice.constructor".into(), 6, 6),
            (Class, "Invoice.Factory".into(), 8, 10),
            (Method, "Invoice.Factory.empty".into(), 9, 9),
            (Interface, "Payable".into(), 13, 13),
            (Method, "Payable.pay".into(), 13, 13),
            (Enum, "Status".into(), 15, 15),
            (Field, "Status.DRAFT".into(), 15, 15),
            (Field, "Status.SENT".into(), 15, 15),
            (Class, "Registry".into(), 17, 17),
            (Variable, "LIMIT".into(), 19, 19),
            (Type, "Cents".into(), 21, 21),
            (Function, "issue".into(), 23, 23),
        ]
    );
}

#[test]
fn scala() {
    finds(
        "src/Invoice.scala",
        "package billing\n\ntrait Payable { def pay(): Unit }\n\ncase class Invoice(total: Int) extends Payable {\n  def pay(): Unit = ()\n}\n\nobject Invoice { val Limit = 3 }\n",
        &[
            (Interface, "Payable"),
            (Class, "Invoice"),
            (Method, "Invoice.pay"),
            (Variable, "Invoice.Limit"),
        ],
    );
}

#[test]
fn go_structs_interfaces_methods_and_package_level_names() {
    let text = r#"package billing

import "fmt"

const Limit = 3

const (
	Draft = iota
	Sent
)

var registry = map[string]int{}

// Invoice is a bill.
type Invoice struct {
	Base
	Total, Tax int
}

type Payable interface {
	fmt.Stringer
	Pay() error
}

type (
	ID    string
	Cents = int
)

// Pay settles it.
func (i *Invoice) Pay() error { return nil }

func (s Stack[T]) Push(v T) {}

func Issue() *Invoice { return &Invoice{} }
"#;
    assert_eq!(
        listed("billing/invoice.go", text),
        [
            (Variable, "Limit".into(), 5, 5),
            (Variable, "Draft".into(), 8, 8),
            (Variable, "Sent".into(), 9, 9),
            (Variable, "registry".into(), 12, 12),
            (Class, "Invoice".into(), 15, 18),
            (Field, "Invoice.Total".into(), 17, 17),
            (Field, "Invoice.Tax".into(), 17, 17),
            (Interface, "Payable".into(), 20, 23),
            (Method, "Payable.Pay".into(), 22, 22),
            (Type, "ID".into(), 26, 26),
            (Type, "Cents".into(), 27, 27),
            (Method, "Invoice.Pay".into(), 31, 31),
            (Method, "Stack.Push".into(), 33, 33),
            (Function, "Issue".into(), 35, 35),
        ]
    );
}

#[test]
fn rust_c_cpp() {
    finds(
        "src/invoice.rs",
        "pub struct Invoice { total: u32 }\n\nimpl<T> Invoice {\n    pub fn pay(&self) {}\n}\n\npub trait Payable { fn pay(&self); }\n\npub enum Status { Draft }\n\nmod tests {}\n\nfn issue() -> Invoice { Invoice { total: 1 } }\n",
        &[
            (Class, "Invoice"),
            (Method, "Invoice.pay"),
            (Interface, "Payable"),
            (Class, "Status"),
            (Namespace, "tests"),
            (Function, "issue"),
        ],
    );
    finds(
        "src/invoice.c",
        "struct invoice { int total; };\n\ntypedef struct invoice invoice_t;\n\nint invoice_pay(struct invoice *i) { return 0; }\n",
        &[
            (Class, "invoice"),
            (Type, "invoice_t"),
            (Function, "invoice_pay"),
        ],
    );
    finds(
        "src/invoice.hpp",
        "namespace billing {\nclass Invoice {\n public:\n  int pay();\n};\n}\n\nint issue() { return 1; }\n",
        &[(Class, "Invoice"), (Function, "issue")],
    );
}

#[test]
fn csharp_namespaces_types_and_members() {
    // Types are named without their namespace, as Java's are without their package.
    let text = r#"namespace Acme.Billing {
  /// <summary>A bill.</summary>
  [Serializable]
  public class Invoice {
    private int _total, _tax;
    public int Total { get; set; }
    public Invoice() {}
    public void Pay() {}
    public delegate void Paid(int cents);
  }
  public enum Status { Draft }
  public interface IPayable { void Pay(); }
  public record Line(int Cents);
  public struct Point {}
  public delegate void Handler();
}
"#;
    assert_eq!(
        listed("Billing/Invoice.cs", text),
        [
            (Namespace, "Acme.Billing".into(), 1, 16),
            (Class, "Invoice".into(), 3, 10),
            (Field, "Invoice._total".into(), 5, 5),
            (Field, "Invoice._tax".into(), 5, 5),
            (Field, "Invoice.Total".into(), 6, 6),
            (Method, "Invoice.Invoice".into(), 7, 7),
            (Method, "Invoice.Pay".into(), 8, 8),
            (Type, "Invoice.Paid".into(), 9, 9),
            (Enum, "Status".into(), 11, 11),
            (Field, "Status.Draft".into(), 11, 11),
            (Interface, "IPayable".into(), 12, 12),
            (Method, "IPayable.Pay".into(), 12, 12),
            (Class, "Line".into(), 13, 13),
            (Class, "Point".into(), 14, 14),
            (Type, "Handler".into(), 15, 15),
        ]
    );
    let names: Vec<String> = definitions("Billing/Invoice.cs", text)
        .unwrap()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names[0], "Billing");
}

#[test]
fn swift_dart() {
    finds(
        "Sources/Invoice.swift",
        "protocol Payable { func pay() }\n\nclass Invoice: Payable {\n    func pay() {}\n}\n\nfunc issue() -> Invoice { Invoice() }\n",
        &[
            (Interface, "Payable"),
            (Class, "Invoice"),
            (Method, "Invoice.pay"),
            (Function, "issue"),
        ],
    );
    finds(
        "lib/invoice.dart",
        "class Invoice {\n  void pay() {}\n}\n\nInvoice issue() => Invoice();\n",
        &[(Class, "Invoice"), (Function, "issue")],
    );
}

#[test]
fn php_namespaces_classes_functions_and_constants() {
    let text = r#"<?php
namespace App\Billing;

const LIMIT = 3;

/** A bill. */
#[Entity]
class Invoice {
    public const CURRENCY = 'EUR';
    private int $total, $tax;
    public function pay() {}
}

interface Payable { public function pay(); }

trait HasLines {}

enum Status: string { case Draft = 'draft'; }

if (! function_exists('issue')) {
    function issue() { return new Invoice(); }
}
"#;
    assert_eq!(
        listed("src/Invoice.php", text),
        [
            (Namespace, "App.Billing".into(), 2, 2),
            (Variable, "LIMIT".into(), 4, 4),
            (Class, "Invoice".into(), 7, 12),
            (Field, "Invoice.CURRENCY".into(), 9, 9),
            (Field, "Invoice.total".into(), 10, 10),
            (Field, "Invoice.tax".into(), 10, 10),
            (Method, "Invoice.pay".into(), 11, 11),
            (Interface, "Payable".into(), 14, 14),
            (Method, "Payable.pay".into(), 14, 14),
            (Interface, "HasLines".into(), 16, 16),
            (Enum, "Status".into(), 18, 18),
            (Field, "Status.Draft".into(), 18, 18),
            (Function, "issue".into(), 21, 21),
        ]
    );
}

#[test]
fn ruby_elixir_lua_shell() {
    finds(
        "app/models/invoice.rb",
        "module Billing\n  class Invoice\n    def pay\n    end\n\n    def self.issue\n    end\n  end\nend\n",
        &[
            (Namespace, "Billing"),
            (Class, "Billing.Invoice"),
            (Method, "Billing.Invoice.pay"),
        ],
    );
    finds(
        "lib/billing/invoice.ex",
        "defmodule Billing.Invoice do\n  def pay(invoice), do: invoice\n  defp total(invoice), do: 0\nend\n",
        &[
            (Namespace, "Billing.Invoice"),
            (Function, "Billing.Invoice.pay"),
        ],
    );
    finds(
        "lua/invoice.lua",
        "local M = {}\n\nfunction M.pay(invoice)\n  return invoice\nend\n\nfunction issue()\n  return {}\nend\n\nreturn M\n",
        &[(Function, "issue")],
    );
    finds(
        "scripts/deploy.sh",
        "#!/bin/bash\n\nbuild() {\n  echo build\n}\n\nfunction release {\n  build\n}\n",
        &[(Function, "build"), (Function, "release")],
    );
}

#[test]
fn terraform_blocks_are_named_as_terraform_addresses_them() {
    finds(
        "infra/main.tf",
        "variable \"region\" {\n  default = \"eu-west-1\"\n}\n\nresource \"aws_s3_bucket\" \"logs\" {\n  bucket = \"logs\"\n}\n\ndata \"aws_iam_policy\" \"read\" {\n  name = \"read\"\n}\n\nmodule \"vpc\" {\n  source = \"./vpc\"\n}\n\nlocals {\n  prefix = \"app\"\n}\n\noutput \"bucket\" {\n  value = aws_s3_bucket.logs.id\n}\n",
        &[
            (Variable, "var.region"),
            (Class, "aws_s3_bucket.logs"),
            (Class, "data.aws_iam_policy.read"),
            (Namespace, "module.vpc"),
            (Variable, "local.prefix"),
            (Field, "output.bucket"),
        ],
    );
    let names: Vec<String> =
        definitions("infra/main.tf", "resource \"aws_s3_bucket\" \"logs\" {}\n")
            .unwrap()
            .into_iter()
            .map(|d| d.name)
            .collect();
    assert_eq!(names, ["logs"]);
}
