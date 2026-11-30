//! Go in the Guided view: symbols and their blocks, references across packages (through
//! `go.mod`) and within one, and the flow's sections.

mod support;

use reviewer_structure::{LineSpan, LinkKind, Side};
use support::{Fixture, depends_on, node, section_node_ids, sections};

const INVOICE_OLD: &str = r#"
package billing

import "example.com/shop/money"

// Limit caps an invoice.
const Limit = 3

// Invoice is a bill.
type Invoice struct {
	Total money.Cents
}

// Payable can be paid.
type Payable interface {
	// Pay pays it.
	Pay() error
}

// Pay settles the invoice.
func (i *Invoice) Pay() error {
	return nil
}

func (i *Invoice) legacy() int {
	return 1
}

// Issue makes one.
func Issue() *Invoice {
	return &Invoice{}
}
"#;

const INVOICE_NEW: &str = r#"
package billing

import "example.com/shop/money"

// Limit caps an invoice.
const Limit = 4

// Invoice is a bill.
type Invoice struct {
	Total money.Cents
	Lines int
}

// Payable can be paid.
type Payable interface {
	// Pay pays it.
	Pay(force bool) error
}

// Pay settles the invoice once.
func (i *Invoice) Pay() error {
	return nil
}

// Issue makes one.
func Issue() *Invoice {
	return &Invoice{Lines: 1}
}
"#;

#[test]
fn blocks_attach_to_functions_methods_structs_and_interfaces() {
    let fixture = Fixture::new().modified("billing/invoice.go", INVOICE_OLD, INVOICE_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids("billing/invoice.go");
    assert_eq!(blocks.len(), 6);
    let attached = |id: &str| node(&s, id).blocks.clone();
    assert_eq!(attached("billing/invoice.go#module"), [blocks[0].clone()]);
    assert_eq!(
        attached("billing/invoice.go#class:Invoice"),
        [blocks[1].clone()]
    );
    // A method of an interface is a step of its own.
    assert_eq!(
        attached("billing/invoice.go#method:Payable.Pay"),
        [blocks[2].clone()]
    );
    // A doc comment belongs to the method it documents.
    assert_eq!(
        attached("billing/invoice.go#method:Invoice.Pay"),
        [blocks[3].clone()]
    );
    let deleted = node(&s, "billing/invoice.go#method:Invoice.legacy");
    assert_eq!(deleted.blocks, [blocks[4].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 24,
            end: 26
        })
    );
    assert_eq!(
        attached("billing/invoice.go#function:Issue"),
        [blocks[5].clone()]
    );
    assert_eq!(
        node(&s, "billing/invoice.go#function:Issue").span,
        Some(LineSpan {
            side: Side::New,
            start: 26,
            end: 28
        })
    );
}

#[test]
fn packages_resolve_through_go_mod_and_across_their_files() {
    let s = Fixture::new()
        .unchanged("go.mod", "module example.com/shop\n\ngo 1.22\n")
        .unchanged("tools/go.mod", "module example.com/shop/tools\n")
        .modified(
            "internal/money/money.go",
            "package money\n\ntype Cents int\n\nfunc Add(a, b Cents) Cents {\n\treturn a + b\n}\n",
            "package money\n\ntype Cents int\n\nfunc Add(a, b Cents) Cents {\n\treturn a + b + 0\n}\n",
        )
        .modified(
            "internal/money/round.go",
            "package money\n\nfunc (c Cents) Round() Cents {\n\treturn c\n}\n",
            "package money\n\nfunc (c Cents) Round() Cents {\n\treturn c / 100 * 100\n}\n",
        )
        .modified(
            "internal/billing/lines.go",
            "package billing\n\nfunc (i *Invoice) subtotal() int {\n\treturn 0\n}\n",
            "package billing\n\nfunc (i *Invoice) subtotal() int {\n\treturn 1\n}\n",
        )
        .modified(
            "internal/billing/invoice.go",
            r#"
package billing

import (
	"fmt"

	"example.com/shop/internal/money"
	cash "example.com/shop/internal/money"
)

type Invoice struct{}

func (i *Invoice) Total() money.Cents {
	return money.Add(1, 2)
}

func (i *Invoice) Rounded() cash.Cents {
	return cash.Cents(i.subtotal()).Round()
}

func Issue() *Invoice {
	fmt.Println("issued")
	return &Invoice{}
}
"#,
            r#"
package billing

import (
	"fmt"

	"example.com/shop/internal/money"
	cash "example.com/shop/internal/money"
)

type Invoice struct{}

func (i *Invoice) Total() money.Cents {
	return money.Add(1, 2) + 0
}

func (i *Invoice) Rounded() cash.Cents {
	return cash.Cents(i.subtotal() + 0).Round()
}

func Issue() *Invoice {
	fmt.Println("issued!")
	return &Invoice{}
}
"#,
        )
        .modified(
            "internal/billing/report.go",
            "package billing\n\nfunc Report() int {\n\treturn 0\n}\n",
            "package billing\n\nfunc Report() int {\n\tIssue()\n\treturn 0\n}\n",
        )
        .modified(
            "tools/gen/gen.go",
            "package gen\n\nfunc Run() {}\n",
            "package gen\n\nfunc Run() {\n}\n",
        )
        .modified(
            "tools/main.go",
            "package main\n\nimport . \"example.com/shop/tools/gen\"\n\nfunc main() {\n\tRun()\n}\n",
            "package main\n\nimport . \"example.com/shop/tools/gen\"\n\nfunc main() {\n\tRun()\n\tRun()\n}\n",
        )
        .build();
    // `money.Add` through `go.mod`'s module path.
    assert_eq!(
        depends_on(&s, "internal/billing/invoice.go#method:Invoice.Total"),
        ["internal/money/money.go#function:Add"]
    );
    // The receiver's method in another file of the package; an aliased import (`Cents` is
    // package-level code of `money.go`, unchanged).
    assert_eq!(
        depends_on(&s, "internal/billing/invoice.go#method:Invoice.Rounded"),
        ["internal/billing/lines.go#method:Invoice.subtotal"]
    );
    // A function of the same package, in another file.
    assert_eq!(
        depends_on(&s, "internal/billing/report.go#function:Report"),
        ["internal/billing/invoice.go#function:Issue"]
    );
    // A nested module, and a dot import.
    assert_eq!(
        depends_on(&s, "tools/main.go#function:main"),
        ["tools/gen/gen.go#function:Run"]
    );
}

#[test]
fn embedded_types_are_bases_and_their_methods_overridden() {
    let s = Fixture::new()
        .unchanged("go.mod", "module example.com/shop\n")
        .modified(
            "store/base.go",
            "package store\n\ntype Base struct{}\n\nfunc (b *Base) Save(x int) error {\n\treturn nil\n}\n",
            "package store\n\ntype Base struct{}\n\nfunc (b *Base) Save(x int) error {\n\treturn nil // noop\n}\n",
        )
        .modified(
            "store/sql/sql.go",
            "package sql\n\nimport \"example.com/shop/store\"\n\ntype Store struct {\n\tstore.Base\n}\n\nfunc (s *Store) Save(x int) error {\n\treturn nil\n}\n",
            "package sql\n\nimport \"example.com/shop/store\"\n\ntype Store struct {\n\tstore.Base\n}\n\nfunc (s *Store) Save(x int) error {\n\treturn s.Base.Save(x)\n}\n",
        )
        .build();
    let save = &node(&s, "store/sql/sql.go#method:Store.Save").depends_on;
    assert_eq!(save.len(), 1);
    assert_eq!(
        (save[0].node.as_str(), save[0].kind),
        ("store/base.go#method:Base.Save", LinkKind::Inherits)
    );
}

#[test]
fn a_go_change_reads_as_concepts_threads_adoption_and_removals() {
    let s = Fixture::new()
        .unchanged("go.mod", "module example.com/shop\n")
        // A struct three changed functions in two packages use: a concept they adopt.
        .modified(
            "money/money.go",
            "package money\n\n// Money is an amount.\ntype Money struct {\n\tCents int\n}\n",
            "package money\n\n// Money is an amount.\ntype Money struct {\n\tCents    int\n\tCurrency string\n}\n",
        )
        .modified(
            "invoice/invoice.go",
            "package invoice\n\nimport \"example.com/shop/money\"\n\nfunc Total() money.Money {\n\treturn money.Money{Cents: 1}\n}\n\nfunc Tax() money.Money {\n\treturn money.Money{Cents: 3}\n}\n",
            "package invoice\n\nimport \"example.com/shop/money\"\n\nfunc Total() money.Money {\n\treturn money.Money{Cents: 2}\n}\n\nfunc Tax() money.Money {\n\treturn money.Money{Cents: 4}\n}\n",
        )
        .modified(
            "report/report.go",
            "package report\n\nimport \"example.com/shop/money\"\n\nfunc Report() money.Money {\n\treturn money.Money{Cents: 5}\n}\n",
            "package report\n\nimport \"example.com/shop/money\"\n\nfunc Report() money.Money {\n\treturn money.Money{Cents: 6}\n}\n",
        )
        // A thread across two files of one package.
        .modified(
            "pay/rates.go",
            "package pay\n\nfunc baseRate() int {\n\treturn 10\n}\n",
            "package pay\n\nfunc baseRate() int {\n\treturn 12\n}\n",
        )
        .modified(
            "pay/pay.go",
            "package pay\n\nfunc Pay(hours int) int {\n\treturn hours * baseRate()\n}\n",
            "package pay\n\nfunc Pay(hours int) int {\n\treturn hours*baseRate() + 1\n}\n",
        )
        // A deleted function, and the code that stopped using it.
        .modified(
            "report/legacy.go",
            "package report\n\nfunc keep() int {\n\treturn 1\n}\n\nfunc oldTotal(xs []int) int {\n\treturn len(xs)\n}\n",
            "package report\n\nfunc keep() int {\n\treturn 1\n}\n",
        )
        .modified(
            "report/summary.go",
            "package report\n\nfunc Summary(xs []int) int {\n\treturn oldTotal(xs)\n}\n",
            "package report\n\nfunc Summary(xs []int) int {\n\treturn 0\n}\n",
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "concepts: New concepts",
            "thread: Pay",
            "adoption: Adopting Money",
            "removal: Removed oldTotal",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        ["money/money.go#class:Money"]
    );
    assert_eq!(
        section_node_ids(&s, "thread: Pay"),
        ["pay/rates.go#function:baseRate", "pay/pay.go#function:Pay"]
    );
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            "invoice/invoice.go#function:Total",
            "invoice/invoice.go#function:Tax",
            "report/report.go#function:Report",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "removal: Removed oldTotal"),
        [
            "report/legacy.go#function:oldTotal",
            "report/summary.go#function:Summary",
        ]
    );
}
