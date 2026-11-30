//! Java in the Guided view: symbols and their blocks, references through packages and imports,
//! inheritance, and the flow's sections.

mod support;

use reviewer_structure::{LineSpan, LinkKind, Side};
use support::{Fixture, depends_on, node, section_node_ids, sections};

const INVOICE_OLD: &str = r#"
package com.acme.billing;

/**
 * An invoice.
 */
@Entity
public class Invoice {
    private int total;

    // Builds one.
    public Invoice(int total) {
        this.total = total;
    }

    @Override
    public String toString() {
        return "invoice";
    }

    public int legacy() {
        return 1;
    }

    static class Line {
        int cents() {
            return 0;
        }
    }

    enum Status {
        DRAFT, SENT;

        String label() {
            return "draft";
        }
    }
}
"#;

const INVOICE_NEW: &str = r#"
package com.acme.billing;

/**
 * An invoice to pay.
 */
@Entity
public class Invoice {
    private int total;

    // Builds one invoice.
    public Invoice(int total) {
        this.total = total;
    }

    @Override
    @Deprecated
    public String toString() {
        return "invoice";
    }

    static class Line {
        int cents() {
            return 1;
        }
    }

    enum Status {
        DRAFT, SENT, PAID;

        String label() {
            return "status";
        }
    }
}
"#;

#[test]
fn blocks_attach_to_classes_members_and_nested_types() {
    let path = "src/main/java/com/acme/billing/Invoice.java";
    let fixture = Fixture::new().modified(path, INVOICE_OLD, INVOICE_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids(path);
    assert_eq!(blocks.len(), 7);
    let attached = |symbol: &str| node(&s, &format!("{path}#{symbol}")).blocks.clone();
    // Javadoc belongs to the class, a comment to the constructor, an annotation to the method.
    assert_eq!(attached("class:Invoice"), [blocks[0].clone()]);
    assert_eq!(attached("method:Invoice.Invoice"), [blocks[1].clone()]);
    assert_eq!(attached("method:Invoice.toString"), [blocks[2].clone()]);
    let deleted = node(&s, &format!("{path}#method:Invoice.legacy"));
    assert_eq!(deleted.blocks, [blocks[3].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 20,
            end: 22
        })
    );
    assert_eq!(attached("method:Invoice.Line.cents"), [blocks[4].clone()]);
    // An enum is a class-like step; its constants are its code.
    assert_eq!(attached("class:Invoice.Status"), [blocks[5].clone()]);
    assert_eq!(attached("method:Invoice.Status.label"), [blocks[6].clone()]);
    // Annotations are part of the method's lines.
    assert_eq!(
        node(&s, &format!("{path}#method:Invoice.toString")).span,
        Some(LineSpan {
            side: Side::New,
            start: 15,
            end: 19
        })
    );
}

/// A file under `src/main/java/com/acme/`.
fn main(path: &str) -> String {
    format!("src/main/java/com/acme/{path}")
}

#[test]
fn packages_imports_and_members_resolve() {
    let s = Fixture::new()
        .modified(
            &main("money/Money.java"),
            "package com.acme.money;\n\npublic class Money {\n    public static Money of(int cents) {\n        return new Money();\n    }\n}\n",
            "package com.acme.money;\n\npublic class Money {\n    public static Money of(int cents) {\n        return new Money(); // cents\n    }\n}\n",
        )
        .modified(
            &main("util/Strings.java"),
            "package com.acme.util;\n\npublic final class Strings {\n    public static String upper(String s) {\n        return s;\n    }\n}\n",
            "package com.acme.util;\n\npublic final class Strings {\n    public static String upper(String s) {\n        return s.toUpperCase();\n    }\n}\n",
        )
        .modified(
            &main("util/Numbers.java"),
            "package com.acme.util;\n\npublic final class Numbers {\n    public static int clamp(int x) {\n        return x;\n    }\n}\n",
            "package com.acme.util;\n\npublic final class Numbers {\n    public static int clamp(int x) {\n        return Math.max(0, x);\n    }\n}\n",
        )
        .modified(
            &main("billing/Invoice.java"),
            r#"
package com.acme.billing;

import com.acme.money.Money;
import com.acme.util.*;
import static com.acme.util.Numbers.clamp;

public class Invoice {
    public Money total(int cents) {
        return Money.of(clamp(cents));
    }

    public String label() {
        return Strings.upper(name());
    }

    String name() {
        return "invoice";
    }
}
"#,
            r#"
package com.acme.billing;

import com.acme.money.Money;
import com.acme.util.*;
import static com.acme.util.Numbers.clamp;

public class Invoice {
    public Money total(int cents) {
        return Money.of(clamp(cents + 0));
    }

    public String label() {
        return Strings.upper(this.name());
    }

    String name() {
        return "invoice #1";
    }
}
"#,
        )
        .modified(
            &main("billing/Totals.java"),
            "package com.acme.billing;\n\nclass Totals {\n    static Object sum() {\n        return null;\n    }\n}\n",
            "package com.acme.billing;\n\nclass Totals {\n    static Object sum() {\n        return com.acme.money.Money.of(1);\n    }\n}\n",
        )
        .modified(
            "src/test/java/com/acme/billing/TotalsTest.java",
            "package com.acme.billing;\n\nclass TotalsTest {\n    void sums() {\n    }\n}\n",
            "package com.acme.billing;\n\nclass TotalsTest {\n    void sums() {\n        Totals.sum();\n    }\n}\n",
        )
        .build();
    let id = |path: &str, symbol: &str| format!("{}#{symbol}", main(path));
    // A single-type import, and a static one.
    assert_eq!(
        depends_on(&s, &id("billing/Invoice.java", "method:Invoice.total")),
        [
            id("money/Money.java", "method:Money.of"),
            id("util/Numbers.java", "method:Numbers.clamp"),
        ]
    );
    // A member of the class, and an on-demand import.
    assert_eq!(
        depends_on(&s, &id("billing/Invoice.java", "method:Invoice.label")),
        [
            id("billing/Invoice.java", "method:Invoice.name"),
            id("util/Strings.java", "method:Strings.upper"),
        ]
    );
    // A fully qualified name.
    assert_eq!(
        depends_on(&s, &id("billing/Totals.java", "method:Totals.sum")),
        [id("money/Money.java", "method:Money.of")]
    );
    // The same package in another source root needs no import.
    assert_eq!(
        depends_on(
            &s,
            "src/test/java/com/acme/billing/TotalsTest.java#method:TotalsTest.sums"
        ),
        [id("billing/Totals.java", "method:Totals.sum")]
    );
}

#[test]
fn extends_and_implements_are_bases_and_members_override() {
    let s = Fixture::new()
        .modified(
            &main("store/Store.java"),
            "package com.acme.store;\n\npublic interface Store {\n    void save(int x);\n}\n",
            "package com.acme.store;\n\npublic interface Store {\n    void save(int x) throws Exception;\n}\n",
        )
        .modified(
            &main("store/AbstractStore.java"),
            "package com.acme.store;\n\npublic abstract class AbstractStore<T> {\n    public void save(int x) {\n    }\n}\n",
            "package com.acme.store;\n\npublic abstract class AbstractStore<T> {\n    public void save(int x) {\n        // nothing\n    }\n}\n",
        )
        .modified(
            &main("store/sql/SqlStore.java"),
            "package com.acme.store.sql;\n\nimport com.acme.store.AbstractStore;\nimport com.acme.store.Store;\n\npublic class SqlStore extends AbstractStore<String> implements Store {\n    @Override\n    public void save(int x) {\n    }\n}\n",
            "package com.acme.store.sql;\n\nimport com.acme.store.AbstractStore;\nimport com.acme.store.Store;\n\npublic class SqlStore extends AbstractStore<String> implements Store {\n    @Override\n    public void save(int x) {\n        super.save(x);\n    }\n}\n",
        )
        .build();
    let save = &node(
        &s,
        &format!("{}#method:SqlStore.save", main("store/sql/SqlStore.java")),
    )
    .depends_on;
    let found: Vec<(&str, LinkKind)> = save.iter().map(|l| (l.node.as_str(), l.kind)).collect();
    assert_eq!(
        found,
        [
            (
                main("store/AbstractStore.java#method:AbstractStore.save").as_str(),
                LinkKind::Inherits
            ),
            (
                main("store/Store.java#method:Store.save").as_str(),
                LinkKind::Inherits
            ),
        ]
    );
}

#[test]
fn a_java_change_reads_as_concepts_threads_adoption_and_removals() {
    let s = Fixture::new()
        // A class three changed methods in two packages use: a concept they adopt.
        .modified(
            &main("money/Money.java"),
            "package com.acme.money;\n\npublic class Money {\n    public static final String CURRENCY = \"EUR\";\n\n    public Money(int cents) {\n    }\n}\n",
            "package com.acme.money;\n\npublic class Money {\n    public static final String CURRENCY = \"PLN\";\n\n    public Money(int cents) {\n    }\n}\n",
        )
        .modified(
            &main("invoice/Invoices.java"),
            "package com.acme.invoice;\n\nimport com.acme.money.Money;\n\nclass Invoices {\n    static Money total() {\n        return new Money(1);\n    }\n\n    static Money tax() {\n        return new Money(3);\n    }\n}\n",
            "package com.acme.invoice;\n\nimport com.acme.money.Money;\n\nclass Invoices {\n    static Money total() {\n        return new Money(2);\n    }\n\n    static Money tax() {\n        return new Money(4);\n    }\n}\n",
        )
        .modified(
            &main("report/Reports.java"),
            "package com.acme.report;\n\nimport com.acme.money.Money;\n\nclass Reports {\n    static Money report() {\n        return new Money(5);\n    }\n}\n",
            "package com.acme.report;\n\nimport com.acme.money.Money;\n\nclass Reports {\n    static Money report() {\n        return new Money(6);\n    }\n}\n",
        )
        // A thread across two classes of one package.
        .modified(
            &main("pay/Rates.java"),
            "package com.acme.pay;\n\nclass Rates {\n    static int baseRate() {\n        return 10;\n    }\n}\n",
            "package com.acme.pay;\n\nclass Rates {\n    static int baseRate() {\n        return 12;\n    }\n}\n",
        )
        .modified(
            &main("pay/Payroll.java"),
            "package com.acme.pay;\n\nclass Payroll {\n    static int pay(int hours) {\n        return hours * Rates.baseRate();\n    }\n}\n",
            "package com.acme.pay;\n\nclass Payroll {\n    static int pay(int hours) {\n        return hours * Rates.baseRate() + 1;\n    }\n}\n",
        )
        // A deleted method, and the code that stopped using it.
        .modified(
            &main("report/Legacy.java"),
            "package com.acme.report;\n\nclass Legacy {\n    static int keep() {\n        return 1;\n    }\n\n    static int oldTotal(int[] xs) {\n        return xs.length;\n    }\n}\n",
            "package com.acme.report;\n\nclass Legacy {\n    static int keep() {\n        return 1;\n    }\n}\n",
        )
        .modified(
            &main("report/Summary.java"),
            "package com.acme.report;\n\nclass Summary {\n    static int summary(int[] xs) {\n        return Legacy.oldTotal(xs);\n    }\n}\n",
            "package com.acme.report;\n\nclass Summary {\n    static int summary(int[] xs) {\n        return 0;\n    }\n}\n",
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
    let id = |path: &str, symbol: &str| format!("{}#{symbol}", main(path));
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        [id("money/Money.java", "class:Money")]
    );
    assert_eq!(
        section_node_ids(&s, "thread: Payroll.pay"),
        [
            id("pay/Rates.java", "method:Rates.baseRate"),
            id("pay/Payroll.java", "method:Payroll.pay"),
        ]
    );
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            id("invoice/Invoices.java", "method:Invoices.total"),
            id("invoice/Invoices.java", "method:Invoices.tax"),
            id("report/Reports.java", "method:Reports.report"),
        ]
    );
    assert_eq!(
        section_node_ids(&s, "removal: Removed Legacy.oldTotal"),
        [
            id("report/Legacy.java", "method:Legacy.oldTotal"),
            id("report/Summary.java", "method:Summary.summary"),
        ]
    );
}
