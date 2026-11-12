mod common;

use common::sample_input;
use reviewer_llm::{
    Attention, FakeProvider, FakeReply, FollowUpScope, LlmError, LlmProvider, Model, PricingTable,
    Purpose, RunOptions, UNPLACED_TITLE, Usage, UsageContext, ordering_schema,
};
use serde_json::{Value, json};

fn usage() -> Usage {
    Usage {
        input_tokens: 100,
        cache_write_5m_tokens: 5000,
        output_tokens: 900,
        ..Usage::default()
    }
}

fn ids(run: &reviewer_llm::OrderingRun, layer: usize) -> Vec<&str> {
    run.ordering.layers[layer]
        .nodes
        .iter()
        .map(|n| n.node_id.as_str())
        .collect()
}

#[test]
fn default_fake_ordering_places_every_node_once_and_never_sends_noise() {
    let fake = FakeProvider::new();
    let input = sample_input();
    let run = fake.run_ordering(&input, &RunOptions::default()).unwrap();
    let all: Vec<&str> = run
        .ordering
        .layers
        .iter()
        .flat_map(|l| l.nodes.iter().map(|n| n.node_id.as_str()))
        .collect();
    assert_eq!(all.len(), 4);
    assert!(!all.contains(&"n_lock"));
    assert!(run.report.unplaced_ids.is_empty());
    // Noise content is not in any request.
    let req = serde_json::to_string(&fake.requests()).unwrap();
    assert!(!req.contains("LOCKFILE-SECRET-CONTENT"));
    assert!(!req.contains("poetry.lock"));
    assert!(req.contains("n_api"));
}

#[test]
fn request_uses_structured_output_schema_and_cached_prefix() {
    let fake = FakeProvider::new();
    fake.run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let req = &fake.requests()[0];
    assert_eq!(req["model"], "claude-opus-5-5");
    assert_eq!(req["output_config"]["format"]["type"], "json_schema");
    assert_eq!(req["output_config"]["format"]["schema"], ordering_schema());
    assert_eq!(req["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(
        req["messages"][0]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    // Adaptive thinking (the only kind these models take) with its summary returned; no
    // sampling params (they 400 on these models).
    assert_eq!(
        req["thinking"],
        serde_json::json!({"type": "adaptive", "display": "summarized"})
    );
    assert!(req.get("temperature").is_none());
}

#[test]
fn schema_declares_every_object_closed() {
    fn walk(v: &Value) {
        if let Some(o) = v.as_object() {
            if o.get("type") == Some(&json!("object")) {
                assert_eq!(o.get("additionalProperties"), Some(&json!(false)), "{v}");
            }
            o.values().for_each(walk);
        } else if let Some(a) = v.as_array() {
            a.iter().for_each(walk);
        }
    }
    walk(&ordering_schema());
}

#[test]
fn unknown_ids_are_rejected_duplicates_dropped_and_missing_go_to_unplaced() {
    let fake = FakeProvider::new();
    fake.push_ordering_reply(FakeReply::ordering_json(
        &json!({
            "summary": "S",
            "layers": [
                {"title": "Data", "narrative": "n1", "node_ids": ["n_model", "ghost", "n_model"], "transition": "to api"},
                {"title": "Ghost only", "narrative": "n2", "node_ids": ["phantom"], "transition": "x"},
                {"title": "Surface", "narrative": "n3", "node_ids": ["n_api", "n_model", "n_lock"], "transition": "bye"}
            ],
            "nodes": [
                {"node_id": "n_api", "explanation": "Why this works", "attention": "look_closely", "attention_reason": "Swallows errors"},
                {"node_id": "n_model", "attention": "normal"},
                {"node_id": "ghost", "explanation": "x", "attention": "normal"}
            ]
        }),
        usage(),
    ));
    let run = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let r = &run.report;
    assert_eq!(r.unknown_ids, vec!["ghost", "phantom", "n_lock"]);
    assert_eq!(r.duplicate_ids, vec!["n_model"]);
    assert_eq!(r.dropped_empty_layers, 1);
    assert_eq!(r.unplaced_ids, vec!["n_test", "n_util"]);

    let layers = &run.ordering.layers;
    assert_eq!(layers.len(), 3);
    assert_eq!(ids(&run, 0), vec!["n_model"]);
    assert_eq!(layers[0].transition.as_deref(), Some("to api"));
    assert_eq!(ids(&run, 1), vec!["n_api"]);
    assert_eq!(layers[1].transition, None, "last real layer leads nowhere");
    let api = &layers[1].nodes[0];
    assert_eq!(api.explanation.as_deref(), Some("Why this works"));
    assert_eq!(
        api.attention,
        Attention::LookClosely("Swallows errors".into())
    );
    assert_eq!(layers[0].nodes[0].attention, Attention::Normal);

    let unplaced = &layers[2];
    assert!(unplaced.unplaced);
    assert_eq!(unplaced.title, UNPLACED_TITLE);
    assert_eq!(
        unplaced
            .nodes
            .iter()
            .map(|n| n.node_id.as_str())
            .collect::<Vec<_>>(),
        vec!["n_test", "n_util"]
    );
}

#[test]
fn flag_without_reason_gets_a_default_and_blank_explanation_is_none() {
    let fake = FakeProvider::new();
    fake.push_ordering_reply(FakeReply::ordering_json(
        &json!({
            "summary": "S",
            "layers": [{"title": "All", "narrative": "n", "node_ids": ["n_model", "n_api", "n_test", "n_util"], "transition": ""}],
            "nodes": [
                {"node_id": "n_model", "explanation": "  ", "attention": "look_closely"}
            ]
        }),
        usage(),
    ));
    let run = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let n = &run.ordering.layers[0].nodes[0];
    assert_eq!(n.explanation, None);
    assert!(matches!(&n.attention, Attention::LookClosely(r) if !r.is_empty()));
}

#[test]
fn malformed_output_is_invalid_and_still_reports_billed_usage() {
    let fake = FakeProvider::new();
    fake.push_ordering_reply(FakeReply::text("not json at all", usage()));
    let err = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert!(matches!(err, LlmError::InvalidOutput { .. }));
    assert_eq!(err.billed_usage(), Some(&usage()));

    // Schema violation: missing required `summary`, unknown field.
    fake.push_ordering_reply(FakeReply::text(r#"{"layers": [], "nodes": []}"#, usage()));
    assert!(matches!(
        fake.run_ordering(&sample_input(), &RunOptions::default()),
        Err(LlmError::InvalidOutput { .. })
    ));
    fake.push_ordering_reply(FakeReply::text(
        r#"{"summary": "s", "layers": [], "nodes": [], "extra": 1}"#,
        usage(),
    ));
    assert!(matches!(
        fake.run_ordering(&sample_input(), &RunOptions::default()),
        Err(LlmError::InvalidOutput { .. })
    ));
}

#[test]
fn scripted_errors_surface() {
    let fake = FakeProvider::new();
    fake.push_ordering_reply(FakeReply::Error(LlmError::RateLimited {
        retry_after_secs: Some(7),
    }));
    let err = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert_eq!(err.retry_after_secs(), Some(7));
}

#[test]
fn all_noise_input_is_rejected_without_a_request() {
    let fake = FakeProvider::new();
    let mut input = sample_input();
    input.nodes.retain(|n| n.id == "n_lock");
    assert!(matches!(
        fake.run_ordering(&input, &RunOptions::default()),
        Err(LlmError::InvalidInput(_))
    ));
    assert!(fake.requests().is_empty());
}

fn prefix_bytes(req: &Value) -> Vec<u8> {
    // Everything the cache keys on before the volatile tail: model, system, and the first user
    // turn's cached context block.
    serde_json::to_vec(&json!([
        req["model"],
        req["system"],
        req["messages"][0]["content"][0]
    ]))
    .unwrap()
}

#[test]
fn followups_reuse_exactly_the_same_prefix_bytes() {
    let fake = FakeProvider::new();
    let input = sample_input();
    let run = fake.run_ordering(&input, &RunOptions::default()).unwrap();
    fake.ask_followup(
        &run.session,
        &FollowUpScope::Node { id: "n_api".into() },
        "Why was this changed?",
        None,
    )
    .unwrap();
    fake.ask_followup(
        &run.session,
        &FollowUpScope::Pr,
        "Is this safe to merge?",
        None,
    )
    .unwrap();
    fake.ask_followup(
        &run.session,
        &FollowUpScope::Layer {
            title: "Data".into(),
        },
        "What does this layer do?",
        None,
    )
    .unwrap();
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 4);
    let base = prefix_bytes(&reqs[0]);
    for r in &reqs[1..] {
        assert_eq!(prefix_bytes(r), base);
        // The whole first user turn (context + instruction) is identical too.
        assert_eq!(r["messages"][0], reqs[0]["messages"][0]);
        // Continuation: assistant replays the ordering, then the new question.
        assert_eq!(r["messages"][1]["role"], "assistant");
        assert_eq!(
            r["messages"][1]["content"][0]["text"],
            json!(run.session.assistant_text)
        );
        assert_eq!(r["messages"][2]["role"], "user");
        // Follow-ups are free text: no structured-output format.
        assert!(r.get("output_config").is_none());
    }
    let q = reqs[1]["messages"][2]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(q.contains("n_api") && q.contains("Why was this changed?"));
}

#[test]
fn identical_input_renders_identical_prefix_across_runs() {
    let a = FakeProvider::new();
    let b = FakeProvider::new();
    a.run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    b.run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    assert_eq!(
        prefix_bytes(&a.requests()[0]),
        prefix_bytes(&b.requests()[0])
    );
}

#[test]
fn followup_usage_cost_and_record() {
    let fake = FakeProvider::new();
    let run = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    fake.push_followup_reply(FakeReply::text(
        "Because X.",
        Usage {
            input_tokens: 300,
            cache_read_tokens: 20_000,
            output_tokens: 400,
            ..Usage::default()
        },
    ));
    let ans = fake
        .ask_followup(&run.session, &FollowUpScope::Pr, "why?", None)
        .unwrap();
    assert_eq!(ans.text, "Because X.");
    assert_eq!(ans.meta.usage.cache_read_tokens, 20_000);
    let expect = 300.0 * 4.0 / 1e6 + 20_000.0 * 0.2 / 1e6 + 400.0 * 20.0 / 1e6;
    assert!((ans.meta.cost.total - expect).abs() < 1e-12);

    let ctx = UsageContext {
        pr: "acme/widgets#1".into(),
        revision: "abc123".into(),
    };
    let rec = ans.meta.usage_record(Purpose::FollowUp, &ctx);
    assert_eq!(rec.purpose, Purpose::FollowUp);
    assert_eq!(rec.model, "claude-opus-5-5");
    assert_eq!(rec.pricing_date, "2026-11-11");
    let rec = run.meta.usage_record(Purpose::Ordering, &ctx);
    assert_eq!(rec.usage.cache_write_5m_tokens, 5000);
}

#[test]
fn pricing_override_applies_to_later_runs_only() {
    let input = sample_input();
    let default_fake = FakeProvider::new();
    let before = default_fake
        .run_ordering(&input, &RunOptions::default())
        .unwrap();

    let mut table = PricingTable::bundled();
    table.as_of = "2027-03-01".into();
    table
        .models
        .get_mut("claude-opus-5-5")
        .unwrap()
        .rates
        .output = 40.0;
    let edited = FakeProvider::new().with_pricing(table);
    let after = edited.run_ordering(&input, &RunOptions::default()).unwrap();

    assert_eq!(before.meta.cost.pricing_as_of, "2026-11-11");
    assert_eq!(after.meta.cost.pricing_as_of, "2027-03-01");
    assert!((after.meta.cost.output - 2.0 * before.meta.cost.output).abs() < 1e-12);
}

#[test]
fn cost_for_each_model_uses_its_own_rates() {
    let input = sample_input();
    let mut totals = vec![];
    for model in Model::ALL {
        let fake = FakeProvider::new();
        let opts = RunOptions {
            model,
            ..RunOptions::default()
        };
        let run = fake.run_ordering(&input, &opts).unwrap();
        assert_eq!(fake.requests()[0]["model"], model.id());
        assert_eq!(run.meta.model, model.id());
        totals.push(run.meta.cost.total);
    }
    // Default fake usage: 100 in, 5000 5m-write, 800 out.
    let opus = (100.0 * 4.0 + 5000.0 * 5.0 + 800.0 * 20.0) / 1e6;
    let sonnet = (100.0 * 2.0 + 5000.0 * 2.5 + 800.0 * 10.0) / 1e6;
    let haiku = (100.0 * 0.10 + 5000.0 * 0.125 + 800.0 * 0.50) / 1e6;
    for (got, want) in totals.iter().zip([opus, sonnet, haiku]) {
        assert!((got - want).abs() < 1e-12, "{got} vs {want}");
    }
}

#[test]
fn estimates_cover_cold_and_warm_followups() {
    let fake = FakeProvider::new().with_now(1_000_000);
    let input = sample_input();
    let est = fake
        .estimate_ordering(&input, &RunOptions::default())
        .unwrap();
    assert!(est.input_tokens > 0 && est.cost.total > 0.0);
    assert!(est.cost.cache_write_5m > 0.0 && est.cost.input == 0.0);

    let run = fake.run_ordering(&input, &RunOptions::default()).unwrap();
    let warm = fake
        .estimate_followup(&run.session, &FollowUpScope::Pr, "q", 1_000_100)
        .unwrap();
    let cold = fake
        .estimate_followup(&run.session, &FollowUpScope::Pr, "q", 1_000_000 + 301)
        .unwrap();
    assert!(warm.cache_warm && !cold.cache_warm);
    assert!(warm.cost.cache_read > 0.0 && warm.cost.cache_write_5m == 0.0);
    assert!(cold.cost.cache_write_5m > 0.0 && cold.cost.cache_read == 0.0);
    assert!(
        cold.cost.total > warm.cost.total,
        "expired cache costs more"
    );
}

#[test]
fn session_roundtrips_through_serde() {
    let fake = FakeProvider::new();
    let run = fake
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let s = serde_json::to_string(&run.session).unwrap();
    let back: reviewer_llm::OrderingSession = serde_json::from_str(&s).unwrap();
    assert_eq!(back, run.session);
}
