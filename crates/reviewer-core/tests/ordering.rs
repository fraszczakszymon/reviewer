//! Ordering runs, stale orderings and follow-up questions (tickets 26–29), through the core
//! service API on real fixture repositories, with a `FakeProvider` standing in for the Anthropic
//! API (no network). A counting wrapper checks that nothing reaches the provider unless an
//! estimate, a run or a question was asked for.

mod support;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use reviewer_core::{
    Core, FollowUpTarget, OrderingLayerKind, PrOrdering, ReadingDirection, RepositoryId,
};
use reviewer_llm::{
    FakeProvider, FakeReply, FollowUpAnswer, FollowUpEstimate, FollowUpScope, LlmError,
    LlmProvider, OrderingEstimate, OrderingInput, OrderingRun, OrderingSession, PricingTable,
    Purpose, RunOptions, UNPLACED_TITLE, Usage,
};
use reviewer_testkit::write;
use serde_json::{Value, json};
use support::review::sync_new_revision;
use support::scenario::Scenario;

// ─── A provider that counts what reaches it ─────────────────────────────────

/// A `FakeProvider` that remembers which of its methods were called.
struct Counting {
    fake: FakeProvider,
    calls: Mutex<Vec<&'static str>>,
}

impl Counting {
    fn new(fake: FakeProvider) -> Arc<Self> {
        Arc::new(Counting {
            fake,
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    fn note(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

impl LlmProvider for Counting {
    fn pricing(&self) -> &PricingTable {
        self.fake.pricing()
    }

    fn estimate_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingEstimate, LlmError> {
        self.note("estimate_ordering");
        self.fake.estimate_ordering(input, opts)
    }

    fn run_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingRun, LlmError> {
        self.note("run_ordering");
        self.fake.run_ordering(input, opts)
    }

    fn estimate_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        now_unix: i64,
    ) -> Result<FollowUpEstimate, LlmError> {
        self.note("estimate_followup");
        self.fake
            .estimate_followup(session, scope, question, now_unix)
    }

    fn ask_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        max_tokens: Option<u32>,
    ) -> Result<FollowUpAnswer, LlmError> {
        self.note("ask_followup");
        self.fake.ask_followup(session, scope, question, max_tokens)
    }
}

// ─── Fixture ────────────────────────────────────────────────────────────────

const SHIFT: &str = "\
class Shift:
    def __init__(self, hours):
        self.hours = hours

    def is_overtime(self):
        return self.hours > 8
";

const COMPUTE_PAY: &str = "\
from modules.payroll.domain.shift import Shift


def compute_pay(hours, rate):
    shift = Shift(hours)
    return hours * rate
";

const API: &str = "\
from modules.payroll.application.compute_pay import compute_pay


def pay_endpoint(request):
    return {\"pay\": compute_pay(request[\"hours\"], request[\"rate\"])}
";

const LOCK_V1: &str = "[[package]]\nname = \"a\"\nversion = \"1.0\"\n";
const LOCK_V2: &str = "[[package]]\nname = \"a\"\nversion = \"2.0\"\n";

/// The shift's changes (a changed method and a new one) make one class node.
const SHIFT_CLASS: &str = "modules/payroll/domain/shift.py#class:Shift";
const COMPUTE: &str = "modules/payroll/application/compute_pay.py#function:compute_pay";
const ENDPOINT: &str = "modules/payroll/presentation/api.py#function:pay_endpoint";
const LOCKFILE: &str = "poetry.lock#file";

fn shift_changed() -> String {
    SHIFT.replace("> 8", "> 10")
        + "\n    def overtime_hours(self):\n        return max(0, self.hours - 10)\n"
}

fn compute_pay_changed() -> String {
    COMPUTE_PAY.replace(
        "    return hours * rate\n",
        "    return hours * rate + shift.overtime_hours() * rate / 2\n",
    )
}

/// A followed PR of a Python modular monolith touching its domain, application and presentation
/// layers, plus a lockfile (noise).
struct Pr {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    number: u64,
    llm: Arc<Counting>,
}

impl Pr {
    fn new() -> Self {
        Self::with(FakeProvider::new())
    }

    fn with(fake: FakeProvider) -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base",
            vec![
                write("modules/payroll/__init__.py", ""),
                write("modules/payroll/domain/shift.py", SHIFT),
                write("modules/payroll/application/compute_pay.py", COMPUTE_PAY),
                write("modules/payroll/presentation/api.py", API),
                write("poetry.lock", LOCK_V1),
            ],
        );
        s.fx.create_branch("feature", "main");
        s.fx.commit(
            "feature",
            "overtime",
            vec![
                write("modules/payroll/domain/shift.py", shift_changed()),
                write(
                    "modules/payroll/application/compute_pay.py",
                    compute_pay_changed(),
                ),
                write(
                    "modules/payroll/presentation/api.py",
                    API.replace("{\"pay\":", "{\"currency\": \"EUR\", \"pay\":"),
                ),
                write("poetry.lock", LOCK_V2),
            ],
        );
        let number = s.fx.open_pr("feature", "main");
        s.publish_with(number, |pr| pr.title("Pay overtime"));
        let llm = Counting::new(fake);
        let core = s.open_core_with_llm(llm.clone());
        let id = s.register(&core).id;
        core.follow_pull_request(id, number).expect("follow the PR");
        Self {
            s,
            core,
            id,
            number,
            llm,
        }
    }

    /// Opens the core again (a restart) with another provider.
    fn reopen(&mut self, fake: FakeProvider) {
        self.llm = Counting::new(fake);
        self.core = self.s.open_core_with_llm(self.llm.clone());
    }

    fn ordering(&self) -> Option<PrOrdering> {
        self.core
            .ordering(self.id, self.number)
            .expect("read the ordering")
    }

    fn run(&self) -> PrOrdering {
        self.core
            .run_ordering(self.id, self.number)
            .expect("run the ordering")
    }

    fn head(&self) -> String {
        self.core
            .pinned_revision(self.id, self.number)
            .unwrap()
            .head
            .to_string()
    }

    /// Pushes `head` to the PR, syncs and moves the review to the new revision.
    fn move_to_new_head(&self, head: &str) {
        self.s.github.push(&self.s.repo.pr(self.number), head);
        let revision = sync_new_revision(&self.core, self.number);
        self.core
            .move_to_revision(self.id, self.number, revision)
            .expect("move to the new revision");
    }

    fn requests(&self) -> Vec<Value> {
        self.llm.fake.requests()
    }
}

fn layer_titles(ordering: &PrOrdering) -> Vec<&str> {
    ordering.layers.iter().map(|l| l.title.as_str()).collect()
}

/// Per layer, its node ids.
fn layer_nodes(ordering: &PrOrdering) -> Vec<(&str, Vec<&str>)> {
    ordering
        .layers
        .iter()
        .map(|l| {
            (
                l.title.as_str(),
                l.nodes.iter().map(|n| n.node_id.as_str()).collect(),
            )
        })
        .collect()
}

fn node<'a>(ordering: &'a PrOrdering, id: &str) -> &'a reviewer_core::OrderingNode {
    ordering
        .layers
        .iter()
        .flat_map(|l| &l.nodes)
        .find(|n| n.node_id == id)
        .unwrap_or_else(|| panic!("no node {id} in {:#?}", layer_nodes(ordering)))
}

fn usage(input: u64, write: u64, read: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        cache_write_5m_tokens: write,
        cache_read_tokens: read,
        output_tokens: output,
        ..Usage::default()
    }
}

/// A scripted ordering: the domain and application nodes in "Foundations" (with a made-up id),
/// the endpoint left out, an explanation and a flag on the `Shift` class.
fn scripted_ordering(pr: &Pr) -> Value {
    let input = pr.core.ordering_input(pr.id, pr.number).unwrap();
    let foundations: Vec<&str> = input
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| id.contains("/domain/"))
        .chain(["modules/payroll/domain/made_up.py#function:nope"])
        .collect();
    json!({
        "summary": "Pays overtime above ten hours.",
        "layers": [
            {
                "title": "Foundations",
                "narrative": "The shift learns about overtime.",
                "node_ids": foundations,
                "transition": "Pay builds on it."
            },
            {
                "title": "Pay",
                "narrative": "Pay adds the overtime premium.",
                "node_ids": [COMPUTE],
                "transition": ""
            }
        ],
        "nodes": [
            {
                "node_id": SHIFT_CLASS,
                "explanation": "The threshold moves from 8 to 10 hours.",
                "attention": "look_closely",
                "attention_reason": "Changes who gets overtime."
            },
            {"node_id": COMPUTE, "attention": "normal"}
        ]
    })
}

// ─── The adapter ────────────────────────────────────────────────────────────

#[test]
fn the_input_is_the_structure_dependencies_first_without_noise() {
    let pr = Pr::new();
    let input = pr.core.ordering_input(pr.id, pr.number).unwrap();
    let built = pr
        .core
        .pr_structure(pr.id, pr.number, ReadingDirection::DependenciesFirst)
        .unwrap();

    assert_eq!(input.title, "Pay overtime");
    // One input layer per section of the flow, noise aside.
    let layers: Vec<&str> = input.layers.iter().map(|l| l.name.as_str()).collect();
    let sections: Vec<&str> = built
        .structure
        .sections
        .iter()
        .filter(|s| s.kind != reviewer_structure::SectionKind::Noise)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(layers, sections);

    // Every node in reading order, except the lockfile.
    let expected: Vec<&str> = built
        .structure
        .nodes()
        .map(|n| n.id.as_str())
        .filter(|id| *id != LOCKFILE)
        .collect();
    let sent: Vec<&str> = input.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(sent, expected);
    assert!(sent.contains(&SHIFT_CLASS) && sent.contains(&COMPUTE) && sent.contains(&ENDPOINT));
    assert_eq!(input.noise_paths, ["poetry.lock"]);
    assert!(
        input
            .nodes
            .iter()
            .all(|n| !n.noise && n.path != "poetry.lock")
    );

    // Each node carries the diff of its hunks, its layer, module and edges.
    let compute = input.nodes.iter().find(|n| n.id == COMPUTE).unwrap();
    assert!(compute.diff.starts_with("@@ -"), "{}", compute.diff);
    assert!(
        compute
            .diff
            .contains("+    return hours * rate + shift.overtime_hours() * rate / 2\n"),
        "{}",
        compute.diff
    );
    assert!(compute.diff.contains("-    return hours * rate\n"));
    // Its section of the Guided flow: the thread ending at the endpoint.
    assert_eq!(compute.layer, "pay_endpoint");
    assert_eq!(compute.module.as_deref(), Some("payroll"));
    assert!(
        compute
            .depends_on
            .iter()
            .any(|id| id.contains("/domain/shift.py")),
        "{:?}",
        compute.depends_on
    );
    assert!(compute.used_by.iter().any(|id| id == ENDPOINT));

    // The lockfile's contents are nowhere in what would be sent.
    let context = reviewer_llm::render_context(&input);
    assert!(!context.contains("version = \"2.0\""));
    assert!(!context.contains("poetry.lock"));

    // Building the input calls no LLM.
    assert!(pr.llm.calls().is_empty());
}

// ─── Runs, caching and the ledger ───────────────────────────────────────────

#[test]
fn a_run_shows_its_estimate_first_then_stores_the_result_and_records_usage() {
    let pr = Pr::new();
    assert_eq!(pr.ordering(), None);

    let estimate = pr.core.estimate_ordering(pr.id, pr.number).unwrap();
    assert_eq!(estimate.model, "claude-opus-5-5");
    assert!(estimate.input_tokens > 0 && estimate.cost > 0.0);
    assert_eq!(estimate.noise_files, 1);
    let input = pr.core.ordering_input(pr.id, pr.number).unwrap();
    assert_eq!(estimate.nodes as usize, input.nodes.len());
    // An estimate is free: nothing ran, nothing was recorded.
    assert_eq!(pr.llm.calls(), ["estimate_ordering"]);
    assert!(pr.core.usage_runs(10, None).unwrap().is_empty());
    assert_eq!(pr.ordering(), None);

    let ordering = pr.run();
    assert_eq!(pr.llm.calls(), ["estimate_ordering", "run_ordering"]);
    assert!(!ordering.stale);
    assert_eq!(ordering.generated_for.head_oid, pr.head());
    assert_eq!(ordering.summary, "Fake summary.");
    assert_eq!(ordering.changed_nodes, 0);
    // The fake orders by the engine's layers; the lockfile closes the ordering on its own.
    let last = ordering.layers.last().unwrap();
    assert_eq!(last.kind, OrderingLayerKind::Noise);
    assert_eq!(layer_nodes(&ordering).last().unwrap().1, [LOCKFILE]);
    let placed: Vec<&str> = ordering
        .layers
        .iter()
        .filter(|l| l.kind == OrderingLayerKind::Placed)
        .flat_map(|l| l.nodes.iter().map(|n| n.node_id.as_str()))
        .collect();
    let sent: Vec<&str> = input.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(placed, sent);
    assert!(
        ordering
            .layers
            .iter()
            .all(|l| l.kind != OrderingLayerKind::Unplaced)
    );
    // Narratives and transitions; the last placed layer leads nowhere.
    let placed_layers: Vec<_> = ordering
        .layers
        .iter()
        .filter(|l| l.kind == OrderingLayerKind::Placed)
        .collect();
    assert!(placed_layers.iter().all(|l| !l.narrative.is_empty()));
    assert!(placed_layers.len() == 1 || placed_layers[0].transition.is_some());
    assert_eq!(placed_layers.last().unwrap().transition, None);

    // The ledger: one ordering row for this PR and revision, with the fake's usage.
    let runs = pr
        .core
        .usage_runs(10, Some(("acme/widgets", pr.number)))
        .unwrap();
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.purpose, Purpose::Ordering);
    assert_eq!(run.revision, pr.head());
    assert_eq!(run.model, "claude-opus-5-5");
    assert_eq!(
        (
            run.input_tokens,
            run.cache_write_5m_tokens,
            run.output_tokens
        ),
        (100, 5_000, 800)
    );
    assert!(run.cost > 0.0);
    assert_eq!(ordering.run.cost, run.cost);
    assert_eq!(ordering.run.input_tokens, 100);
    let total = pr.core.pr_llm_cost("acme/widgets", pr.number).unwrap();
    assert_eq!(total.totals.runs, 1);
    assert_eq!(total.totals.cost, run.cost);

    // One request was "sent", and the lockfile wasn't in it.
    let requests = pr.requests();
    assert_eq!(requests.len(), 1);
    let sent = requests[0].to_string();
    assert!(!sent.contains("version = \\\"2.0\\\"") && !sent.contains("poetry.lock"));
    assert!(sent.contains(COMPUTE));
}

#[test]
fn reopening_the_pr_shows_the_cached_ordering_without_a_new_run() {
    let mut pr = Pr::new();
    let first = pr.run();
    // Asking again on the same revision is a read, not a run.
    assert_eq!(pr.ordering(), Some(first.clone()));

    pr.reopen(FakeProvider::new());
    let again = pr.ordering().expect("the cached ordering");
    assert_eq!(again, first);
    assert!(!again.stale);
    assert!(pr.llm.calls().is_empty());
    assert!(pr.requests().is_empty());
    assert_eq!(pr.core.usage_runs(10, None).unwrap().len(), 1);
}

#[test]
fn unknown_ids_are_rejected_and_left_out_nodes_are_unplaced() {
    let pr = Pr::new();
    pr.llm.fake.push_ordering_reply(FakeReply::ordering_json(
        &scripted_ordering(&pr),
        usage(50, 4_000, 0, 600),
    ));
    let ordering = pr.run();

    assert_eq!(ordering.summary, "Pays overtime above ten hours.");
    assert_eq!(
        layer_titles(&ordering),
        ["Foundations", "Pay", UNPLACED_TITLE, "Noise"]
    );
    assert_eq!(
        ordering.unknown_ids,
        ["modules/payroll/domain/made_up.py#function:nope"]
    );
    assert!(
        ordering
            .layers
            .iter()
            .flat_map(|l| &l.nodes)
            .all(|n| !n.node_id.contains("made_up"))
    );
    // The endpoint was left out: it's in Unplaced, which is the model's doing, not a change.
    let unplaced = &ordering.layers[2];
    assert_eq!(unplaced.kind, OrderingLayerKind::Unplaced);
    assert_eq!(layer_nodes(&ordering)[2].1, [ENDPOINT]);
    assert!(!unplaced.nodes[0].changed);
    assert_eq!(ordering.unplaced_by_model, [ENDPOINT]);
    assert_eq!(ordering.changed_nodes, 0);

    // Explanations only where the model gave one; the flag with its reason.
    let flagged = node(&ordering, SHIFT_CLASS);
    assert_eq!(
        flagged.explanation.as_deref(),
        Some("The threshold moves from 8 to 10 hours.")
    );
    assert_eq!(
        flagged.look_closely.as_deref(),
        Some("Changes who gets overtime.")
    );
    let plain = node(&ordering, COMPUTE);
    assert_eq!(
        (plain.explanation.as_ref(), plain.look_closely.as_ref()),
        (None, None)
    );
    assert_eq!(
        ordering.layers[0].transition.as_deref(),
        Some("Pay builds on it.")
    );
    assert_eq!(ordering.layers[1].transition, None);
}

#[test]
fn a_billed_failure_is_still_recorded() {
    let pr = Pr::new();
    let fake = &pr.llm.fake;
    fake.push_ordering_reply(FakeReply::Error(LlmError::Refusal {
        usage: usage(10, 5_000, 0, 40),
    }));
    fake.push_ordering_reply(FakeReply::text("not an ordering", usage(10, 5_000, 0, 70)));
    fake.push_ordering_reply(FakeReply::Error(LlmError::RateLimited {
        retry_after_secs: Some(30),
    }));

    let refused = pr.core.run_ordering(pr.id, pr.number).unwrap_err();
    assert_eq!(refused.code(), "llm");
    assert!(refused.to_string().contains("still billed"), "{refused}");
    let invalid = pr.core.run_ordering(pr.id, pr.number).unwrap_err();
    assert_eq!(invalid.code(), "llm");
    // Not billed: nothing to record.
    let limited = pr.core.run_ordering(pr.id, pr.number).unwrap_err();
    assert!(limited.to_string().contains("30 s"), "{limited}");

    let runs = pr.core.usage_runs(10, None).unwrap();
    let mut outputs: Vec<u64> = runs.iter().map(|r| r.output_tokens).collect();
    outputs.sort();
    assert_eq!(outputs, [40, 70]);
    assert!(runs.iter().all(|r| r.purpose == Purpose::Ordering
        && r.cache_write_5m_tokens == 5_000
        && r.cost > 0.0
        && r.revision == pr.head()));
    // Nothing was stored.
    assert_eq!(pr.ordering(), None);
}

#[test]
fn an_empty_answer_is_a_billed_failure_that_keeps_the_previous_ordering() {
    let pr = Pr::new();
    let first = pr.run();
    let empty = r#"{"layers":[{"narrative":"","node_ids":[],"title":"","transition":""}],"nodes":[],"summary":""}"#;
    pr.llm
        .fake
        .push_ordering_reply(FakeReply::text(empty, usage(25, 7_765, 0, 922)));

    let error = pr.core.run_ordering(pr.id, pr.number).unwrap_err();
    assert_eq!(error.code(), "llm");
    assert!(error.to_string().contains("empty answer"), "{error}");
    assert!(error.to_string().contains("still billed"), "{error}");
    // Billed, so recorded; the earlier ordering stays.
    let runs = pr.core.usage_runs(10, None).unwrap();
    assert!(runs.iter().any(|r| r.output_tokens == 922));
    assert_eq!(pr.ordering(), Some(first));
}

#[test]
fn without_a_key_nothing_can_run() {
    let pr = Pr::new();
    pr.core.set_llm_provider(None);
    for error in [
        pr.core.estimate_ordering(pr.id, pr.number).unwrap_err(),
        pr.core.run_ordering(pr.id, pr.number).unwrap_err(),
    ] {
        assert_eq!(error.code(), "llm_not_configured");
    }
    // Reading still works.
    assert_eq!(pr.ordering(), None);
    assert!(pr.llm.calls().is_empty());
}

#[test]
fn nothing_reaches_the_provider_unless_a_run_or_question_is_asked_for() {
    let mut pr = Pr::new();
    // Everything a reviewer does while reading.
    for direction in [
        ReadingDirection::DependenciesFirst,
        ReadingDirection::EntryPointsFirst,
    ] {
        pr.core.pr_structure(pr.id, pr.number, direction).unwrap();
    }
    pr.core.review_state(pr.id, pr.number).unwrap();
    pr.core.ordering_input(pr.id, pr.number).unwrap();
    assert_eq!(pr.ordering(), None);
    pr.core.sync_followed_pull_requests().unwrap();
    assert!(pr.llm.calls().is_empty());

    let ordering = pr.run();
    pr.core
        .set_explanation_dismissed(pr.id, pr.number, ordering.id, COMPUTE, true)
        .unwrap();
    pr.ordering();
    pr.reopen(FakeProvider::new());
    pr.ordering();
    pr.core
        .pr_structure(pr.id, pr.number, ReadingDirection::DependenciesFirst)
        .unwrap();
    assert!(pr.llm.calls().is_empty());
    assert!(pr.requests().is_empty());

    pr.core
        .ask_followup(pr.id, pr.number, &FollowUpTarget::Pr, "What's risky here?")
        .unwrap();
    assert_eq!(pr.llm.calls(), ["ask_followup"]);
}

// ─── Explanations ───────────────────────────────────────────────────────────

#[test]
fn dismissing_an_explanation_persists() {
    let mut pr = Pr::new();
    pr.llm.fake.push_ordering_reply(FakeReply::ordering_json(
        &scripted_ordering(&pr),
        usage(50, 4_000, 0, 600),
    ));
    let ordering = pr.run();
    assert!(!node(&ordering, SHIFT_CLASS).explanation_dismissed);

    pr.core
        .set_explanation_dismissed(pr.id, pr.number, ordering.id, SHIFT_CLASS, true)
        .unwrap();
    pr.reopen(FakeProvider::new());
    let reopened = pr.ordering().unwrap();
    let dismissed = node(&reopened, SHIFT_CLASS);
    assert!(dismissed.explanation_dismissed);
    // The explanation is kept (it can be brought back), and so is the flag.
    assert!(dismissed.explanation.is_some() && dismissed.look_closely.is_some());

    pr.core
        .set_explanation_dismissed(pr.id, pr.number, ordering.id, SHIFT_CLASS, false)
        .unwrap();
    assert!(!node(&pr.ordering().unwrap(), SHIFT_CLASS).explanation_dismissed);

    // An ordering that isn't there any more.
    let error = pr
        .core
        .set_explanation_dismissed(pr.id, pr.number, ordering.id + 100, SHIFT_CLASS, true)
        .unwrap_err();
    assert_eq!(error.code(), "ordering");
}

// ─── Stale orderings ────────────────────────────────────────────────────────

#[test]
fn after_a_rebase_the_ordering_is_stale_and_every_node_carries_over() {
    let pr = Pr::new();
    pr.llm.fake.push_ordering_reply(FakeReply::ordering_json(
        &scripted_ordering(&pr),
        usage(50, 4_000, 0, 600),
    ));
    let first = pr.run();
    let first_head = pr.head();

    // The base moves (lines above the PR's changes, and a new file); the PR is rebased.
    pr.s.fx.commit(
        "main",
        "base work",
        vec![
            write(
                "modules/payroll/presentation/api.py",
                format!("# The pay API.\n{API}"),
            ),
            write("modules/payroll/domain/rules.md", "# Rules\n"),
        ],
    );
    let head = pr.s.fx.rebase_pr(pr.number);
    pr.move_to_new_head(&head);

    let stale = pr.ordering().expect("the earlier ordering");
    assert!(stale.stale);
    assert_eq!(stale.id, first.id);
    assert_eq!(stale.generated_for.head_oid, first_head);
    assert_ne!(pr.head(), first_head);
    // Every change is the same: everything keeps its place, explanation and flag.
    assert_eq!(stale.changed_nodes, 0);
    assert_eq!(layer_nodes(&stale), layer_nodes(&first));
    assert_eq!(node(&stale, SHIFT_CLASS), node(&first, SHIFT_CLASS));
    // Nothing ran.
    assert_eq!(pr.llm.calls(), ["run_ordering"]);

    // Questions continue a conversation about the revision it was made for: regenerate first.
    let error = pr
        .core
        .ask_followup(pr.id, pr.number, &FollowUpTarget::Pr, "Still fine?")
        .unwrap_err();
    assert_eq!(error.code(), "ordering");
    assert!(error.to_string().contains(&first_head[..7]), "{error}");

    // Regenerating is manual; the new revision gets its own ordering.
    let second = pr.run();
    assert!(!second.stale && second.id != first.id);
    assert_eq!(second.generated_for.head_oid, pr.head());

    // Moving back to the first revision shows its ordering as current again.
    let revisions = pr.core.pull_request_revisions(pr.id, pr.number).unwrap();
    pr.core
        .move_to_revision(pr.id, pr.number, revisions[0].number)
        .unwrap();
    let back = pr.ordering().unwrap();
    assert!(!back.stale);
    assert_eq!(back.id, first.id);
    assert_eq!(pr.llm.calls(), ["run_ordering", "run_ordering"]);
}

#[test]
fn a_force_push_that_changes_one_node_sends_only_that_node_to_unplaced() {
    let pr = Pr::new();
    let mut reply = scripted_ordering(&pr);
    // The model placed everything this time, with an explanation on the pay computation.
    reply["layers"][1]["node_ids"] = json!([COMPUTE, ENDPOINT]);
    reply["nodes"][1] = json!({
        "node_id": COMPUTE,
        "explanation": "Adds half the rate per overtime hour.",
        "attention": "normal"
    });
    pr.llm
        .fake
        .push_ordering_reply(FakeReply::ordering_json(&reply, usage(50, 4_000, 0, 600)));
    let first = pr.run();
    assert_eq!(layer_titles(&first), ["Foundations", "Pay", "Noise"]);

    // The author changes the pay computation only.
    let amended = pr.s.fx.amend_pr(
        pr.number,
        vec![write(
            "modules/payroll/application/compute_pay.py",
            COMPUTE_PAY.replace(
                "    return hours * rate\n",
                "    return hours * rate + shift.overtime_hours() * rate\n",
            ),
        )],
    );
    pr.move_to_new_head(&amended);

    let stale = pr.ordering().unwrap();
    assert!(stale.stale);
    assert_eq!(stale.changed_nodes, 1);
    assert_eq!(
        layer_titles(&stale),
        ["Foundations", "Pay", UNPLACED_TITLE, "Noise"]
    );
    // The rest keeps its place and notes.
    assert_eq!(layer_nodes(&stale)[0], layer_nodes(&first)[0]);
    assert_eq!(layer_nodes(&stale)[1].1, [ENDPOINT]);
    assert_eq!(node(&stale, SHIFT_CLASS), node(&first, SHIFT_CLASS));
    // The changed node waits in Unplaced, without its old explanation.
    let unplaced = &stale.layers[2];
    assert_eq!(unplaced.kind, OrderingLayerKind::Unplaced);
    assert_eq!(layer_nodes(&stale)[2].1, [COMPUTE]);
    assert!(unplaced.nodes[0].changed);
    assert_eq!(unplaced.nodes[0].explanation, None);
    assert!(unplaced.narrative.contains("Regenerate"));
    // Every node of the revision is somewhere, once.
    let all: Vec<&str> = stale
        .layers
        .iter()
        .flat_map(|l| l.nodes.iter().map(|n| n.node_id.as_str()))
        .collect();
    let unique: BTreeSet<&str> = all.iter().copied().collect();
    assert_eq!(all.len(), unique.len());
    let structure = pr
        .core
        .pr_structure(pr.id, pr.number, ReadingDirection::DependenciesFirst)
        .unwrap();
    let expected: BTreeSet<&str> = structure.structure.nodes().map(|n| n.id.as_str()).collect();
    assert_eq!(unique, expected);
}

// ─── Follow-up questions ────────────────────────────────────────────────────

#[test]
fn a_follow_up_continues_the_cached_conversation_and_records_usage() {
    let pr = Pr::new();
    pr.llm.fake.push_ordering_reply(FakeReply::ordering_json(
        &scripted_ordering(&pr),
        usage(50, 4_000, 0, 600),
    ));
    let ordering = pr.run();

    let target = FollowUpTarget::Node {
        id: COMPUTE.to_string(),
    };
    let estimate = pr
        .core
        .estimate_followup(pr.id, pr.number, &target, "Why half the rate?")
        .unwrap();
    assert!(estimate.cache_warm);
    assert!(estimate.prefix_tokens > 0 && estimate.cost > 0.0);

    pr.llm.fake.push_followup_reply(FakeReply::text(
        "Because overtime pays **time and a half**.",
        usage(30, 0, 4_000, 120),
    ));
    let answer = pr
        .core
        .ask_followup(pr.id, pr.number, &target, "  Why half the rate?  ")
        .unwrap();
    assert_eq!(answer.answer, "Because overtime pays **time and a half**.");
    assert_eq!(answer.question, "Why half the rate?");
    assert_eq!(answer.target, target);
    assert_eq!(answer.call.cache_read_tokens, 4_000);

    // The follow-up starts exactly like the ordering request: same system prompt and the same
    // cached PR context, then the model's ordering reply, then the question.
    let requests = pr.requests();
    assert_eq!(requests.len(), 2);
    let (run, followup) = (&requests[0], &requests[1]);
    assert_eq!(followup["model"], run["model"]);
    assert_eq!(followup["system"], run["system"]);
    assert_eq!(followup["messages"][0], run["messages"][0]);
    assert_eq!(followup["messages"][1]["role"], "assistant");
    assert_eq!(
        followup["messages"][1]["content"][0]["text"],
        scripted_ordering(&pr).to_string()
    );
    let question = followup["messages"][2]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(question.contains(COMPUTE) && question.contains("Why half the rate?"));

    // Recorded as a follow-up, and stored with the ordering, attached to the node.
    let runs = pr.core.usage_runs(10, None).unwrap();
    assert_eq!(runs.len(), 2);
    let recorded = runs
        .iter()
        .find(|r| r.purpose == Purpose::FollowUp)
        .unwrap();
    assert_eq!(
        (recorded.cache_read_tokens, recorded.output_tokens),
        (4_000, 120)
    );
    assert_eq!(recorded.revision, pr.head());
    let total = pr.core.pr_llm_cost("acme/widgets", pr.number).unwrap();
    assert_eq!(total.totals.runs, 2);

    let after = pr.ordering().unwrap();
    assert_eq!(after.id, ordering.id);
    assert_eq!(after.followups, std::slice::from_ref(&answer));

    // A layer and the whole PR can be asked about too; answers can be removed.
    pr.core
        .ask_followup(
            pr.id,
            pr.number,
            &FollowUpTarget::Layer {
                title: "Pay".into(),
            },
            "What else uses this?",
        )
        .unwrap();
    pr.core
        .delete_followup(pr.id, pr.number, ordering.id, answer.id)
        .unwrap();
    let after = pr.ordering().unwrap();
    assert_eq!(after.followups.len(), 1);
    assert_eq!(
        after.followups[0].target,
        FollowUpTarget::Layer {
            title: "Pay".into()
        }
    );
    // Removing an answer doesn't refund it.
    assert_eq!(pr.core.usage_runs(10, None).unwrap().len(), 3);

    // No empty questions.
    let error = pr
        .core
        .ask_followup(pr.id, pr.number, &FollowUpTarget::Pr, "  ")
        .unwrap_err();
    assert_eq!(error.code(), "ordering");
}

#[test]
fn an_expired_cache_makes_the_follow_up_estimate_higher() {
    // A run long ago: its cached conversation has expired.
    let mut pr = Pr::with(FakeProvider::new().with_now(1_000_000_000));
    pr.run();
    let target = FollowUpTarget::Pr;
    let expired = pr
        .core
        .estimate_followup(pr.id, pr.number, &target, "Summarise the risk.")
        .unwrap();
    assert!(!expired.cache_warm);

    // Regenerated just now: warm.
    pr.reopen(FakeProvider::new());
    pr.run();
    let warm = pr
        .core
        .estimate_followup(pr.id, pr.number, &target, "Summarise the risk.")
        .unwrap();
    assert!(warm.cache_warm);
    // The prefix is written again ($5/M on Opus) instead of read ($0.20/M).
    assert_eq!(expired.prefix_tokens, warm.prefix_tokens);
    let difference = expired.prefix_tokens as f64 * (5.0 - 0.2) / 1_000_000.0;
    assert!(
        (expired.cost - warm.cost - difference).abs() < 1e-9,
        "expired {} vs warm {}",
        expired.cost,
        warm.cost
    );
}
