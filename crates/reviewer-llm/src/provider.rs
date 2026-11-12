use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{AnthropicClient, MessageResponse};
use crate::error::LlmError;
use crate::input::OrderingInput;
use crate::model::Model;
use crate::ordering::{Ordering, ValidationReport, validate_ordering};
use crate::pricing::{CostBreakdown, PricingTable, Purpose, Usage, UsageContext, UsageRecord};
use crate::prompt::{
    CacheTtl, FollowUpScope, OrderingSession, RunOptions, SYSTEM_PROMPT, build_followup_request,
    count_tokens_body, ordering_request_from_context, prefix_count_body, render_context,
};

/// Timing, usage and cost of one API call, ready to turn into a ledger row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallMeta {
    pub model: String,
    pub duration_ms: u64,
    pub usage: Usage,
    pub cost: CostBreakdown,
    pub request_id: Option<String>,
    pub created_unix: i64,
}

impl CallMeta {
    /// The cost-ledger row for this call. The cost and pricing date are the ones computed when the
    /// call finished, so later price edits don't rewrite history.
    pub fn usage_record(&self, purpose: Purpose, context: &UsageContext) -> UsageRecord {
        UsageRecord {
            model: self.model.clone(),
            purpose,
            pr: context.pr.clone(),
            revision: context.revision.clone(),
            duration_ms: self.duration_ms,
            usage: self.usage,
            pricing_date: self.cost.pricing_as_of.clone(),
            cost: self.cost.clone(),
            request_id: self.request_id.clone(),
            created_unix: self.created_unix,
        }
    }
}

/// Result of a successful ordering run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderingRun {
    pub ordering: Ordering,
    /// What validation repaired (unknown ids, duplicates, nodes moved to Unplaced).
    pub report: ValidationReport,
    /// Keep (and persist) this to ask follow-ups later.
    pub session: OrderingSession,
    pub meta: CallMeta,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowUpAnswer {
    /// Markdown answer.
    pub text: String,
    /// The session with its cache-warm deadline refreshed. Persist it in place of the old one.
    pub session: OrderingSession,
    pub meta: CallMeta,
}

/// Pre-run estimate from the token-counting endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderingEstimate {
    pub model: Model,
    /// Exact prompt tokens from `count_tokens`.
    pub input_tokens: u64,
    /// Output tokens (thinking included) the estimate assumes; a heuristic, not a promise.
    pub assumed_output_tokens: u64,
    /// Input is priced as a cache write (the run writes the prefix), output at the assumed size.
    pub cost: CostBreakdown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowUpEstimate {
    pub model: Model,
    pub prefix_tokens: u64,
    pub total_input_tokens: u64,
    /// False when the cached prefix has probably expired, so the prefix is re-written (higher cost).
    pub cache_warm: bool,
    pub assumed_output_tokens: u64,
    pub cost: CostBreakdown,
}

/// The seam other crates program against. Implemented by [`AnthropicProvider`] (real HTTPS) and
/// [`crate::FakeProvider`] (canned output for behaviour tests).
pub trait LlmProvider {
    /// Prices used for every cost this provider computes.
    fn pricing(&self) -> &PricingTable;

    /// Token count (from the token-counting endpoint) and estimated cost of an ordering run.
    fn estimate_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingEstimate, LlmError>;

    /// One ordering run: summary, layers, explanations and flags, validated against `input`.
    fn run_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingRun, LlmError>;

    /// Estimate a follow-up; the cost is higher when the cached prefix has expired.
    fn estimate_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        now_unix: i64,
    ) -> Result<FollowUpEstimate, LlmError>;

    /// A follow-up question as a continuation of the ordering conversation.
    fn ask_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        max_tokens: Option<u32>,
    ) -> Result<FollowUpAnswer, LlmError>;
}

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Heuristic output size for an ordering run: a base for summary and layers plus a share per node,
/// capped at max_tokens. Thinking tokens are billed as output, hence the generous base.
pub(crate) fn assumed_ordering_output(input: &OrderingInput, opts: &RunOptions) -> u64 {
    let guess = 3000 + 80 * input.sendable_nodes().len() as u64;
    guess.min(u64::from(opts.max_tokens.unwrap_or(16_000)))
}

pub(crate) const ASSUMED_FOLLOWUP_OUTPUT: u64 = 1500;

pub(crate) fn ordering_estimate_from_tokens(
    pricing: &PricingTable,
    input: &OrderingInput,
    opts: &RunOptions,
    input_tokens: u64,
) -> Result<OrderingEstimate, LlmError> {
    let assumed = assumed_ordering_output(input, opts);
    let usage = match opts.cache_ttl {
        CacheTtl::FiveMinutes => Usage {
            cache_write_5m_tokens: input_tokens,
            output_tokens: assumed,
            ..Usage::default()
        },
        CacheTtl::OneHour => Usage {
            cache_write_1h_tokens: input_tokens,
            output_tokens: assumed,
            ..Usage::default()
        },
    };
    Ok(OrderingEstimate {
        model: opts.model,
        input_tokens,
        assumed_output_tokens: assumed,
        cost: pricing.cost(opts.model.id(), &usage)?,
    })
}

pub(crate) fn followup_estimate_from_tokens(
    pricing: &PricingTable,
    session: &OrderingSession,
    prefix_tokens: u64,
    total_tokens: u64,
    now_unix: i64,
) -> Result<FollowUpEstimate, LlmError> {
    let warm = session.is_cache_warm(now_unix);
    let prefix_tokens = prefix_tokens.min(total_tokens);
    let rest = total_tokens - prefix_tokens;
    let mut usage = Usage {
        input_tokens: rest,
        output_tokens: ASSUMED_FOLLOWUP_OUTPUT,
        ..Usage::default()
    };
    if warm {
        usage.cache_read_tokens = prefix_tokens;
    } else {
        match session.cache_ttl {
            CacheTtl::FiveMinutes => usage.cache_write_5m_tokens = prefix_tokens,
            CacheTtl::OneHour => usage.cache_write_1h_tokens = prefix_tokens,
        }
    }
    Ok(FollowUpEstimate {
        model: session.model,
        prefix_tokens,
        total_input_tokens: total_tokens,
        cache_warm: warm,
        assumed_output_tokens: ASSUMED_FOLLOWUP_OUTPUT,
        cost: pricing.cost(session.model.id(), &usage)?,
    })
}

/// Turn the API response of an ordering request into a validated run. Shared by the real and fake
/// providers so both exercise the same validation, session and cost code.
/// How much of the model's reasoning an empty-answer error quotes.
const REASONING_EXCERPT: usize = 600;

/// The first `max` characters of `text`, whitespace collapsed, with an ellipsis when cut.
fn excerpt(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

pub(crate) fn finish_ordering(
    pricing: &PricingTable,
    input: &OrderingInput,
    opts: &RunOptions,
    context: String,
    resp: MessageResponse,
    duration_ms: u64,
    now: i64,
) -> Result<OrderingRun, LlmError> {
    let (ordering, report) = validate_ordering(input, &resp.text, Some(resp.usage))?;
    if ordering.is_empty() {
        return Err(LlmError::EmptyAnswer {
            stop_reason: resp.stop_reason,
            reasoning: Some(excerpt(&resp.thinking, REASONING_EXCERPT)).filter(|r| !r.is_empty()),
            usage: resp.usage,
        });
    }
    let cost = pricing.cost(opts.model.id(), &resp.usage)?;
    Ok(OrderingRun {
        ordering,
        report,
        session: OrderingSession {
            model: opts.model,
            cache_ttl: opts.cache_ttl,
            effort: opts.effort,
            system: SYSTEM_PROMPT.to_string(),
            context,
            assistant_text: resp.text,
            cache_warm_until_unix: now + opts.cache_ttl.seconds(),
        },
        meta: CallMeta {
            model: opts.model.id().to_string(),
            duration_ms,
            usage: resp.usage,
            cost,
            request_id: resp.request_id,
            created_unix: now,
        },
    })
}

pub(crate) fn finish_followup(
    pricing: &PricingTable,
    session: &OrderingSession,
    resp: MessageResponse,
    duration_ms: u64,
    now: i64,
) -> Result<FollowUpAnswer, LlmError> {
    let cost = pricing.cost(session.model.id(), &resp.usage)?;
    let model_id = session.model.id().to_string();
    let mut session = session.clone();
    session.cache_warm_until_unix = now + session.cache_ttl.seconds();
    Ok(FollowUpAnswer {
        text: resp.text,
        session,
        meta: CallMeta {
            model: model_id,
            duration_ms,
            usage: resp.usage,
            cost,
            request_id: resp.request_id,
            created_unix: now,
        },
    })
}

/// The real provider: Anthropic Messages API over HTTPS.
#[derive(Debug, Clone)]
pub struct AnthropicProvider {
    client: AnthropicClient,
    pricing: PricingTable,
}

impl AnthropicProvider {
    /// `api_key` comes from the Keychain, passed in by the caller.
    pub fn new(api_key: impl Into<String>) -> Result<Self, LlmError> {
        Ok(Self::from_client(AnthropicClient::new(api_key)?))
    }

    pub fn from_client(client: AnthropicClient) -> Self {
        AnthropicProvider {
            client,
            pricing: PricingTable::bundled(),
        }
    }

    /// Replace the pricing table (the user's edited copy).
    pub fn with_pricing(mut self, pricing: PricingTable) -> Self {
        self.pricing = pricing;
        self
    }

    pub fn client(&self) -> &AnthropicClient {
        &self.client
    }
}

impl LlmProvider for AnthropicProvider {
    fn pricing(&self) -> &PricingTable {
        &self.pricing
    }

    fn estimate_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingEstimate, LlmError> {
        let body = ordering_request_from_context(&render_context(input), opts);
        let tokens = self.client.count_tokens(&count_tokens_body(&body))?;
        ordering_estimate_from_tokens(&self.pricing, input, opts, tokens)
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
        self.pricing.cost(opts.model.id(), &Usage::default())?;
        let context = render_context(input);
        let body = ordering_request_from_context(&context, opts);
        let started = Instant::now();
        let resp = self.client.post_messages(&body)?;
        let ms = started.elapsed().as_millis() as u64;
        finish_ordering(&self.pricing, input, opts, context, resp, ms, now_unix())
    }

    fn estimate_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        now_unix: i64,
    ) -> Result<FollowUpEstimate, LlmError> {
        let body = build_followup_request(session, scope, question, None);
        let total = self.client.count_tokens(&count_tokens_body(&body))?;
        let prefix = self.client.count_tokens(&prefix_count_body(
            session.model,
            &session.system,
            &session.context,
            session.cache_ttl,
        ))?;
        followup_estimate_from_tokens(&self.pricing, session, prefix, total, now_unix)
    }

    fn ask_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        max_tokens: Option<u32>,
    ) -> Result<FollowUpAnswer, LlmError> {
        let body: Value = build_followup_request(session, scope, question, max_tokens);
        let started = Instant::now();
        let resp = self.client.post_messages(&body)?;
        let ms = started.elapsed().as_millis() as u64;
        finish_followup(&self.pricing, session, resp, ms, now_unix())
    }
}
