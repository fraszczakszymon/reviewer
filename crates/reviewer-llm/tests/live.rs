//! Opt-in live check against the real API:
//! `ANTHROPIC_API_KEY=... cargo test -p reviewer-llm --test live -- --ignored --nocapture`
//! Spends a few cents on Haiku 5.5.

mod common;

use common::sample_input;
use reviewer_llm::{AnthropicProvider, FollowUpScope, LlmProvider, Model, RunOptions};

#[test]
#[ignore = "calls the live Anthropic API; needs ANTHROPIC_API_KEY"]
fn live_ordering_then_cached_followup() {
    let key = std::env::var("ANTHROPIC_API_KEY").expect("set ANTHROPIC_API_KEY");
    let p = AnthropicProvider::new(key).unwrap();
    let opts = RunOptions {
        model: Model::Haiku55,
        ..RunOptions::default()
    };
    let input = sample_input();
    let est = p.estimate_ordering(&input, &opts).unwrap();
    println!("estimate: {est:?}");
    assert!(est.input_tokens > 0);

    let run = p.run_ordering(&input, &opts).unwrap();
    println!("run: {:?}", run.ordering);
    println!("usage/cost: {:?} {:?}", run.meta.usage, run.meta.cost);
    assert!(!run.ordering.layers.is_empty());

    // The prefix is probably below the cache minimum for a tiny PR, so only report the reads.
    let ans = p
        .ask_followup(
            &run.session,
            &FollowUpScope::Pr,
            "Summarize the risk in one sentence.",
            None,
        )
        .unwrap();
    println!("answer: {}\nusage: {:?}", ans.text, ans.meta.usage);
    assert!(!ans.text.is_empty());
}
