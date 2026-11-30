//! Kotlin in the Guided view: symbols and their blocks, references through packages and imports
//! (Java's too), inheritance, and the flow's sections.

mod support;

use reviewer_structure::{LineSpan, LinkKind, Side};
use support::{Fixture, depends_on, node, section_node_ids, sections};

const INVOICE_OLD: &str = r#"
package com.acme.billing

const val LIMIT = 3

/**
 * An invoice.
 */
@Serializable
data class Invoice(val total: Int) {
    fun pay(): Int {
        return total
    }

    fun legacy(): Int {
        return 1
    }

    companion object {
        fun empty() = Invoice(0)
    }

    enum class Status { DRAFT, SENT }
}

object Registry {
    fun register(invoice: Invoice) {}
}

object Keys { const val A = "a" }

// Issues one.
fun issue(): Invoice = Invoice.empty()
"#;

const INVOICE_NEW: &str = r#"
package com.acme.billing

const val LIMIT = 4

/**
 * An invoice to pay.
 */
@Serializable
data class Invoice(val total: Int) {
    fun pay(): Int {
        return total + 1
    }

    companion object {
        fun empty() = Invoice(LIMIT)
    }

    enum class Status { DRAFT, SENT, PAID }
}

object Registry {
    fun register(invoice: Invoice) {
        println(invoice)
    }
}

object Keys { const val A = "a" }

// Issues one invoice.
fun issue(): Invoice = Invoice.empty()
"#;

#[test]
fn blocks_attach_to_functions_classes_objects_and_companions() {
    let path = "src/main/kotlin/com/acme/billing/Invoice.kt";
    let fixture = Fixture::new().modified(path, INVOICE_OLD, INVOICE_NEW);
    let s = fixture.build();
    let blocks = fixture.block_ids(path);
    assert_eq!(blocks.len(), 8);
    let attached = |symbol: &str| node(&s, &format!("{path}#{symbol}")).blocks.clone();
    assert_eq!(attached("module"), [blocks[0].clone()]);
    // KDoc belongs to the class.
    assert_eq!(attached("class:Invoice"), [blocks[1].clone()]);
    assert_eq!(attached("method:Invoice.pay"), [blocks[2].clone()]);
    let deleted = node(&s, &format!("{path}#method:Invoice.legacy"));
    assert_eq!(deleted.blocks, [blocks[3].clone()]);
    assert_eq!(
        deleted.span,
        Some(LineSpan {
            side: Side::Old,
            start: 14,
            end: 16
        })
    );
    // An unnamed companion object's members are the class's.
    assert_eq!(attached("method:Invoice.empty"), [blocks[4].clone()]);
    assert_eq!(attached("class:Invoice.Status"), [blocks[5].clone()]);
    assert_eq!(attached("method:Registry.register"), [blocks[6].clone()]);
    assert_eq!(attached("function:issue"), [blocks[7].clone()]);
    assert_eq!(
        node(&s, &format!("{path}#class:Invoice")).span,
        Some(LineSpan {
            side: Side::New,
            start: 8,
            end: 19
        })
    );
}

/// A file under `src/main/kotlin/com/acme/`.
fn main(path: &str) -> String {
    format!("src/main/kotlin/com/acme/{path}")
}

#[test]
fn packages_imports_and_members_resolve() {
    let s = Fixture::new()
        .modified(
            &main("money/Money.kt"),
            "package com.acme.money\n\nclass Money(val cents: Int) {\n    companion object {\n        fun of(cents: Int) = Money(cents)\n    }\n}\n",
            "package com.acme.money\n\nclass Money(val cents: Int) {\n    companion object {\n        fun of(cents: Int) = Money(cents * 1)\n    }\n}\n",
        )
        // Top-level functions in a file named after none of them.
        .modified(
            &main("util/Strings.kt"),
            "package com.acme.util\n\nfun upper(s: String) = s\n",
            "package com.acme.util\n\nfun upper(s: String) = s.uppercase()\n",
        )
        // Java, from Kotlin.
        .modified(
            "src/main/java/com/acme/util/Numbers.java",
            "package com.acme.util;\n\npublic final class Numbers {\n    public static int clamp(int x) {\n        return x;\n    }\n}\n",
            "package com.acme.util;\n\npublic final class Numbers {\n    public static int clamp(int x) {\n        return Math.max(0, x);\n    }\n}\n",
        )
        .modified(
            &main("billing/Invoice.kt"),
            r#"
package com.acme.billing

import com.acme.money.Money as Cash
import com.acme.util.*

class Invoice {
    fun total(cents: Int): Cash = Cash.of(Numbers.clamp(cents))

    fun label() = upper(name())

    fun name() = "invoice"
}
"#,
            r#"
package com.acme.billing

import com.acme.money.Money as Cash
import com.acme.util.*

class Invoice {
    fun total(cents: Int): Cash = Cash.of(Numbers.clamp(cents + 0))

    fun label() = upper(this.name())

    fun name() = "invoice #1"
}
"#,
        )
        .modified(
            &main("billing/Totals.kt"),
            "package com.acme.billing\n\nobject Totals {\n    fun sum(): Any? = null\n}\n",
            "package com.acme.billing\n\nobject Totals {\n    fun sum(): Any? = Invoice()\n}\n",
        )
        .modified(
            "src/test/kotlin/com/acme/billing/TotalsTest.kt",
            "package com.acme.billing\n\nclass TotalsTest {\n    fun sums() {\n    }\n}\n",
            "package com.acme.billing\n\nclass TotalsTest {\n    fun sums() {\n        Totals.sum()\n    }\n}\n",
        )
        .build();
    let id = |path: &str, symbol: &str| format!("{}#{symbol}", main(path));
    // Java through an on-demand import, and an aliased import to a companion object's function.
    assert_eq!(
        depends_on(&s, &id("billing/Invoice.kt", "method:Invoice.total")),
        [
            "src/main/java/com/acme/util/Numbers.java#method:Numbers.clamp".to_string(),
            id("money/Money.kt", "method:Money.of"),
        ]
    );
    // A member of the class, and a top-level function through an on-demand import.
    assert_eq!(
        depends_on(&s, &id("billing/Invoice.kt", "method:Invoice.label")),
        [
            id("billing/Invoice.kt", "method:Invoice.name"),
            id("util/Strings.kt", "function:upper"),
        ]
    );
    // A class of the same package: it stands for its changed members.
    assert_eq!(
        depends_on(&s, &id("billing/Totals.kt", "method:Totals.sum")),
        [
            id("billing/Invoice.kt", "method:Invoice.total"),
            id("billing/Invoice.kt", "method:Invoice.label"),
            id("billing/Invoice.kt", "method:Invoice.name"),
        ]
    );
    // The same package in another source root, an object's function.
    assert_eq!(
        depends_on(
            &s,
            "src/test/kotlin/com/acme/billing/TotalsTest.kt#method:TotalsTest.sums"
        ),
        [id("billing/Totals.kt", "method:Totals.sum")]
    );
}

#[test]
fn packages_resolve_when_directories_leave_the_root_package_out() {
    let s = Fixture::new()
        .modified(
            "src/main/kotlin/network/Socket.kt",
            "package org.example.network\n\nfun connect() = 1\n",
            "package org.example.network\n\nfun connect() = 2\n",
        )
        .modified(
            "src/main/kotlin/app/Main.kt",
            "package org.example.app\n\nimport org.example.network.connect\n\nfun main() {\n    connect()\n}\n",
            "package org.example.app\n\nimport org.example.network.connect\n\nfun main() {\n    connect()\n    connect()\n}\n",
        )
        .build();
    assert_eq!(
        depends_on(&s, "src/main/kotlin/app/Main.kt#function:main"),
        ["src/main/kotlin/network/Socket.kt#function:connect"]
    );
}

#[test]
fn supertypes_are_bases_and_members_override() {
    let s = Fixture::new()
        .modified(
            &main("store/Store.kt"),
            "package com.acme.store\n\ninterface Store {\n    fun save(x: Int)\n}\n",
            "package com.acme.store\n\ninterface Store {\n    fun save(x: Int): Unit\n}\n",
        )
        .modified(
            &main("store/sql/SqlStore.kt"),
            "package com.acme.store.sql\n\nimport com.acme.store.Store\n\nclass SqlStore : Base<String>(), Store {\n    override fun save(x: Int) {\n    }\n}\n",
            "package com.acme.store.sql\n\nimport com.acme.store.Store\n\nclass SqlStore : Base<String>(), Store {\n    override fun save(x: Int) {\n        println(x)\n    }\n}\n",
        )
        .build();
    let save = &node(
        &s,
        &format!("{}#method:SqlStore.save", main("store/sql/SqlStore.kt")),
    )
    .depends_on;
    assert_eq!(save.len(), 1);
    assert_eq!(
        (save[0].node.as_str(), save[0].kind),
        (
            main("store/Store.kt#method:Store.save").as_str(),
            LinkKind::Inherits
        )
    );
}

#[test]
fn a_kotlin_change_reads_as_concepts_threads_adoption_and_removals() {
    let s = Fixture::new()
        // A class three changed functions in two packages use: a concept they adopt.
        .modified(
            &main("money/Money.kt"),
            "package com.acme.money\n\nclass Money(val cents: Int) {\n    val currency = \"EUR\"\n}\n",
            "package com.acme.money\n\nclass Money(val cents: Int) {\n    val currency = \"PLN\"\n}\n",
        )
        .modified(
            &main("invoice/Invoices.kt"),
            "package com.acme.invoice\n\nimport com.acme.money.Money\n\nfun total() = Money(1)\n\nfun tax() = Money(3)\n",
            "package com.acme.invoice\n\nimport com.acme.money.Money\n\nfun total() = Money(2)\n\nfun tax() = Money(4)\n",
        )
        .modified(
            &main("report/Reports.kt"),
            "package com.acme.report\n\nimport com.acme.money.Money\n\nfun report() = Money(5)\n",
            "package com.acme.report\n\nimport com.acme.money.Money\n\nfun report() = Money(6)\n",
        )
        // A thread across two files of one package.
        .modified(
            &main("pay/Rates.kt"),
            "package com.acme.pay\n\nfun baseRate() = 10\n",
            "package com.acme.pay\n\nfun baseRate() = 12\n",
        )
        .modified(
            &main("pay/Payroll.kt"),
            "package com.acme.pay\n\nfun pay(hours: Int) = hours * baseRate()\n",
            "package com.acme.pay\n\nfun pay(hours: Int) = hours * baseRate() + 1\n",
        )
        // A deleted function, and the code that stopped using it.
        .modified(
            &main("report/Legacy.kt"),
            "package com.acme.report\n\nfun keep() = 1\n\nfun oldTotal(xs: List<Int>) = xs.size\n",
            "package com.acme.report\n\nfun keep() = 1\n",
        )
        .modified(
            &main("report/Summary.kt"),
            "package com.acme.report\n\nfun summary(xs: List<Int>) = oldTotal(xs)\n",
            "package com.acme.report\n\nfun summary(xs: List<Int>) = 0\n",
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "concepts: New concepts",
            "thread: pay",
            "adoption: Adopting Money",
            "removal: Removed oldTotal",
        ]
    );
    let id = |path: &str, symbol: &str| format!("{}#{symbol}", main(path));
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        [id("money/Money.kt", "class:Money")]
    );
    assert_eq!(
        section_node_ids(&s, "thread: pay"),
        [
            id("pay/Rates.kt", "function:baseRate"),
            id("pay/Payroll.kt", "function:pay"),
        ]
    );
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            id("invoice/Invoices.kt", "function:total"),
            id("invoice/Invoices.kt", "function:tax"),
            id("report/Reports.kt", "function:report"),
        ]
    );
    assert_eq!(
        section_node_ids(&s, "removal: Removed oldTotal"),
        [
            id("report/Legacy.kt", "function:oldTotal"),
            id("report/Summary.kt", "function:summary"),
        ]
    );
}
