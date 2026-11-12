use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::error::LlmError;
use crate::pricing::Usage;

pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// `anthropic-version` header value (claude-api `curl/examples.md` "Required Headers").
const API_VERSION: &str = "2026-10-21";
/// Non-streaming requests: ordering runs can think and write for minutes, so the read timeout is
/// generous. Output is capped at 16K tokens by default (the documented non-streaming ceiling).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// A parsed successful Messages API response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageResponse {
    /// Concatenated `text` content blocks (thinking blocks are skipped).
    pub text: String,
    /// Concatenated thinking summaries (requested with `display: "summarized"`); empty when the
    /// model didn't think. Only used to explain an answer that came back empty.
    pub thinking: String,
    pub stop_reason: Option<String>,
    pub usage: Usage,
    pub request_id: Option<String>,
    pub model: Option<String>,
}

/// Raw HTTPS client for the Messages and token-counting endpoints. The key is held privately and
/// never appears in `Debug` output or errors.
#[derive(Clone)]
pub struct AnthropicClient {
    http: reqwest::blocking::Client,
    api_key: String,
    base_url: String,
}

impl fmt::Debug for AnthropicClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicClient")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

impl AnthropicClient {
    pub fn new(api_key: impl Into<String>) -> Result<Self, LlmError> {
        Self::with_base_url(api_key, DEFAULT_BASE_URL)
    }

    /// Base URL is injectable so tests can talk to a local server on 127.0.0.1.
    pub fn with_base_url(
        api_key: impl Into<String>,
        base_url: impl Into<String>,
    ) -> Result<Self, LlmError> {
        let http = reqwest::blocking::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|e| LlmError::Network(redact(e)))?;
        Ok(AnthropicClient {
            http,
            api_key: api_key.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
        })
    }

    /// `POST /v1/messages`.
    pub fn post_messages(&self, body: &Value) -> Result<MessageResponse, LlmError> {
        let (status, retry_after, text) = self.post("/v1/messages", body)?;
        parse_messages_response(status, retry_after.as_deref(), &text)
    }

    /// `POST /v1/messages/count_tokens`; returns `input_tokens`.
    pub fn count_tokens(&self, body: &Value) -> Result<u64, LlmError> {
        let (status, retry_after, text) = self.post("/v1/messages/count_tokens", body)?;
        parse_count_response(status, retry_after.as_deref(), &text)
    }

    fn post(&self, path: &str, body: &Value) -> Result<(u16, Option<String>, String), LlmError> {
        let bytes = serde_json::to_vec(body).map_err(|e| LlmError::Protocol(e.to_string()))?;
        let resp = self
            .http
            .post(format!("{}{}", self.base_url, path))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .body(bytes)
            .send()
            .map_err(|e| LlmError::Network(redact(e)))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp.text().map_err(|e| LlmError::Network(redact(e)))?;
        Ok((status, retry_after, text))
    }
}

/// reqwest errors can embed the URL; drop it, keep the cause.
fn redact(e: reqwest::Error) -> String {
    e.without_url().to_string()
}

#[derive(Deserialize)]
struct RawUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    cache_creation: Option<RawCacheCreation>,
}

#[derive(Deserialize)]
struct RawCacheCreation {
    #[serde(default)]
    ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
}

impl From<RawUsage> for Usage {
    fn from(r: RawUsage) -> Usage {
        let total_writes = r.cache_creation_input_tokens.unwrap_or(0);
        let (w5, w1) = match r.cache_creation {
            Some(c) => {
                let known = c.ephemeral_5m_input_tokens + c.ephemeral_1h_input_tokens;
                // If the TTL split does not account for the whole total, the rest is billed at the
                // default (5-minute) rate.
                (
                    c.ephemeral_5m_input_tokens + total_writes.saturating_sub(known),
                    c.ephemeral_1h_input_tokens,
                )
            }
            None => (total_writes, 0),
        };
        Usage {
            input_tokens: r.input_tokens,
            cache_write_5m_tokens: w5,
            cache_write_1h_tokens: w1,
            cache_read_tokens: r.cache_read_input_tokens.unwrap_or(0),
            output_tokens: r.output_tokens,
        }
    }
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    content: Vec<Value>,
    #[serde(default)]
    stop_reason: Option<String>,
    usage: Option<RawUsage>,
}

/// Parse a Messages API HTTP response into a [`MessageResponse`] or a typed error.
///
/// Refusals (`stop_reason: "refusal"`) and truncation (`max_tokens`) are errors that carry the
/// billed usage. Confirmed against claude-api `shared/error-codes.md` (status codes, `retry-after`,
/// error body shape) and `shared/model-migration.md` (stop reasons).
pub fn parse_messages_response(
    status: u16,
    retry_after: Option<&str>,
    body: &str,
) -> Result<MessageResponse, LlmError> {
    if status != 200 {
        return Err(error_from_status(status, retry_after, body));
    }
    let raw: RawMessage = serde_json::from_str(body)
        .map_err(|e| LlmError::Protocol(format!("invalid message JSON: {e}")))?;
    let usage: Usage = raw
        .usage
        .ok_or_else(|| LlmError::Protocol("response has no usage".into()))?
        .into();
    match raw.stop_reason.as_deref() {
        Some("refusal") => return Err(LlmError::Refusal { usage }),
        Some("max_tokens") => return Err(LlmError::MaxTokens { usage }),
        Some("model_context_window_exceeded") => {
            return Err(LlmError::ContextWindowExceeded { usage });
        }
        _ => {}
    }
    let blocks = |kind: &str, field: &str, separator: &str| {
        raw.content
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some(kind))
            .filter_map(|b| b.get(field).and_then(Value::as_str))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(separator)
    };
    let text = blocks("text", "text", "");
    let thinking = blocks("thinking", "thinking", "\n\n");
    Ok(MessageResponse {
        text,
        thinking,
        stop_reason: raw.stop_reason,
        usage,
        request_id: raw.id,
        model: raw.model,
    })
}

fn parse_count_response(
    status: u16,
    retry_after: Option<&str>,
    body: &str,
) -> Result<u64, LlmError> {
    if status != 200 {
        return Err(error_from_status(status, retry_after, body));
    }
    let v: Value = serde_json::from_str(body)
        .map_err(|e| LlmError::Protocol(format!("invalid count_tokens JSON: {e}")))?;
    v.get("input_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(|| LlmError::Protocol("count_tokens response has no input_tokens".into()))
}

fn error_from_status(status: u16, retry_after: Option<&str>, body: &str) -> LlmError {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let err_obj = parsed.as_ref().and_then(|v| v.get("error"));
    let error_type = err_obj
        .and_then(|e| e.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let message = err_obj
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(200).collect());
    let request_id = parsed
        .as_ref()
        .and_then(|v| v.get("request_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let retry = retry_after.and_then(|s| s.trim().parse::<u64>().ok());
    match (status, error_type.as_str()) {
        (401, _) | (_, "authentication_error") => LlmError::InvalidApiKey,
        (429, _) | (_, "rate_limit_error") => LlmError::RateLimited {
            retry_after_secs: retry,
        },
        (529, _) | (_, "overloaded_error") => LlmError::Overloaded {
            retry_after_secs: retry,
        },
        _ => LlmError::Api {
            status,
            error_type,
            message,
            request_id,
        },
    }
}
