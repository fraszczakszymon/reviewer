//! The Guided flow's sections: docs, concepts, threads, adoption groups, removals,
//! compositions, resources, tests, noise; and the edges they rest on (containment,
//! inheritance, old-side references).

mod support;

use reviewer_structure::{LinkKind, TestMatcher, module_of};
use support::{Fixture, node, section_node_ids, sections};

#[test]
fn docs_lead_and_resources_and_noise_trail() {
    let s = Fixture::new()
        .modified("README.md", "# App\n", "# App\n\nNow with totals.\n")
        .modified(
            "app/total.py",
            "def total(xs):\n    return sum(xs)\n",
            "def total(xs):\n    return sum(xs) or 0\n",
        )
        .modified("data/rates.json", "{\"a\": 1}\n", "{\"a\": 2}\n")
        .noise("poetry.lock", "a\n", "b\n")
        .build();
    assert_eq!(
        sections(&s),
        [
            "intro: Intro",
            "thread: total",
            "resources: Resources",
            "noise: Generated and noise"
        ]
    );
}

/// `Money` changes and three changed functions in two files use it.
fn money_fixture() -> Fixture {
    Fixture::new()
        .modified(
            "app/money.py",
            "class Money:\n    currency = 'EUR'\n\n    def __init__(self, cents):\n        self.cents = cents\n",
            "class Money:\n    currency = 'PLN'\n\n    def __init__(self, cents):\n        self.cents = cents\n",
        )
        .modified(
            "app/invoice.py",
            "from app.money import Money\n\n\ndef invoice_total():\n    return Money(1)\n\n\ndef invoice_tax():\n    return Money(3)\n",
            "from app.money import Money\n\n\ndef invoice_total():\n    return Money(2)\n\n\ndef invoice_tax():\n    return Money(4)\n",
        )
        .modified(
            "app/report.py",
            "from app.money import Money\n\n\ndef report():\n    return Money(5)\n",
            "from app.money import Money\n\n\ndef report():\n    return Money(6)\n",
        )
}

#[test]
fn a_symbol_used_across_files_is_a_new_concept_read_first() {
    let s = money_fixture().build();
    assert_eq!(
        sections(&s),
        ["concepts: New concepts", "adoption: Adopting Money"]
    );
    assert_eq!(
        section_node_ids(&s, "concepts: New concepts"),
        ["app/money.py#class:Money"]
    );
    // Sites whose only changed dependency is the concept are reviewed as one batch.
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting Money"),
        [
            "app/invoice.py#function:invoice_total",
            "app/invoice.py#function:invoice_tax",
            "app/report.py#function:report",
        ]
    );
}

#[test]
fn code_that_starts_using_the_same_unchanged_helper_is_one_adoption_group() {
    let site = |name: &str| {
        (
            format!("def {name}(x):\n    return str(x)\n"),
            format!("from lib.fmt import money\n\n\ndef {name}(x):\n    return money(x)\n"),
        )
    };
    let (a_old, a_new) = site("show_a");
    let (b_old, b_new) = site("show_b");
    let (c_old, c_new) = site("show_c");
    let s = Fixture::new()
        .unchanged(
            "lib/fmt.py",
            "def money(cents):\n    return f'{cents / 100:.2f}'\n",
        )
        .modified("app/a.py", &a_old, &a_new)
        .modified("app/b.py", &b_old, &b_new)
        .modified("app/c.py", &c_old, &c_new)
        .build();
    assert_eq!(sections(&s), ["adoption: Adopting money"]);
    assert_eq!(
        section_node_ids(&s, "adoption: Adopting money"),
        [
            "app/a.py#function:show_a",
            "app/b.py#function:show_b",
            "app/c.py#function:show_c",
        ]
    );
}

#[test]
fn a_step_composing_separate_threads_comes_after_the_last_of_them() {
    let chain = |name: &str| {
        (
            format!(
                "def {name}_core():\n    return 1\n\n\ndef {name}():\n    return {name}_core()\n"
            ),
            format!(
                "def {name}_core():\n    return 2\n\n\ndef {name}():\n    return {name}_core() + 1\n"
            ),
        )
    };
    let (a_old, a_new) = chain("alpha");
    let (b_old, b_new) = chain("beta");
    let (c_old, c_new) = chain("gamma");
    let s = Fixture::new()
        .modified("app/alpha.py", &a_old, &a_new)
        .modified("app/beta.py", &b_old, &b_new)
        .modified("app/gamma.py", &c_old, &c_new)
        .modified(
            "app/main.py",
            "from app.alpha import alpha\nfrom app.beta import beta\nfrom app.gamma import gamma\n\n\ndef wire():\n    return alpha(), beta(), gamma()\n",
            "from app.alpha import alpha\nfrom app.beta import beta\nfrom app.gamma import gamma\n\n\ndef wire():\n    return [alpha(), beta(), gamma()]\n",
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "thread: alpha",
            "thread: beta",
            "thread: gamma",
            "composition: wire"
        ]
    );
    assert_eq!(
        section_node_ids(&s, "thread: alpha"),
        [
            "app/alpha.py#function:alpha_core",
            "app/alpha.py#function:alpha"
        ]
    );
}

/// `old_total` is deleted; `summary` stops using it.
fn removal_fixture() -> Fixture {
    Fixture::new()
        .deleted("app/legacy.py", "def old_total(xs):\n    return sum(xs)\n")
        .modified(
            "app/report.py",
            "from app.legacy import old_total\n\n\ndef summary(xs):\n    return old_total(xs)\n",
            "def summary(xs):\n    return len(xs)\n",
        )
}

#[test]
fn deleted_code_is_a_removal_with_the_sites_that_dropped_it() {
    let s = removal_fixture().build();
    assert_eq!(sections(&s), ["removal: Removed old_total"]);
    assert_eq!(
        section_node_ids(&s, "removal: Removed old_total"),
        [
            "app/legacy.py#function:old_total",
            "app/report.py#function:summary"
        ]
    );
    let dropped = &node(&s, "app/report.py#function:summary").depends_on;
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].node, "app/legacy.py#function:old_total");
    assert!(dropped[0].removed);

    // Without the base revision there are no old-side edges: the site stays a thread.
    let s = removal_fixture().build_without_base();
    assert_eq!(
        sections(&s),
        ["thread: summary", "removal: Removed old_total"]
    );
}

#[test]
fn members_link_to_their_class_and_overrides_to_the_base_member() {
    let s = Fixture::new()
        .modified(
            "app/shape.py",
            "class Shape:\n    sides = 3\n\n    def area(self):\n        return 1\n",
            "class Shape:\n    sides = 4\n\n    def area(self):\n        return 2\n",
        )
        .modified(
            "app/ports.py",
            "class Store:\n    def save(self, x):\n        raise NotImplementedError\n",
            "class Store:\n    def save(self, x):\n        raise NotImplementedError('save')\n",
        )
        .modified(
            "app/sql.py",
            "from app.ports import Store\n\n\nclass SqlStore(Store):\n    def save(self, x):\n        return x\n",
            "from app.ports import Store\n\n\nclass SqlStore(Store):\n    def save(self, x):\n        return [x]\n",
        )
        .build();
    let area = &node(&s, "app/shape.py#method:Shape.area").depends_on;
    assert_eq!(
        (area[0].node.as_str(), area[0].kind),
        ("app/shape.py#class:Shape", LinkKind::Member)
    );
    let save = &node(&s, "app/sql.py#method:SqlStore.save").depends_on;
    assert_eq!(
        (save[0].node.as_str(), save[0].kind),
        ("app/ports.py#method:Store.save", LinkKind::Inherits)
    );
    // The protocol is read before its implementation.
    assert_eq!(
        section_node_ids(&s, "thread: SqlStore.save"),
        [
            "app/ports.py#method:Store.save",
            "app/sql.py#method:SqlStore.save"
        ]
    );
}

#[test]
fn tests_follow_their_subject_and_the_rest_wait_at_the_end() {
    let s = Fixture::new()
        .modified(
            "app/ports.py",
            "class Store:\n    def save(self, x):\n        raise NotImplementedError\n",
            "class Store:\n    def save(self, x):\n        raise NotImplementedError('save')\n",
        )
        .modified(
            "app/sql.py",
            "from app.ports import Store\n\n\nclass SqlStore(Store):\n    def save(self, x):\n        return x\n",
            "from app.ports import Store\n\n\nclass SqlStore(Store):\n    def save(self, x):\n        return [x]\n",
        )
        .modified(
            "app/api.py",
            "def get_status():\n    return 'ok'\n",
            "def get_status():\n    return 'fine'\n",
        )
        // A fake implementing the protocol.
        .modified(
            "tests/fakes.py",
            "from app.ports import Store\n\n\nclass FakeStore(Store):\n    def save(self, x):\n        return None\n",
            "from app.ports import Store\n\n\nclass FakeStore(Store):\n    def save(self, x):\n        return x\n",
        )
        // Uses the implementation directly.
        .modified(
            "tests/test_sql.py",
            "from app.sql import SqlStore\n\n\ndef test_save():\n    assert SqlStore().save(1) == 1\n",
            "from app.sql import SqlStore\n\n\ndef test_save():\n    assert SqlStore().save(1) == [1]\n",
        )
        // Reaches the endpoint over HTTP: only its name says what it tests.
        .modified(
            "tests/test_status.py",
            "def describe_get_status():\n    assert client.get('/status').text == 'ok'\n",
            "def describe_get_status():\n    assert client.get('/status').text == 'fine'\n",
        )
        .modified(
            "tests/test_misc.py",
            "def test_nothing():\n    assert True\n",
            "def test_nothing():\n    assert 1\n",
        )
        .build();
    assert_eq!(
        sections(&s),
        [
            "thread: SqlStore.save",
            "thread: get_status",
            "tests: Tests"
        ]
    );
    assert_eq!(
        section_node_ids(&s, "thread: SqlStore.save"),
        [
            "app/ports.py#method:Store.save",
            "tests/fakes.py#method:FakeStore.save",
            "app/sql.py#method:SqlStore.save",
            "tests/test_sql.py#function:test_save",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "thread: get_status"),
        [
            "app/api.py#function:get_status",
            "tests/test_status.py#function:describe_get_status",
        ]
    );
    assert_eq!(
        section_node_ids(&s, "tests: Tests"),
        ["tests/test_misc.py#function:test_nothing"]
    );
    assert!(node(&s, "tests/fakes.py#method:FakeStore.save").test);
}

#[test]
fn a_repository_adds_its_own_test_globs() {
    let fixture = Fixture::new()
        .modified(
            "app/user.py",
            "def make_user():\n    return 1\n",
            "def make_user():\n    return 2\n",
        )
        .modified(
            "seed/factories.py",
            "from app.user import make_user\n\n\ndef user_factory():\n    return make_user()\n",
            "from app.user import make_user\n\n\ndef user_factory():\n    return [make_user()]\n",
        );
    let factory = "seed/factories.py#function:user_factory";
    assert!(!node(&fixture.build(), factory).test);
    let s = fixture.with_test_globs(&["seed/**"]);
    assert!(node(&s, factory).test);
    assert_eq!(
        section_node_ids(&s, "thread: make_user"),
        ["app/user.py#function:make_user", factory]
    );
}

#[test]
fn the_built_in_globs_know_the_common_ecosystems_tests() {
    let tests = TestMatcher::new(&[]).expect("the built-in globs compile");
    for path in [
        "tests/test_api.py",
        "web/src/App.test.tsx",
        "billing/invoice_test.go",
        "billing/testdata/invoice.golden",
        "src/test/java/com/acme/InvoiceTest.java",
        "src/test/kotlin/com/acme/InvoiceTest.kt",
        "Billing.Tests/InvoiceTests.cs",
        "test/Acme.Billing.UnitTests/FakeStore.cs",
        "tests/Unit/InvoiceTest.php",
    ] {
        assert!(tests.is_test(path), "{path}");
    }
    for path in [
        "src/main/java/com/acme/Invoice.java",
        "src/Billing/Invoice.cs",
        "billing/invoice.go",
        "app/Models/Invoice.php",
    ] {
        assert!(!tests.is_test(path), "{path}");
    }
}

#[test]
fn modules_are_python_modules_packages_and_apps() {
    assert_eq!(module_of("src/modules/payroll/domain/shift.py"), "payroll");
    assert_eq!(module_of("packages/core/src/schemas/shift.ts"), "core");
    assert_eq!(module_of("apps/web/src/routes/index.tsx"), "web");
    assert_eq!(module_of("tool/cli.py"), "tool");
    assert_eq!(module_of("README.md"), "(root)");
}
