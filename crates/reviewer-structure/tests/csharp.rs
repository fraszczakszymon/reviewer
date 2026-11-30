//! C# in the Guided view: symbols and their blocks, references through namespaces and `using`,
//! inheritance, and the flow's sections.

mod support;

use reviewer_structure::{LineSpan, LinkKind, Side};
use support::{Fixture, depends_on, node, section_node_ids, sections};

const INVOICE_OLD: &str = r#"
namespace Acme.Billing;

/// <summary>An invoice.</summary>
[Serializable]
public class Invoice
{
    public int Total { get; set; }

    // Builds one.
    public Invoice(int total)
    {
        Total = total;
    }

    [Obsolete]
    public int Pay()
    {
        return Total;
    }

    public int Legacy()
    {
        return 1;
    }

    public class Line
    {
        public int Cents() => 0;
    }

    public enum Status { Draft, Sent }
}
"#;

const INVOICE_NEW: &str = r#"
namespace Acme.Billing;

/// <summary>An invoice to pay.</summary>
[Serializable]
public class Invoice
{
    public long Total { get; set; }

    // Builds one invoice.
    public Invoice(int total)
    {
        Total = total;
    }

    [Obsolete("Use Settle")]
    public int Pay()
    {
        return Total;
    }

    public class Line
    {
        public int Cents() => 1;
    }

    public enum Status { Draft, Sent, Paid }
}
"#;

#[test]
fn blocks_attach_to_types_members_and_nested_types() {
    let path = "src/Billing/Invoice.cs";
    let fixture = Fixture::new().modified(path, INVOICE_OLD, INVOICE_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids(path);
    assert_eq!(blocks.len(), 7);
    let attached = |symbol: &str| node(&s, &format!("{path}#{symbol}")).blocks.clone();
    // A `///` comment belongs to the class, and so does a property.
    assert_eq!(
        attached("class:Invoice"),
        [blocks[0].clone(), blocks[1].clone()]
    );
    assert_eq!(attached("method:Invoice.Invoice"), [blocks[2].clone()]);
    // An attribute belongs to the method.
    assert_eq!(attached("method:Invoice.Pay"), [blocks[3].clone()]);
    let deleted = node(&s, &format!("{path}#method:Invoice.Legacy"));
    assert_eq!(deleted.blocks, [blocks[4].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 21,
            end: 24
        })
    );
    assert_eq!(attached("method:Invoice.Line.Cents"), [blocks[5].clone()]);
    assert_eq!(attached("class:Invoice.Status"), [blocks[6].clone()]);
    assert_eq!(
        node(&s, &format!("{path}#method:Invoice.Pay")).span,
        Some(LineSpan {
            side: Side::New,
            start: 15,
            end: 19
        })
    );
}

#[test]
fn namespaces_and_usings_resolve_wherever_the_files_are() {
    let s = Fixture::new()
        // A namespace whose files are anywhere.
        .modified(
            "lib/Currency/Money.cs",
            "namespace Acme.Money\n{\n    public class Money\n    {\n        public static Money Of(int cents) => new Money();\n    }\n}\n",
            "namespace Acme.Money\n{\n    public class Money\n    {\n        public static Money Of(int cents) => new Money(); // cents\n    }\n}\n",
        )
        .modified(
            "lib/Text.cs",
            "namespace Acme.Util;\n\npublic static class Strings\n{\n    public static string Upper(string s) => s;\n}\n",
            "namespace Acme.Util;\n\npublic static class Strings\n{\n    public static string Upper(string s) => s.ToUpper();\n}\n",
        )
        // A namespace around the file's, and a nested block namespace.
        .modified(
            "src/Clock.cs",
            "namespace Acme\n{\n    namespace Time\n    {\n        public static class Clock\n        {\n            public static int Now() => 0;\n        }\n    }\n}\n",
            "namespace Acme\n{\n    namespace Time\n    {\n        public static class Clock\n        {\n            public static int Now() => 1;\n        }\n    }\n}\n",
        )
        .modified(
            "src/Billing/Invoice.cs",
            r#"
using Acme.Money;
using static Acme.Util.Strings;
using Cash = Acme.Money.Money;

namespace Acme.Billing;

public partial class Invoice
{
    public Money Total(int cents) => Money.Of(cents);

    public Money Due() => Cash.Of(Time.Clock.Now());

    public string Label() => Upper(Name());
}
"#,
            r#"
using Acme.Money;
using static Acme.Util.Strings;
using Cash = Acme.Money.Money;

namespace Acme.Billing;

public partial class Invoice
{
    public Money Total(int cents) => Money.Of(cents + 0);

    public Money Due() => Cash.Of(Time.Clock.Now() + 0);

    public string Label() => Upper(this.Name());
}
"#,
        )
        // The rest of the partial class, in another file.
        .modified(
            "src/Billing/Invoice.Names.cs",
            "namespace Acme.Billing;\n\npublic partial class Invoice\n{\n    string Name() => \"invoice\";\n}\n",
            "namespace Acme.Billing;\n\npublic partial class Invoice\n{\n    string Name() => \"invoice #1\";\n}\n",
        )
        // The same namespace elsewhere needs no `using`; a fully qualified name.
        .modified(
            "tests/Billing.Tests/InvoiceTests.cs",
            "namespace Acme.Billing\n{\n    class InvoiceTests\n    {\n        void Totals() { }\n    }\n}\n",
            "namespace Acme.Billing\n{\n    class InvoiceTests\n    {\n        void Totals() { new Invoice().Total(1); Acme.Money.Money.Of(2); }\n    }\n}\n",
        )
        .build();
    let invoice = |symbol: &str| format!("src/Billing/Invoice.cs#method:Invoice.{symbol}");
    assert_eq!(
        depends_on(&s, &invoice("Total")),
        ["lib/Currency/Money.cs#method:Money.Of"]
    );
    assert_eq!(
        depends_on(&s, &invoice("Due")),
        [
            "lib/Currency/Money.cs#method:Money.Of",
            "src/Clock.cs#method:Clock.Now",
        ]
    );
    assert_eq!(
        depends_on(&s, &invoice("Label")),
        [
            "lib/Text.cs#method:Strings.Upper",
            "src/Billing/Invoice.Names.cs#method:Invoice.Name",
        ]
    );
    assert_eq!(
        depends_on(
            &s,
            "tests/Billing.Tests/InvoiceTests.cs#method:InvoiceTests.Totals"
        ),
        [
            "lib/Currency/Money.cs#method:Money.Of",
            invoice("Total").as_str(),
            invoice("Due").as_str(),
            invoice("Label").as_str(),
        ]
    );
}

#[test]
fn base_types_are_bases_and_members_override() {
    let s = Fixture::new()
        .modified(
            "src/Store/IStore.cs",
            "namespace Acme.Store;\n\npublic interface IStore\n{\n    void Save(int x);\n}\n",
            "namespace Acme.Store;\n\npublic interface IStore\n{\n    void Save(int x); // persists\n}\n",
        )
        .modified(
            "src/Store/Sql/SqlStore.cs",
            "using Acme.Store;\n\nnamespace Acme.Store.Sql;\n\npublic class SqlStore : StoreBase<string>, IStore\n{\n    public void Save(int x)\n    {\n    }\n}\n",
            "using Acme.Store;\n\nnamespace Acme.Store.Sql;\n\npublic class SqlStore : StoreBase<string>, IStore\n{\n    public void Save(int x)\n    {\n        System.Console.WriteLine(x);\n    }\n}\n",
        )
        .build();
    let save = &node(&s, "src/Store/Sql/SqlStore.cs#method:SqlStore.Save").depends_on;
    assert_eq!(save.len(), 1);
    assert_eq!(
        (save[0].node.as_str(), save[0].kind),
        ("src/Store/IStore.cs#method:IStore.Save", LinkKind::Inherits)
    );
}

#[test]
fn a_csharp_change_reads_as_concepts_threads_adoption_and_removals() {
    let s = Fixture::new()
        // A class three changed methods in two namespaces use: a concept they adopt.
        .modified(
            "src/Money/Money.cs",
            "namespace Acme.Money;\n\npublic class Money\n{\n    public const string Currency = \"EUR\";\n\n    public Money(int cents) { }\n}\n",
            "namespace Acme.Money;\n\npublic class Money\n{\n    public const string Currency = \"PLN\";\n\n    public Money(int cents) { }\n}\n",
        )
        .modified(
            "src/Invoicing/Invoices.cs",
            "using Acme.Money;\n\nnamespace Acme.Invoicing;\n\nstatic class Invoices\n{\n    static Money Total()\n    {\n        return new Money(1);\n    }\n\n    static Money Tax()\n    {\n        return new Money(3);\n    }\n}\n",
            "using Acme.Money;\n\nnamespace Acme.Invoicing;\n\nstatic class Invoices\n{\n    static Money Total()\n    {\n        return new Money(2);\n    }\n\n    static Money Tax()\n    {\n        return new Money(4);\n    }\n}\n",
        )
        .modified(
            "src/Reporting/Reports.cs",
            "using Acme.Money;\n\nnamespace Acme.Reporting;\n\nstatic class Reports\n{\n    static Money Report()\n    {\n        return new Money(5);\n    }\n}\n",
            "using Acme.Money;\n\nnamespace Acme.Reporting;\n\nstatic class Reports\n{\n    static Money Report()\n    {\n        return new Money(6);\n    }\n}\n",
        )
        // A thread across two classes of one namespace.
        .modified(
            "src/Pay/Rates.cs",
            "namespace Acme.Pay;\n\nstatic class Rates\n{\n    public static int BaseRate()\n    {\n        return 10;\n    }\n}\n",
            "namespace Acme.Pay;\n\nstatic class Rates\n{\n    public static int BaseRate()\n    {\n        return 12;\n    }\n}\n",
        )
        .modified(
            "src/Pay/Payroll.cs",
            "namespace Acme.Pay;\n\nstatic class Payroll\n{\n    public static int Pay(int hours)\n    {\n        return hours * Rates.BaseRate();\n    }\n}\n",
            "namespace Acme.Pay;\n\nstatic class Payroll\n{\n    public static int Pay(int hours)\n    {\n        return hours * Rates.BaseRate() + 1;\n    }\n}\n",
        )
        // A deleted method, and the code that stopped using it.
        .modified(
            "src/Reporting/Legacy.cs",
            "namespace Acme.Reporting;\n\nstatic class Legacy\n{\n    public static int Keep()\n    {\n        return 1;\n    }\n\n    public static int OldTotal(int[] xs)\n    {\n        return xs.Length;\n    }\n}\n",
            "namespace Acme.Reporting;\n\nstatic class Legacy\n{\n    public static int Keep()\n    {\n        return 1;\n    }\n}\n",
        )
        .modified(
            "src/Reporting/Summary.cs",
            "namespace Acme.Reporting;\n\nstatic class Summary\n{\n    public static int Of(int[] xs)\n    {\n        return Legacy.OldTotal(xs);\n    }\n}\n",
            "namespace Acme.Reporting;\n\nstatic class Summary\n{\n    public static int Of(int[] xs)\n    {\n        return 0;\n    }\n}\n",
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "concepts: New concepts",
            "thread: Payroll.Pay",
            "adoption: Adopting Money",
            "removal: Removed Legacy.OldTotal",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        ["src/Money/Money.cs#class:Money"]
    );
    assert_eq!(
        section_node_ids(&s, "thread: Payroll.Pay"),
        [
            "src/Pay/Rates.cs#method:Rates.BaseRate",
            "src/Pay/Payroll.cs#method:Payroll.Pay",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            "src/Invoicing/Invoices.cs#method:Invoices.Total",
            "src/Invoicing/Invoices.cs#method:Invoices.Tax",
            "src/Reporting/Reports.cs#method:Reports.Report",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "removal: Removed Legacy.OldTotal"),
        [
            "src/Reporting/Legacy.cs#method:Legacy.OldTotal",
            "src/Reporting/Summary.cs#method:Summary.Of",
        ]
    );
}
