//! LLM layer of Reviewer (M4): Anthropic Messages API client (raw HTTPS, no official Rust SDK),
//! the ordering-run schema and validation, follow-up questions that continue the cached
//! conversation, the pricing table and cost calculation, and a fake provider for tests.
//!
//! Everything here is synchronous. The API key is passed in by the caller (the app reads it from
//! the Keychain) and is never logged.

mod client;
mod error;
mod fake;
mod input;
mod model;
mod ordering;
mod pricing;
mod prompt;
mod provider;

pub use client::{AnthropicClient, DEFAULT_BASE_URL, MessageResponse, parse_messages_response};
pub use error::LlmError;
pub use fake::{FakeProvider, FakeReply};
pub use input::{LayerInput, NodeInput, OrderingInput};
pub use model::Model;
pub use ordering::{
    Attention, OrderedLayer, OrderedNode, Ordering, UNPLACED_TITLE, ValidationReport,
    ordering_schema, validate_ordering,
};
pub use pricing::{
    BUNDLED_PRICING_AS_OF, CostBreakdown, LongPromptPricing, ModelPricing, PriceRates,
    PricingTable, Purpose, Usage, UsageContext, UsageRecord,
};
pub use prompt::{
    CacheTtl, Effort, FollowUpScope, OrderingSession, RunOptions, SYSTEM_PROMPT,
    build_followup_request, build_ordering_request, render_context,
};
pub use provider::{
    AnthropicProvider, CallMeta, FollowUpAnswer, FollowUpEstimate, LlmProvider, OrderingEstimate,
    OrderingRun,
};
