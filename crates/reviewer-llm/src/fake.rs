use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::client::MessageResponse;
use crate::error::LlmError;
use crate::input::OrderingInput;
use crate::pricing::{PricingTable, Usage};
use crate::prompt::{
    FollowUpScope, OrderingSession, RunOptions, build_followup_request, count_tokens_body,
    ordering_request_from_context, render_context,
};
use crate::provider::{
    FollowUpAnswer, FollowUpEstimate, LlmProvider, OrderingEstimate, OrderingRun, finish_followup,
    finish_ordering, followup_estimate_from_tokens, ordering_estimate_from_tokens,
};

/// A scripted reply for the next call of the matching kind.
#[derive(Debug)]
pub enum FakeReply {
    /// Raw model text (ordering JSON, or a follow-up answer) with the usage to report. The text
    /// goes through the same validation as a real response.
    Text { text: String, usage: Usage },
    /// Fail the call, e.g. `LlmError::RateLimited { .. }`.
    Error(LlmError),
}

impl FakeReply {
    pub fn text(text: impl Into<String>, usage: Usage) -> FakeReply {
        FakeReply::Text {
            text: text.into(),
            usage,
        }
    }

    /// Ordering reply built from a JSON value shaped like the schema.
    pub fn ordering_json(value: &Value, usage: Usage) -> FakeReply {
        FakeReply::text(value.to_string(), usage)
    }
}

/// Fake [`LlmProvider`] for behaviour tests in other crates. It builds the same requests as the
/// real provider (recorded, see [`FakeProvider::requests`]) and runs the same validation, session
/// and cost code on canned replies. With nothing scripted, an ordering run returns one layer per
/// engine layer with nodes in input order, and a follow-up returns a fixed answer.
#[derive(Debug)]
pub struct FakeProvider {
    pricing: PricingTable,
    now: i64,
    ordering_replies: Mutex<VecDeque<FakeReply>>,
    followup_replies: Mutex<VecDeque<FakeReply>>,
    requests: Mutex<Vec<Value>>,
}

impl Default for FakeProvider {
    fn default() -> Self {
        FakeProvider::new()
    }
}

impl FakeProvider {
    pub fn new() -> FakeProvider {
        FakeProvider {
            pricing: PricingTable::bundled(),
            now: 1_800_000_000,
            ordering_replies: Mutex::new(VecDeque::new()),
            followup_replies: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn with_pricing(mut self, pricing: PricingTable) -> Self {
        self.pricing = pricing;
        self
    }

    /// The fake's clock (unix seconds), used for `created_unix` and the cache-warm deadline.
    pub fn with_now(mut self, now_unix: i64) -> Self {
        self.now = now_unix;
        self
    }

    pub fn push_ordering_reply(&self, reply: FakeReply) {
        lock(&self.ordering_replies).push_back(reply);
    }

    pub fn push_followup_reply(&self, reply: FakeReply) {
        lock(&self.followup_replies).push_back(reply);
    }

    /// Every Messages request body "sent", in order (ordering and follow-up).
    pub fn requests(&self) -> Vec<Value> {
        lock(&self.requests).clone()
    }

    fn record(&self, body: Value) {
        lock(&self.requests).push(body);
    }

    fn default_ordering(input: &OrderingInput) -> String {
        let nodes = input.sendable_nodes();
        let mut layers = Vec::new();
        for l in &input.layers {
            let ids: Vec<&str> = nodes
                .iter()
                .filter(|n| n.layer == l.name)
                .map(|n| n.id.as_str())
                .collect();
            if ids.is_empty() {
                continue;
            }
            layers.push(json!({
                "title": l.name,
                "narrative": format!("Fake narrative for {}.", l.name),
                "node_ids": ids,
                "transition": format!("Fake transition after {}.", l.name),
            }));
        }
        json!({"summary": "Fake summary.", "layers": layers, "nodes": []}).to_string()
    }

    fn default_usage(kind_followup: bool) -> Usage {
        if kind_followup {
            Usage {
                input_tokens: 200,
                cache_read_tokens: 5_000,
                output_tokens: 150,
                ..Usage::default()
            }
        } else {
            Usage {
                input_tokens: 100,
                cache_write_5m_tokens: 5_000,
                output_tokens: 800,
                ..Usage::default()
            }
        }
    }

    fn fake_tokens(body: &Value) -> u64 {
        (count_tokens_body(body).to_string().len() as u64 / 4).max(1)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl LlmProvider for FakeProvider {
    fn pricing(&self) -> &PricingTable {
        &self.pricing
    }

    fn estimate_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingEstimate, LlmError> {
        let body = ordering_request_from_context(&render_context(input), opts);
        ordering_estimate_from_tokens(&self.pricing, input, opts, Self::fake_tokens(&body))
    }

    fn run_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingRun, LlmError> {
        if input.sendable_nodes().is_empty() {
            return Err(LlmError::InvalidInput(
                "no changed nodes to order (all were filtered as noise)".into(),
            ));
        }
        let context = render_context(input);
        self.record(ordering_request_from_context(&context, opts));
        let reply = lock(&self.ordering_replies).pop_front();
        let (text, usage) = match reply {
            Some(FakeReply::Error(e)) => return Err(e),
            Some(FakeReply::Text { text, usage }) => (text, usage),
            None => (Self::default_ordering(input), Self::default_usage(false)),
        };
        let resp = MessageResponse {
            text,
            thinking: String::new(),
            stop_reason: Some("end_turn".into()),
            usage,
            request_id: Some("req_fake_ordering".into()),
            model: Some(opts.model.id().into()),
        };
        finish_ordering(&self.pricing, input, opts, context, resp, 1000, self.now)
    }

    fn estimate_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        now_unix: i64,
    ) -> Result<FollowUpEstimate, LlmError> {
        let total = Self::fake_tokens(&build_followup_request(session, scope, question, None));
        let prefix = (session.context.len() as u64 + session.system.len() as u64) / 4;
        followup_estimate_from_tokens(&self.pricing, session, prefix, total, now_unix)
    }

    fn ask_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        max_tokens: Option<u32>,
    ) -> Result<FollowUpAnswer, LlmError> {
        self.record(build_followup_request(session, scope, question, max_tokens));
        let reply = lock(&self.followup_replies).pop_front();
        let (text, usage) = match reply {
            Some(FakeReply::Error(e)) => return Err(e),
            Some(FakeReply::Text { text, usage }) => (text, usage),
            None => ("Fake answer.".to_string(), Self::default_usage(true)),
        };
        let resp = MessageResponse {
            text,
            thinking: String::new(),
            stop_reason: Some("end_turn".into()),
            usage,
            request_id: Some("req_fake_followup".into()),
            model: Some(session.model.id().into()),
        };
        finish_followup(&self.pricing, session, resp, 500, self.now)
    }
}
