//! LLM settings, the pricing override and the cost ledger, through the core service API with a
//! `FakeProvider` (no network).

mod support;

use std::sync::Arc;

use reviewer_core::{Core, CoreConfig, LlmKeyRecord, LlmSettings};
use reviewer_llm::{
    CacheTtl, FakeProvider, LlmProvider, Model, PricingTable, Purpose, Usage, UsageContext,
    UsageRecord,
};
use support::Sandbox;

const DAY: i64 = 86_400;
// Midnight UTC of the day of 2027-01-15.
const D0: i64 = 1_800_000_000 - 1_800_000_000 % DAY;

fn record(
    pricing: &PricingTable,
    model: Model,
    purpose: Purpose,
    revision: &str,
    at: i64,
    usage: Usage,
) -> UsageRecord {
    let ctx = UsageContext {
        pr: "x".into(),
        revision: revision.into(),
    };
    UsageRecord::new(pricing, model.id(), purpose, &ctx, 1500, usage, None, at).unwrap()
}

fn usage(input: u64, read: u64, write_5m: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        cache_read_tokens: read,
        cache_write_5m_tokens: write_5m,
        output_tokens: output,
        ..Usage::default()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn settings_default_and_round_trip() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let defaults = core.llm_settings().unwrap();
    assert_eq!(defaults.model, Model::Opus55);
    assert_eq!(defaults.cache_ttl, CacheTtl::FiveMinutes);

    core.set_llm_settings(LlmSettings {
        model: Model::Haiku55,
        cache_ttl: CacheTtl::OneHour,
    })
    .unwrap();
    drop(core);
    let core = sandbox.open_core();
    let saved = core.llm_settings().unwrap();
    assert_eq!(saved.model, Model::Haiku55);
    assert_eq!(saved.cache_ttl, CacheTtl::OneHour);
}

#[test]
fn whether_a_key_is_saved_is_remembered_without_the_key() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    // Nothing recorded yet: the app looks once (without reading the key) and records it.
    assert_eq!(core.llm_key_record().unwrap(), None);

    // Saved: only the last four characters stay, whatever is passed.
    core.record_llm_key(&LlmKeyRecord {
        set: true,
        last4: Some("sk-ant-api03-secretWXYZ".into()),
    })
    .unwrap();
    let saved = LlmKeyRecord {
        set: true,
        last4: Some("WXYZ".into()),
    };
    assert_eq!(core.llm_key_record().unwrap(), Some(saved.clone()));
    // It survives a restart.
    assert_eq!(sandbox.open_core().llm_key_record().unwrap(), Some(saved));

    // Removed: no characters are kept.
    core.record_llm_key(&LlmKeyRecord {
        set: false,
        last4: Some("WXYZ".into()),
    })
    .unwrap();
    assert_eq!(
        core.llm_key_record().unwrap(),
        Some(LlmKeyRecord {
            set: false,
            last4: None
        })
    );
}

#[test]
fn provider_is_optional_and_swappable() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    assert!(core.llm_provider().is_none());
    core.set_llm_provider(Some(Arc::new(FakeProvider::new())));
    assert!(core.llm_provider().is_some());
    core.set_llm_provider(None);
    assert!(core.llm_provider().is_none());

    let config = CoreConfig::new(sandbox.data_dir())
        .tools(sandbox.tools())
        .github(Arc::new(sandbox.github.clone()))
        .llm(Arc::new(FakeProvider::new()));
    assert!(Core::open(config).unwrap().llm_provider().is_some());
}

#[test]
fn pricing_override_and_reset() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let view = core.pricing().unwrap();
    assert!(!view.overridden);
    assert_eq!(view.table, PricingTable::bundled());

    let mut edited = PricingTable::bundled();
    edited.as_of = "2027-02-01".into();
    edited
        .models
        .get_mut("claude-opus-5-5")
        .unwrap()
        .rates
        .input = 9.0;
    core.set_pricing(edited.clone()).unwrap();
    let view = core.pricing().unwrap();
    assert!(view.overridden);
    assert_eq!(view.table, edited);

    // Survives a restart.
    drop(core);
    let core = sandbox.open_core();
    assert_eq!(core.pricing_table().unwrap(), edited);

    let view = core.reset_pricing().unwrap();
    assert!(!view.overridden);
    assert_eq!(view.table, PricingTable::bundled());
}

#[test]
fn invalid_pricing_is_refused() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let mut negative = PricingTable::bundled();
    negative
        .models
        .get_mut("claude-opus-5-5")
        .unwrap()
        .rates
        .output = -1.0;
    assert!(core.set_pricing(negative).is_err());
    let mut missing = PricingTable::bundled();
    missing.models.remove("claude-haiku-5-5");
    assert!(core.set_pricing(missing).is_err());
    assert!(!core.pricing().unwrap().overridden);
}

#[test]
fn ledger_aggregates_by_day_pr_repository_and_purpose() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let p = PricingTable::bundled();

    // Opus: $4/M input, $20/M output, $0.20/M cache read. Sonnet: $2/M input, $2.50/M 5m write.
    let a = record(
        &p,
        Model::Opus55,
        Purpose::Ordering,
        "h1",
        D0 + 100,
        usage(1_000_000, 0, 0, 0),
    );
    let b = record(
        &p,
        Model::Opus55,
        Purpose::FollowUp,
        "h1",
        D0 + 200,
        usage(0, 1_000_000, 0, 100_000),
    );
    let c = record(
        &p,
        Model::Sonnet55,
        Purpose::Ordering,
        "h2",
        D0 + DAY + 5,
        usage(1_000_000, 0, 1_000_000, 0),
    );
    let d = record(
        &p,
        Model::Opus55,
        Purpose::Ordering,
        "h3",
        D0 + 2 * DAY,
        usage(500_000, 0, 0, 0),
    );
    core.record_usage("acme/widgets", 1, &a).unwrap();
    core.record_usage("acme/widgets", 1, &b).unwrap();
    core.record_usage("acme/widgets", 2, &c).unwrap();
    core.record_usage("acme/gadgets", 9, &d).unwrap();

    let pr1 = core.pr_llm_cost("acme/widgets", 1).unwrap().totals;
    assert_eq!(pr1.runs, 2);
    assert!(close(pr1.cost, 4.0 + 0.2 + 2.0));
    assert_eq!(pr1.input_tokens, 1_000_000);
    assert_eq!(pr1.cache_read_tokens, 1_000_000);
    assert_eq!(pr1.output_tokens, 100_000);
    assert_eq!(core.pr_llm_cost("acme/widgets", 77).unwrap().totals.runs, 0);

    let all = core.usage_report(D0, D0 + 3 * DAY, 0).unwrap();
    assert_eq!(all.totals.runs, 4);
    assert!(close(all.totals.cost, 4.0 + 2.2 + (2.0 + 2.5) + 2.0));

    let days: Vec<_> = all
        .by_day
        .iter()
        .map(|g| (g.key.clone(), g.totals.runs))
        .collect();
    assert_eq!(days.len(), 3);
    assert_eq!(days[0].1, 2);
    assert_eq!(days[1].1, 1);
    assert!(days[0].0 < days[1].0 && days[1].0 < days[2].0);

    let prs: Vec<_> = all.by_pr.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(prs, ["acme/widgets#1", "acme/widgets#2", "acme/gadgets#9"]);

    assert_eq!(all.by_repository.len(), 2);
    assert_eq!(all.by_repository[0].key, "acme/widgets");
    assert_eq!(all.by_repository[0].totals.runs, 3);
    assert_eq!(all.by_repository[0].totals.cache_write_tokens, 1_000_000);

    let purposes: Vec<_> = all
        .by_purpose
        .iter()
        .map(|g| (g.key.as_str(), g.totals.runs))
        .collect();
    assert_eq!(purposes, [("ordering", 3), ("follow_up", 1)]);

    // A narrower range is [from, to).
    let day1 = core.usage_report(D0 + DAY, D0 + 2 * DAY, 0).unwrap();
    assert_eq!(day1.totals.runs, 1);
    assert_eq!(day1.by_repository[0].key, "acme/widgets");

    // Days follow the viewer's offset: +120 minutes moves 23:00 UTC into the next day.
    let late = record(
        &p,
        Model::Opus55,
        Purpose::Ordering,
        "h4",
        D0 + 23 * 3600,
        usage(1, 0, 0, 0),
    );
    core.record_usage("acme/late", 1, &late).unwrap();
    let utc = core
        .usage_report(D0 + 23 * 3600, D0 + 24 * 3600, 0)
        .unwrap();
    let plus2 = core
        .usage_report(D0 + 23 * 3600, D0 + 24 * 3600, 120)
        .unwrap();
    assert_ne!(utc.by_day[0].key, plus2.by_day[0].key);
}

#[test]
fn runs_list_newest_first_with_what_each_run_was_for() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let p = PricingTable::bundled();
    let first = record(
        &p,
        Model::Opus55,
        Purpose::Ordering,
        "oid-1",
        D0,
        usage(10, 0, 0, 5),
    );
    let second = record(
        &p,
        Model::Haiku55,
        Purpose::FollowUp,
        "oid-2",
        D0 + 60,
        usage(20, 0, 0, 5),
    );
    core.record_usage("acme/widgets", 3, &first).unwrap();
    core.record_usage("acme/gadgets", 4, &second).unwrap();

    let runs = core.usage_runs(10, None).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].purpose, Purpose::FollowUp);
    assert_eq!(runs[0].repository, "acme/gadgets");
    assert_eq!(runs[0].number, 4);
    assert_eq!(runs[0].revision, "oid-2");
    assert_eq!(runs[0].model, "claude-haiku-5-5");
    assert_eq!(runs[0].duration_ms, 1500);
    assert_eq!(runs[1].revision, "oid-1");
    assert_eq!(core.usage_runs(1, None).unwrap().len(), 1);
    assert_eq!(
        core.usage_runs(10, Some(("acme/widgets", 3)))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_cost_stays_fixed_after_the_pricing_changes() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let fake = FakeProvider::new();
    let before = record(
        fake.pricing(),
        Model::Opus55,
        Purpose::Ordering,
        "h1",
        D0,
        usage(1_000_000, 0, 0, 0),
    );
    assert!(close(before.cost.total, 4.0));
    core.record_usage("acme/widgets", 1, &before).unwrap();

    // The user doubles Opus input and re-dates the table.
    let mut edited = core.pricing_table().unwrap();
    edited.as_of = "2027-03-01".into();
    edited
        .models
        .get_mut("claude-opus-5-5")
        .unwrap()
        .rates
        .input = 8.0;
    core.set_pricing(edited).unwrap();

    // The old row is unchanged ...
    let runs = core.usage_runs(10, None).unwrap();
    assert!(close(runs[0].cost, 4.0));
    assert_eq!(runs[0].pricing_date, "2026-11-11");

    // ... and a later run, priced by a provider built from the new table, uses the new prices.
    let later_provider = FakeProvider::new().with_pricing(core.pricing_table().unwrap());
    let after = record(
        later_provider.pricing(),
        Model::Opus55,
        Purpose::Ordering,
        "h1",
        D0 + 10,
        usage(1_000_000, 0, 0, 0),
    );
    core.record_usage("acme/widgets", 1, &after).unwrap();
    let runs = core.usage_runs(10, None).unwrap();
    assert!(close(runs[0].cost, 8.0));
    assert_eq!(runs[0].pricing_date, "2027-03-01");
    assert!(close(runs[1].cost, 4.0));
    assert!(close(
        core.pr_llm_cost("acme/widgets", 1).unwrap().totals.cost,
        12.0
    ));
}
