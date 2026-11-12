use crate::pricing::Usage;

/// Every failure of the LLM layer. Variants that can happen after the model already ran carry the
/// billed [`Usage`] so the caller can still record the cost (see [`LlmError::billed_usage`]).
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("the Anthropic API key was rejected (invalid, revoked or missing)")]
    InvalidApiKey,
    #[error("rate limited by the Anthropic API{}", retry_hint(*.retry_after_secs))]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("the Anthropic API is overloaded{}", retry_hint(*.retry_after_secs))]
    Overloaded { retry_after_secs: Option<u64> },
    #[error("the model declined to answer (stop_reason \"refusal\")")]
    Refusal { usage: Usage },
    #[error("the response was cut off at the max_tokens limit; raise max_tokens and retry")]
    MaxTokens { usage: Usage },
    #[error("the prompt exceeded the model's context window")]
    ContextWindowExceeded { usage: Usage },
    /// Schema-valid but empty: no summary, nothing placed, no notes. `reasoning` is the model's
    /// thinking summary, the only clue to why.
    #[error("the model returned an empty answer{}", empty_detail(stop_reason.as_deref(), reasoning.as_deref()))]
    EmptyAnswer {
        stop_reason: Option<String>,
        reasoning: Option<String>,
        usage: Usage,
    },
    #[error("the model returned output that does not match the schema: {reason}")]
    InvalidOutput {
        reason: String,
        usage: Option<Usage>,
    },
    #[error("Anthropic API error {status} ({error_type}): {message}")]
    Api {
        status: u16,
        error_type: String,
        message: String,
        request_id: Option<String>,
    },
    #[error("network error talking to the Anthropic API: {0}")]
    Network(String),
    #[error("unexpected response from the Anthropic API: {0}")]
    Protocol(String),
    #[error("no pricing entry for model {0}")]
    NoPricing(String),
    #[error("{0}")]
    InvalidInput(String),
}

fn empty_detail(stop_reason: Option<&str>, reasoning: Option<&str>) -> String {
    let mut detail = String::new();
    if let Some(stop) = stop_reason {
        detail.push_str(&format!(" (stop reason \"{stop}\")"));
    }
    if let Some(reasoning) = reasoning {
        detail.push_str(&format!("; its reasoning: {reasoning}"));
    }
    detail
}

fn retry_hint(secs: Option<u64>) -> String {
    match secs {
        Some(s) => format!(" (retry after {s}s)"),
        None => String::new(),
    }
}

impl LlmError {
    /// Usage that was billed even though the call failed (refusal, truncation, invalid output).
    pub fn billed_usage(&self) -> Option<&Usage> {
        match self {
            LlmError::Refusal { usage }
            | LlmError::MaxTokens { usage }
            | LlmError::ContextWindowExceeded { usage }
            | LlmError::EmptyAnswer { usage, .. } => Some(usage),
            LlmError::InvalidOutput { usage, .. } => usage.as_ref(),
            _ => None,
        }
    }

    /// Seconds to wait before retrying, for rate-limit and overload errors.
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            LlmError::RateLimited { retry_after_secs }
            | LlmError::Overloaded { retry_after_secs } => *retry_after_secs,
            _ => None,
        }
    }
}
