//! PHP in the Guided view: symbols and their blocks, references through namespaces and `use`,
//! inheritance, and the flow's sections.

mod support;

use reviewer_structure::{LineSpan, LinkKind, Side};
use support::{Fixture, depends_on, node, section_node_ids, sections};

const INVOICE_OLD: &str = r#"
<?php

namespace App\Billing;

/**
 * An invoice.
 */
#[Entity]
final class Invoice
{
    private int $total = 0;

    // Builds one.
    public function __construct(int $total)
    {
        $this->total = $total;
    }

    #[Override]
    public function pay(): int
    {
        return $this->total;
    }

    public function legacy(): int
    {
        return 1;
    }
}

enum Status: string
{
    case Draft = 'draft';
}

if (! function_exists('issue')) {
    function issue(): Invoice
    {
        return new Invoice(0);
    }
}
"#;

const INVOICE_NEW: &str = r#"
<?php

namespace App\Billing;

/**
 * An invoice to pay.
 */
#[Entity]
final class Invoice
{
    private float $total = 0;

    // Builds one invoice.
    public function __construct(int $total)
    {
        $this->total = $total;
    }

    #[Override, Deprecated]
    public function pay(): int
    {
        return $this->total;
    }
}

enum Status: string
{
    case Draft = 'draft';
    case Sent = 'sent';
}

if (! function_exists('issue')) {
    function issue(): Invoice
    {
        return new Invoice(1);
    }
}
"#;

#[test]
fn blocks_attach_to_functions_classes_and_members() {
    let path = "app/Billing/Invoice.php";
    let fixture = Fixture::new().modified(path, INVOICE_OLD, INVOICE_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids(path);
    assert_eq!(blocks.len(), 7);
    let attached = |symbol: &str| node(&s, &format!("{path}#{symbol}")).blocks.clone();
    // A doc comment belongs to the class, and so does a property.
    assert_eq!(
        attached("class:Invoice"),
        [blocks[0].clone(), blocks[1].clone()]
    );
    assert_eq!(attached("method:Invoice.__construct"), [blocks[2].clone()]);
    // An attribute belongs to the method.
    assert_eq!(attached("method:Invoice.pay"), [blocks[3].clone()]);
    let deleted = node(&s, &format!("{path}#method:Invoice.legacy"));
    assert_eq!(deleted.blocks, [blocks[4].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 25,
            end: 28
        })
    );
    assert_eq!(attached("class:Status"), [blocks[5].clone()]);
    // A function defined under a top-level `if`, as helpers files do.
    assert_eq!(attached("function:issue"), [blocks[6].clone()]);
    assert_eq!(
        node(&s, &format!("{path}#method:Invoice.pay")).span,
        Some(LineSpan {
            side: Side::New,
            start: 19,
            end: 23
        })
    );
}

#[test]
fn namespaces_and_use_resolve() {
    let s = Fixture::new()
        .modified(
            "app/Money/Money.php",
            "<?php\n\nnamespace App\\Money;\n\nclass Money\n{\n    public static function of(int $cents): self\n    {\n        return new self();\n    }\n}\n",
            "<?php\n\nnamespace App\\Money;\n\nclass Money\n{\n    public static function of(int $cents): static\n    {\n        return new static();\n    }\n}\n",
        )
        .modified(
            "app/Models/Tax.php",
            "<?php\n\nnamespace App\\Models;\n\nclass Tax\n{\n    public static function rate(): float\n    {\n        return 0.2;\n    }\n}\n",
            "<?php\n\nnamespace App\\Models;\n\nclass Tax\n{\n    public static function rate(): float\n    {\n        return 0.23;\n    }\n}\n",
        )
        // Namespaced functions in a file named after none of them, and a global one.
        .modified(
            "app/Support/helpers.php",
            "<?php\n\nnamespace App\\Support;\n\nfunction format_money(int $cents): string\n{\n    return (string) $cents;\n}\n",
            "<?php\n\nnamespace App\\Support;\n\nfunction format_money(int $cents): string\n{\n    return number_format($cents / 100, 2);\n}\n",
        )
        .modified(
            "bootstrap/helpers.php",
            "<?php\n\nfunction app_name(): string\n{\n    return 'shop';\n}\n",
            "<?php\n\nfunction app_name(): string\n{\n    return 'Shop';\n}\n",
        )
        .modified(
            "app/Billing/Totals.php",
            "<?php\n\nnamespace App\\Billing;\n\nclass Totals\n{\n    public static function sum(): int\n    {\n        return 0;\n    }\n}\n",
            "<?php\n\nnamespace App\\Billing;\n\nclass Totals\n{\n    public static function sum(): int\n    {\n        return 1;\n    }\n}\n",
        )
        .modified(
            "app/Billing/Invoice.php",
            r#"
<?php

namespace App\Billing;

use App\Money\Money as Cash;
use App\Models\{Line, Tax as T};
use function App\Support\format_money;

class Invoice
{
    public function total(): Cash
    {
        return Cash::of(Totals::sum());
    }

    public function label(): string
    {
        return format_money($this->cents()) . app_name();
    }

    public function tax(): float
    {
        return T::rate() + \App\Money\Money::of(0);
    }

    private function cents(): int
    {
        return 1;
    }
}
"#,
            r#"
<?php

namespace App\Billing;

use App\Money\Money as Cash;
use App\Models\{Line, Tax as T};
use function App\Support\format_money;

class Invoice
{
    public function total(): Cash
    {
        return Cash::of(Totals::sum() + 0);
    }

    public function label(): string
    {
        return format_money($this->cents()) . ' ' . app_name();
    }

    public function tax(): float
    {
        return T::rate() + \App\Money\Money::of(1);
    }

    private function cents(): int
    {
        return 2;
    }
}
"#,
        )
        .build();
    let invoice = |symbol: &str| format!("app/Billing/Invoice.php#method:Invoice.{symbol}");
    // A class of the same namespace with no `use`, and an aliased `use`.
    assert_eq!(
        depends_on(&s, &invoice("total")),
        [
            "app/Billing/Totals.php#method:Totals.sum",
            "app/Money/Money.php#method:Money.of",
        ]
    );
    // `$this->…`, `use function`, and a global function.
    assert_eq!(
        depends_on(&s, &invoice("label")),
        [
            invoice("cents").as_str(),
            "app/Support/helpers.php#function:format_money",
            "bootstrap/helpers.php#function:app_name",
        ]
    );
    // A group `use` with an alias, and a fully qualified name.
    assert_eq!(
        depends_on(&s, &invoice("tax")),
        [
            "app/Models/Tax.php#method:Tax.rate",
            "app/Money/Money.php#method:Money.of",
        ]
    );
}

#[test]
fn extends_implements_and_traits_are_bases_and_members_override() {
    let s = Fixture::new()
        .modified(
            "app/Store/Store.php",
            "<?php\n\nnamespace App\\Store;\n\ninterface Store\n{\n    public function save(int $x): void;\n}\n",
            "<?php\n\nnamespace App\\Store;\n\ninterface Store\n{\n    public function save(int $x): void; // persists\n}\n",
        )
        .modified(
            "app/Store/HasLog.php",
            "<?php\n\nnamespace App\\Store;\n\ntrait HasLog\n{\n    public function log(): void\n    {\n    }\n}\n",
            "<?php\n\nnamespace App\\Store;\n\ntrait HasLog\n{\n    public function log(): void\n    {\n        error_log('x');\n    }\n}\n",
        )
        .modified(
            "app/Store/Sql/SqlStore.php",
            "<?php\n\nnamespace App\\Store\\Sql;\n\nuse App\\Store\\HasLog;\n\nclass SqlStore extends Base implements \\App\\Store\\Store\n{\n    use HasLog;\n\n    public function save(int $x): void\n    {\n    }\n\n    public function log(): void\n    {\n    }\n}\n",
            "<?php\n\nnamespace App\\Store\\Sql;\n\nuse App\\Store\\HasLog;\n\nclass SqlStore extends Base implements \\App\\Store\\Store\n{\n    use HasLog;\n\n    public function save(int $x): void\n    {\n        $this->log();\n    }\n\n    public function log(): void\n    {\n        echo 'log';\n    }\n}\n",
        )
        .build();
    let links = |symbol: &str| -> Vec<(String, LinkKind)> {
        node(
            &s,
            &format!("app/Store/Sql/SqlStore.php#method:SqlStore.{symbol}"),
        )
        .depends_on
        .iter()
        .map(|l| (l.node.clone(), l.kind))
        .collect()
    };
    assert_eq!(
        links("save"),
        [
            (
                "app/Store/Sql/SqlStore.php#method:SqlStore.log".to_string(),
                LinkKind::Reference
            ),
            (
                "app/Store/Store.php#method:Store.save".to_string(),
                LinkKind::Inherits
            ),
        ]
    );
    assert_eq!(
        links("log"),
        [(
            "app/Store/HasLog.php#method:HasLog.log".to_string(),
            LinkKind::Inherits
        )]
    );
}

#[test]
fn a_php_change_reads_as_concepts_threads_adoption_and_removals() {
    let class = |namespace: &str, uses: &str, name: &str, body: &str| {
        format!("<?php\n\nnamespace App\\{namespace};\n{uses}\nclass {name}\n{{\n{body}}}\n")
    };
    let method = |name: &str, line: &str| {
        format!("    public static function {name}()\n    {{\n        {line}\n    }}\n")
    };
    let money = "\nuse App\\Money\\Money;\n";
    let s = Fixture::new()
        // A class three changed methods in two namespaces use: a concept they adopt.
        .modified(
            "app/Money/Money.php",
            &class("Money", "", "Money", "    public const CURRENCY = 'EUR';\n"),
            &class("Money", "", "Money", "    public const CURRENCY = 'PLN';\n"),
        )
        .modified(
            "app/Invoicing/Invoices.php",
            &class(
                "Invoicing",
                money,
                "Invoices",
                &format!(
                    "{}\n{}",
                    method("total", "return new Money(1);"),
                    method("tax", "return new Money(3);")
                ),
            ),
            &class(
                "Invoicing",
                money,
                "Invoices",
                &format!(
                    "{}\n{}",
                    method("total", "return new Money(2);"),
                    method("tax", "return new Money(4);")
                ),
            ),
        )
        .modified(
            "app/Reporting/Reports.php",
            &class(
                "Reporting",
                money,
                "Reports",
                &method("report", "return new Money(5);"),
            ),
            &class(
                "Reporting",
                money,
                "Reports",
                &method("report", "return new Money(6);"),
            ),
        )
        // A thread across two classes of one namespace.
        .modified(
            "app/Pay/Rates.php",
            &class("Pay", "", "Rates", &method("baseRate", "return 10;")),
            &class("Pay", "", "Rates", &method("baseRate", "return 12;")),
        )
        .modified(
            "app/Pay/Payroll.php",
            &class(
                "Pay",
                "",
                "Payroll",
                &method("pay", "return 8 * Rates::baseRate();"),
            ),
            &class(
                "Pay",
                "",
                "Payroll",
                &method("pay", "return 8 * Rates::baseRate() + 1;"),
            ),
        )
        // A deleted method, and the code that stopped using it.
        .modified(
            "app/Reporting/Legacy.php",
            &class(
                "Reporting",
                "",
                "Legacy",
                &format!(
                    "{}\n{}",
                    method("keep", "return 1;"),
                    method("oldTotal", "return 2;")
                ),
            ),
            &class("Reporting", "", "Legacy", &method("keep", "return 1;")),
        )
        .modified(
            "app/Reporting/Summary.php",
            &class(
                "Reporting",
                "",
                "Summary",
                &method("of", "return Legacy::oldTotal();"),
            ),
            &class("Reporting", "", "Summary", &method("of", "return 0;")),
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "concepts: New concepts",
            "thread: Payroll.pay",
            "adoption: Adopting Money",
            "removal: Removed Legacy.oldTotal",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        ["app/Money/Money.php#class:Money"]
    );
    assert_eq!(
        section_node_ids(&s, "thread: Payroll.pay"),
        [
            "app/Pay/Rates.php#method:Rates.baseRate",
            "app/Pay/Payroll.php#method:Payroll.pay",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            "app/Invoicing/Invoices.php#method:Invoices.total",
            "app/Invoicing/Invoices.php#method:Invoices.tax",
            "app/Reporting/Reports.php#method:Reports.report",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "removal: Removed Legacy.oldTotal"),
        [
            "app/Reporting/Legacy.php#method:Legacy.oldTotal",
            "app/Reporting/Summary.php#method:Summary.of",
        ]
    );
}
