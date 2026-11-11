use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::LlmError;
use crate::model::Model;

/// "As of" date of the bundled pricing table.
pub const BUNDLED_PRICING_AS_OF: &str = "2026-11-11";

/// Token usage of one API call, split the way it is billed. Thinking tokens are part of
/// `output_tokens` (billed as output).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Uncached input (`usage.input_tokens`).
    pub input_tokens: u64,
    /// Cache writes with the 5-minute TTL (`usage.cache_creation.ephemeral_5m_input_tokens`).
    pub cache_write_5m_tokens: u64,
    /// Cache writes with the 1-hour TTL (`usage.cache_creation.ephemeral_1h_input_tokens`).
    pub cache_write_1h_tokens: u64,
    /// Cache reads (`usage.cache_read_input_tokens`).
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
}

impl Usage {
    /// Whole prompt size: uncached + cache writes + cache reads.
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens
            + self.cache_write_5m_tokens
            + self.cache_write_1h_tokens
            + self.cache_read_tokens
    }

    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens() + self.output_tokens
    }

    pub fn add(&self, other: &Usage) -> Usage {
        Usage {
            input_tokens: self.input_tokens + other.input_tokens,
            cache_write_5m_tokens: self.cache_write_5m_tokens + other.cache_write_5m_tokens,
            cache_write_1h_tokens: self.cache_write_1h_tokens + other.cache_write_1h_tokens,
            cache_read_tokens: self.cache_read_tokens + other.cache_read_tokens,
            output_tokens: self.output_tokens + other.output_tokens,
        }
    }
}

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PriceRates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
}

impl PriceRates {
    /// Rates derived from input/output/cache-read prices with the standard cache-write
    /// multipliers: 1.25x input for 5 minutes, 2x input for 1 hour.
    pub fn with_standard_cache_writes(input: f64, output: f64, cache_read: f64) -> PriceRates {
        PriceRates {
            input,
            output,
            cache_read,
            cache_write_5m: input * 1.25,
            cache_write_1h: input * 2.0,
        }
    }
}

/// Higher rates that apply to the whole request once the prompt exceeds a size threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LongPromptPricing {
    /// The base rates apply for prompts up to and including this many tokens.
    pub threshold_tokens: u64,
    pub rates: PriceRates,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelPricing {
    pub rates: PriceRates,
    #[serde(default)]
    pub long_prompt: Option<LongPromptPricing>,
}

impl ModelPricing {
    fn rates_for(&self, prompt_tokens: u64) -> &PriceRates {
        match &self.long_prompt {
            Some(l) if prompt_tokens > l.threshold_tokens => &l.rates,
            _ => &self.rates,
        }
    }
}

/// Pricing per model id, with the date the prices were current. Serializable so the caller can
/// persist an edited copy and pass it back in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingTable {
    pub as_of: String,
    pub models: BTreeMap<String, ModelPricing>,
}

impl Default for PricingTable {
    fn default() -> Self {
        PricingTable::bundled()
    }
}

impl PricingTable {
    /// The bundled default (spec "Cost ledger", as of [`BUNDLED_PRICING_AS_OF`]).
    ///
    /// Cache-read prices for Haiku are not in the spec; 0.1x input is used ($0.01, and $0.05 in
    /// the above-100K tier), which is the documented read multiplier for models without a
    /// special one. Above 100K prompt tokens Haiku 5.5 costs $0.50 / $2.50 (claude-api
    /// `shared/models.md`).
    pub fn bundled() -> PricingTable {
        let mut models = BTreeMap::new();
        models.insert(
            Model::Opus55.id().to_string(),
            ModelPricing {
                rates: PriceRates::with_standard_cache_writes(4.0, 20.0, 0.20),
                long_prompt: None,
            },
        );
        models.insert(
            Model::Sonnet55.id().to_string(),
            ModelPricing {
                rates: PriceRates::with_standard_cache_writes(2.0, 10.0, 0.10),
                long_prompt: None,
            },
        );
        models.insert(
            Model::Haiku55.id().to_string(),
            ModelPricing {
                rates: PriceRates::with_standard_cache_writes(0.10, 0.50, 0.01),
                long_prompt: Some(LongPromptPricing {
                    threshold_tokens: 100_000,
                    rates: PriceRates::with_standard_cache_writes(0.50, 2.50, 0.05),
                }),
            },
        );
        PricingTable {
            as_of: BUNDLED_PRICING_AS_OF.to_string(),
            models,
        }
    }

    /// Cost of `usage` on `model_id`, with a per-field breakdown.
    pub fn cost(&self, model_id: &str, usage: &Usage) -> Result<CostBreakdown, LlmError> {
        let pricing = self
            .models
            .get(model_id)
            .ok_or_else(|| LlmError::NoPricing(model_id.to_string()))?;
        let r = pricing.rates_for(usage.prompt_tokens());
        let per = |tokens: u64, rate: f64| tokens as f64 * rate / 1_000_000.0;
        let input = per(usage.input_tokens, r.input);
        let cache_write_5m = per(usage.cache_write_5m_tokens, r.cache_write_5m);
        let cache_write_1h = per(usage.cache_write_1h_tokens, r.cache_write_1h);
        let cache_read = per(usage.cache_read_tokens, r.cache_read);
        let output = per(usage.output_tokens, r.output);
        Ok(CostBreakdown {
            input,
            cache_write_5m,
            cache_write_1h,
            cache_read,
            output,
            total: input + cache_write_5m + cache_write_1h + cache_read + output,
            pricing_as_of: self.as_of.clone(),
        })
    }
}

/// Dollar cost per usage field plus the total, tagged with the pricing date it was computed with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostBreakdown {
    pub input: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cache_read: f64,
    pub output: f64,
    pub total: f64,
    pub pricing_as_of: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Ordering,
    FollowUp,
}

/// Which PR and revision a call belongs to; supplied by the caller (the core crate owns these ids).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageContext {
    pub pr: String,
    pub revision: String,
}

/// One row of the cost ledger, for the caller to persist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub model: String,
    pub purpose: Purpose,
    pub pr: String,
    pub revision: String,
    pub duration_ms: u64,
    pub usage: Usage,
    pub cost: CostBreakdown,
    /// Pricing date the cost was calculated with (same as `cost.pricing_as_of`).
    pub pricing_date: String,
    pub request_id: Option<String>,
    pub created_unix: i64,
}

impl UsageRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pricing: &PricingTable,
        model: &str,
        purpose: Purpose,
        context: &UsageContext,
        duration_ms: u64,
        usage: Usage,
        request_id: Option<String>,
        created_unix: i64,
    ) -> Result<UsageRecord, LlmError> {
        let cost = pricing.cost(model, &usage)?;
        Ok(UsageRecord {
            model: model.to_string(),
            purpose,
            pr: context.pr.clone(),
            revision: context.revision.clone(),
            duration_ms,
            usage,
            pricing_date: cost.pricing_as_of.clone(),
            cost,
            request_id,
            created_unix,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn all_fields() -> Usage {
        Usage {
            input_tokens: 1_000_000,
            cache_write_5m_tokens: 1_000_000,
            cache_write_1h_tokens: 1_000_000,
            cache_read_tokens: 1_000_000,
            output_tokens: 1_000_000,
        }
    }

    #[test]
    fn opus_cost_per_field() {
        // Prompt is 4M tokens, Opus has no long tier.
        let c = PricingTable::bundled()
            .cost("claude-opus-5-5", &all_fields())
            .unwrap();
        assert!(close(c.input, 4.0));
        assert!(close(c.cache_write_5m, 5.0));
        assert!(close(c.cache_write_1h, 8.0));
        assert!(close(c.cache_read, 0.20));
        assert!(close(c.output, 20.0));
        assert!(close(c.total, 37.20));
        assert_eq!(c.pricing_as_of, "2026-11-11");
    }

    #[test]
    fn sonnet_cost_per_field() {
        let c = PricingTable::bundled()
            .cost("claude-sonnet-5-5", &all_fields())
            .unwrap();
        assert!(close(c.input, 2.0));
        assert!(close(c.cache_write_5m, 2.5));
        assert!(close(c.cache_write_1h, 4.0));
        assert!(close(c.cache_read, 0.10));
        assert!(close(c.output, 10.0));
        assert!(close(c.total, 18.60));
    }

    #[test]
    fn haiku_short_and_long_prompt_tiers() {
        let table = PricingTable::bundled();
        let short = Usage {
            input_tokens: 50_000,
            cache_read_tokens: 50_000,
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        let c = table.cost("claude-haiku-5-5", &short).unwrap();
        assert!(close(c.input, 0.005));
        assert!(close(c.cache_read, 0.0005));
        assert!(close(c.output, 0.50));
        // 100K exactly is still the short tier; 100,001 flips the whole request.
        let edge = Usage {
            input_tokens: 100_000,
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        assert!(close(
            table.cost("claude-haiku-5-5", &edge).unwrap().output,
            0.50
        ));
        let long = Usage {
            input_tokens: 100_001,
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        let c = table.cost("claude-haiku-5-5", &long).unwrap();
        assert!(close(c.output, 2.50));
        assert!(close(c.input, 100_001.0 * 0.50 / 1e6));
    }

    #[test]
    fn unknown_model_is_an_error() {
        let err = PricingTable::bundled()
            .cost("claude-nope", &Usage::default())
            .unwrap_err();
        assert!(matches!(err, LlmError::NoPricing(m) if m == "claude-nope"));
    }

    #[test]
    fn override_via_serde_changes_cost_and_date() {
        let mut table = PricingTable::bundled();
        let json = serde_json::to_string(&table).unwrap();
        // Round-trips unchanged.
        assert_eq!(serde_json::from_str::<PricingTable>(&json).unwrap(), table);
        // The caller edits a price and the date.
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v["as_of"] = "2027-01-01".into();
        v["models"]["claude-opus-5-5"]["rates"]["input"] = 10.0.into();
        table = serde_json::from_value(v).unwrap();
        let u = Usage {
            input_tokens: 1_000_000,
            ..Usage::default()
        };
        let c = table.cost("claude-opus-5-5", &u).unwrap();
        assert!(close(c.total, 10.0));
        assert_eq!(c.pricing_as_of, "2027-01-01");
    }

    #[test]
    fn usage_record_keeps_cost_and_pricing_date() {
        let ctx = UsageContext {
            pr: "acme/widgets#7".into(),
            revision: "r1".into(),
        };
        let usage = Usage {
            input_tokens: 1000,
            output_tokens: 2000,
            ..Usage::default()
        };
        let rec = UsageRecord::new(
            &PricingTable::bundled(),
            "claude-opus-5-5",
            Purpose::Ordering,
            &ctx,
            1234,
            usage,
            Some("req_1".into()),
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(rec.pricing_date, "2026-11-11");
        assert!(close(rec.cost.total, 0.004 + 0.04));
        assert_eq!(rec.purpose, Purpose::Ordering);
    }
}
