//! The Anthropic API key, kept only in the macOS Keychain (service
//! `io.fraszczakszymon.reviewer`, account `anthropic-api-key`).
//!
//! The key never leaves Rust except as [`KeyStatus`] ("set" plus its last four characters), and
//! it is never logged or stored in SQLite. This module is deliberately thin and untested: it
//! needs the real Keychain.

use std::sync::{Arc, Mutex, PoisonError};

use keyring::Entry;
use reviewer_core::{Core, ErrorMessage};
use reviewer_llm::{
    AnthropicClient, AnthropicProvider, FollowUpAnswer, FollowUpEstimate, FollowUpScope, LlmError,
    LlmProvider, OrderingEstimate, OrderingInput, OrderingRun, OrderingSession, PricingTable,
    RunOptions,
};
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

/// Hands the core a provider when a key is saved, or clears it. The key itself is read on the
/// first LLM call, not here: reading it needs the Keychain's permission, which macOS asks for
/// again after every rebuild of the app (the permission is tied to the build's signature), and
/// a pending prompt must not hold up the app. Call at startup and whenever the key or the
/// pricing changes.
pub fn apply_to_core(core: &Core) -> Result<(), ErrorMessage> {
    let provider = if key_saved() {
        let pricing = core.pricing_table().map_err(ErrorMessage::from)?;
        Some(Arc::new(KeychainProvider::new(pricing)) as reviewer_core::SharedLlm)
    } else {
        None
    };
    core.set_llm_provider(provider);
    Ok(())
}

/// Whether a key is saved, from the item's attributes alone: unlike its data, they can be read
/// without the Keychain's permission, so this never prompts. An unexpected Keychain error counts
/// as saved, so the first LLM call reads the key and reports the real problem.
fn key_saved() -> bool {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
    /// `errSecItemNotFound`.
    const NOT_FOUND: i32 = -25300;
    match ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(ACCOUNT)
        .load_attributes(true)
        .limit(Limit::Max(1))
        .search()
    {
        Ok(found) => !found.is_empty(),
        Err(error) => error.code() != NOT_FOUND,
    }
}

/// The Anthropic provider, built from the Keychain key on first use and kept for the session.
struct KeychainProvider {
    pricing: PricingTable,
    provider: Mutex<Option<Arc<AnthropicProvider>>>,
}

impl KeychainProvider {
    fn new(pricing: PricingTable) -> Self {
        KeychainProvider {
            pricing,
            provider: Mutex::new(None),
        }
    }

    /// Reads the key (macOS may ask for permission here) the first time; later calls reuse it.
    fn get(&self) -> Result<Arc<AnthropicProvider>, LlmError> {
        let mut slot = self.provider.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(provider) = slot.as_ref() {
            return Ok(provider.clone());
        }
        let key = read()
            .map_err(|error| LlmError::InvalidInput(error.message))?
            .ok_or_else(|| {
                LlmError::InvalidInput(
                    "No Anthropic API key is saved. Add one in Settings › LLM.".into(),
                )
            })?;
        let provider = Arc::new(AnthropicProvider::new(key)?.with_pricing(self.pricing.clone()));
        *slot = Some(provider.clone());
        Ok(provider)
    }
}

impl LlmProvider for KeychainProvider {
    fn pricing(&self) -> &PricingTable {
        &self.pricing
    }

    fn estimate_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingEstimate, LlmError> {
        self.get()?.estimate_ordering(input, opts)
    }

    fn run_ordering(
        &self,
        input: &OrderingInput,
        opts: &RunOptions,
    ) -> Result<OrderingRun, LlmError> {
        self.get()?.run_ordering(input, opts)
    }

    fn estimate_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        now_unix: i64,
    ) -> Result<FollowUpEstimate, LlmError> {
        self.get()?
            .estimate_followup(session, scope, question, now_unix)
    }

    fn ask_followup(
        &self,
        session: &OrderingSession,
        scope: &FollowUpScope,
        question: &str,
        max_tokens: Option<u32>,
    ) -> Result<FollowUpAnswer, LlmError> {
        self.get()?
            .ask_followup(session, scope, question, max_tokens)
    }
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
