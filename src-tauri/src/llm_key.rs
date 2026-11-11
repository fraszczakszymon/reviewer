//! The Anthropic API key, kept only in the macOS Keychain (service
//! `io.fraszczakszymon.reviewer`, account `anthropic-api-key`).
//!
//! The key never leaves Rust except as [`KeyStatus`] ("set" plus its last four characters), and
//! it is never logged or stored in SQLite. This module is deliberately thin and untested: it
//! needs the real Keychain.

use std::sync::Arc;

use keyring::Entry;
use reviewer_core::{Core, ErrorMessage};
use reviewer_llm::{AnthropicClient, AnthropicProvider, LlmError};
use serde::Serialize;

const SERVICE: &str = "io.fraszczakszymon.reviewer";
const ACCOUNT: &str = "anthropic-api-key";

/// What the UI may know about the key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub set: bool,
    /// The last four characters, for "Saved in Keychain ••••abcd".
    pub last4: Option<String>,
}

/// Result of the "Test key" button.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "result")]
pub enum KeyTest {
    Ok,
    Invalid,
    Offline,
    /// Something else went wrong (rate limit, API error); the message is safe to show.
    Error {
        message: String,
    },
    NoKey,
}

fn entry() -> Result<Entry, ErrorMessage> {
    Entry::new(SERVICE, ACCOUNT).map_err(keychain_error)
}

fn keychain_error(error: keyring::Error) -> ErrorMessage {
    ErrorMessage::new(
        "keychain",
        format!("Couldn't use the macOS Keychain: {error}"),
    )
}

fn read() -> Result<Option<String>, ErrorMessage> {
    match entry()?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(keychain_error(error)),
    }
}

pub fn status() -> Result<KeyStatus, ErrorMessage> {
    Ok(match read()? {
        Some(key) => KeyStatus {
            set: true,
            last4: Some(
                key.chars()
                    .rev()
                    .take(4)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect(),
            ),
        },
        None => KeyStatus {
            set: false,
            last4: None,
        },
    })
}

pub fn save(key: &str) -> Result<KeyStatus, ErrorMessage> {
    let key = key.trim();
    if key.is_empty() {
        return Err(ErrorMessage::new(
            "invalid_llm_settings",
            "Paste your Anthropic API key first.",
        ));
    }
    entry()?.set_password(key).map_err(keychain_error)?;
    status()
}

pub fn delete() -> Result<KeyStatus, ErrorMessage> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(keychain_error(error)),
    }
    status()
}

/// Builds the provider from the Keychain key and the core's pricing table (the bundled one, or
/// the user's override) and hands it to the core; with no key, clears it. Call at startup and
/// whenever the key or the pricing changes.
pub fn apply_to_core(core: &Core) -> Result<(), ErrorMessage> {
    let provider = match read()? {
        Some(key) => {
            let pricing = core.pricing_table().map_err(ErrorMessage::from)?;
            let provider = AnthropicProvider::new(key)
                .map_err(|error| ErrorMessage::new("llm", error.to_string()))?
                .with_pricing(pricing);
            Some(Arc::new(provider) as reviewer_core::SharedLlm)
        }
        None => None,
    };
    core.set_llm_provider(provider);
    Ok(())
}

/// A tiny token-counting request (it generates nothing and costs nothing). Only runs when the
/// user clicks "Test key".
pub fn test(model_id: &str) -> Result<KeyTest, ErrorMessage> {
    let Some(key) = read()? else {
        return Ok(KeyTest::NoKey);
    };
    let client = match AnthropicClient::new(key) {
        Ok(client) => client,
        Err(error) => {
            return Ok(KeyTest::Error {
                message: error.to_string(),
            });
        }
    };
    let body = serde_json::json!({
        "model": model_id,
        "messages": [{"role": "user", "content": "ping"}],
    });
    Ok(match client.count_tokens(&body) {
        Ok(_) => KeyTest::Ok,
        Err(LlmError::InvalidApiKey) => KeyTest::Invalid,
        Err(LlmError::Network(_)) => KeyTest::Offline,
        Err(error) => KeyTest::Error {
            message: error.to_string(),
        },
    })
}
