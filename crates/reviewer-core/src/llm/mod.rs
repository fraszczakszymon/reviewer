//! LLM settings, the pricing table and the cost ledger (spec: Implementation Decisions › LLM
//! orchestrator and Cost ledger; tickets 26 and 30).
//!
//! - **Provider**: the core holds an optional [`SharedLlm`] (`None` = no Anthropic key). The app
//!   builds an `AnthropicProvider` from the Keychain key and swaps it in with
//!   [`Core::set_llm_provider`]; tests inject a `FakeProvider`. The key itself never reaches
//!   this crate's storage.
//! - **Settings** in SQLite: the chosen model and the cache TTL.
//! - **Whether a key is saved** ([`LlmKeyRecord`], story 203): the app records it when the key is
//!   saved or removed, so knowing whether to offer Generate (and Usage) never reads the Keychain,
//!   which macOS may answer with a password prompt. Only an LLM call reads the key.
//! - **Pricing**: the bundled table, or the user's override stored in SQLite. Build a provider
//!   with [`Core::pricing_table`] so its costs follow the override.
//! - **Ledger**: [`Core::record_usage`] stores one row per call with the cost and pricing date it
//!   was computed with, so editing prices only affects later runs. Aggregations are by day, PR,
//!   repository and purpose over a date range, plus a per-run list.

mod store;

use std::sync::Arc;

use reviewer_llm::{CacheTtl, LlmProvider, Model, PricingTable, Purpose, UsageRecord};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::{CoreError, Result};

/// The provider the core hands to ordering runs.
pub type SharedLlm = Arc<dyn LlmProvider + Send + Sync>;

/// Persisted LLM settings. Never contains the API key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmSettings {
    pub model: Model,
    pub cache_ttl: CacheTtl,
}

/// What the app remembers about the Anthropic key: whether one is saved in the Keychain, and its
/// last four characters for Settings ("••••abcd"). Never the key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmKeyRecord {
    pub set: bool,
    pub last4: Option<String>,
}

/// The pricing table in effect, and whether it is the user's override.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PricingView {
    pub table: PricingTable,
    pub overridden: bool,
    /// The "as of" date of the bundled table, to show next to "Reset to bundled".
    pub bundled_as_of: String,
}

/// Sums over a set of ledger rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub runs: u64,
    /// Uncached input.
    pub input_tokens: u64,
    /// Cache reads.
    pub cache_read_tokens: u64,
    /// Cache writes, 5-minute and 1-hour together.
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
    pub cost: f64,
}

/// One breakdown row: a day (`YYYY-MM-DD`), a PR (`owner/name#N`), a repository
/// (`owner/name`) or a purpose (`ordering` / `follow_up`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    pub key: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
}

/// Totals and breakdowns for a date range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub totals: UsageTotals,
    /// Oldest day first.
    pub by_day: Vec<UsageGroup>,
    /// Most expensive first.
    pub by_pr: Vec<UsageGroup>,
    pub by_repository: Vec<UsageGroup>,
    pub by_purpose: Vec<UsageGroup>,
}

/// One ledger row, for the per-run list and the cost badge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRun {
    pub id: i64,
    pub created_unix: i64,
    pub purpose: Purpose,
    pub model: String,
    pub repository: String,
    pub number: u64,
    /// Head OID of the revision the run was for.
    pub revision: String,
    pub duration_ms: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub output_tokens: u64,
    pub cost: f64,
    pub pricing_date: String,
}

/// What a PR has cost so far (for the PR header).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrLlmCost {
    #[serde(flatten)]
    pub totals: UsageTotals,
}

impl Core {
    /// The LLM provider, if an Anthropic key is set.
    pub fn llm_provider(&self) -> Option<SharedLlm> {
        self.llm
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Swaps the provider (the app calls this when the key is set or deleted, and when the
    /// pricing table changes). `None` = no key.
    pub fn set_llm_provider(&self, provider: Option<SharedLlm>) {
        *self
            .llm
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = provider;
    }

    /// The chosen model (default Opus 5.5) and cache TTL (default 5 minutes).
    pub fn llm_settings(&self) -> Result<LlmSettings> {
        self.store.with(|conn| store::load_settings(conn))
    }

    pub fn set_llm_settings(&self, settings: LlmSettings) -> Result<()> {
        self.store
            .with(|conn| store::save_settings(conn, &settings))
    }

    /// Whether an Anthropic key is saved, as last recorded; `None` before anything was (an app
    /// from before story 203 then looks once without reading the key).
    pub fn llm_key_record(&self) -> Result<Option<LlmKeyRecord>> {
        self.store.with(|conn| store::load_key_record(conn))
    }

    /// Records that the key was saved (with its last four characters, when known) or removed.
    /// Anything past four characters is dropped: the key itself is never stored here.
    pub fn record_llm_key(&self, record: &LlmKeyRecord) -> Result<()> {
        let last4 = record.last4.as_deref().filter(|_| record.set).map(|last4| {
            let chars: Vec<char> = last4.chars().collect();
            chars[chars.len().saturating_sub(4)..]
                .iter()
                .collect::<String>()
        });
        self.store
            .with(|conn| store::save_key_record(conn, record.set, last4.as_deref()))
    }

    /// The pricing table in effect: the user's override, or the bundled table.
    pub fn pricing(&self) -> Result<PricingView> {
        let table = self.store.with(|conn| store::load_pricing_override(conn))?;
        Ok(PricingView {
            overridden: table.is_some(),
            table: table.unwrap_or_else(PricingTable::bundled),
            bundled_as_of: reviewer_llm::BUNDLED_PRICING_AS_OF.to_string(),
        })
    }

    /// Shorthand for `self.pricing()?.table`; pass it to `AnthropicProvider::with_pricing`.
    pub fn pricing_table(&self) -> Result<PricingTable> {
        Ok(self.pricing()?.table)
    }

    /// Stores an edited pricing table. Applies to later runs only: ledger rows keep the cost they
    /// were computed with. Every model must keep a price, and prices can't be negative.
    pub fn set_pricing(&self, table: PricingTable) -> Result<PricingView> {
        validate_pricing(&table)?;
        self.store
            .with(|conn| store::save_pricing_override(conn, Some(&table)))?;
        self.pricing()
    }

    /// Drops the override: the bundled table applies again.
    pub fn reset_pricing(&self) -> Result<PricingView> {
        self.store
            .with(|conn| store::save_pricing_override(conn, None))?;
        self.pricing()
    }

    /// Records one LLM call in the ledger. `repository` is `owner/name`, `number` the PR number.
    /// The record's model, usage, cost and pricing date are stored as given, and its `revision`
    /// should be the head OID. Returns the row id.
    pub fn record_usage(&self, repository: &str, number: u64, record: &UsageRecord) -> Result<i64> {
        self.store
            .with(|conn| store::insert_usage(conn, repository, number, record))
    }

    /// What this PR has cost so far, over all its runs.
    pub fn pr_llm_cost(&self, repository: &str, number: u64) -> Result<PrLlmCost> {
        let totals = self
            .store
            .with(|conn| store::pr_totals(conn, repository, number))?;
        Ok(PrLlmCost { totals })
    }

    /// Totals and breakdowns for runs with `from_unix <= created < to_unix`. Days are grouped in
    /// the viewer's time zone: pass its offset from UTC in minutes (0 = UTC).
    pub fn usage_report(
        &self,
        from_unix: i64,
        to_unix: i64,
        utc_offset_minutes: i32,
    ) -> Result<UsageReport> {
        self.store
            .with(|conn| store::report(conn, from_unix, to_unix, utc_offset_minutes))
    }

    /// The most recent runs, newest first. With a PR, only that PR's runs.
    pub fn usage_runs(&self, limit: u32, pr: Option<(&str, u64)>) -> Result<Vec<UsageRun>> {
        self.store.with(|conn| store::runs(conn, limit, pr))
    }
}

fn validate_pricing(table: &PricingTable) -> Result<()> {
    let invalid = |message: String| Err(CoreError::InvalidLlmSettings { message });
    if table.as_of.trim().is_empty() {
        return invalid("The pricing table needs an \"as of\" date.".into());
    }
    for model in Model::ALL {
        let Some(pricing) = table.models.get(model.id()) else {
            return invalid(format!("{} has no price.", model.display_name()));
        };
        let rates = [
            Some(pricing.rates),
            pricing.long_prompt.map(|long| long.rates),
        ];
        for r in rates.into_iter().flatten() {
            let all = [
                r.input,
                r.output,
                r.cache_read,
                r.cache_write_5m,
                r.cache_write_1h,
            ];
            if all.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return invalid(format!(
                    "Prices for {} must be numbers that are zero or more.",
                    model.display_name()
                ));
            }
        }
    }
    Ok(())
}
