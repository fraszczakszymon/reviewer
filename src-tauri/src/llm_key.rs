//! The Anthropic API key, kept only in the macOS Keychain (service
//! `io.fraszczakszymon.reviewer`, account `anthropic-api-key`).
//!
//! The key never leaves Rust except as [`KeyStatus`] ("set" plus its last four characters), and
//! it is never logged or stored in SQLite. This module is deliberately thin and untested: it
//! needs the real Keychain.
//!
//! **When the Keychain is read** (story 203): reading the key needs the Keychain's permission,
//! which macOS asks for with a password prompt (again after every rebuild of the app: the
//! permission is tied to the build's signature). So whether a key is saved comes from the core's
//! record ([`Core::llm_key_record`]), written here when the key is saved or removed, and the key
//! itself is read only by an LLM call (Generate's estimate, a run, a follow-up) or "Test key".
//! Once read (or saved) it is kept in memory for the session, so it's asked for once.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use keyring::Entry;
use reviewer_core::{Core, ErrorMessage, LlmKeyRecord};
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

/// The key once read or saved this session; never written anywhere.
static SESSION_KEY: Mutex<Option<String>> = Mutex::new(None);

fn session_key() -> std::sync::MutexGuard<'static, Option<String>> {
    SESSION_KEY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The key: from memory, else from the Keychain (macOS may ask for permission here).
fn read() -> Result<Option<String>, ErrorMessage> {
    let mut kept = session_key();
    if let Some(key) = kept.as_ref() {
        return Ok(Some(key.clone()));
    }
    match entry()?.get_password() {
        Ok(key) => {
            *kept = Some(key.clone());
            Ok(Some(key))
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(keychain_error(error)),
    }
}

fn last4(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

fn record(core: &Core, key: Option<&str>) -> Result<(), ErrorMessage> {
    core.record_llm_key(&LlmKeyRecord {
        set: key.is_some(),
        last4: key.map(last4),
    })
    .map_err(ErrorMessage::from)
}

/// Whether a key is saved, and its last four characters: from the core's record, so this never
/// touches the Keychain's data (and never prompts). With no record yet (an app from before the
/// record), it looks at the Keychain item's attributes, which need no permission, and records
/// that.
pub fn status(core: &Core) -> Result<KeyStatus, ErrorMessage> {
    let record = match core.llm_key_record().map_err(ErrorMessage::from)? {
        Some(record) => record,
        None => {
            let record = LlmKeyRecord {
                set: key_saved(),
                last4: None,
            };
            core.record_llm_key(&record).map_err(ErrorMessage::from)?;
            record
        }
    };
    Ok(KeyStatus {
        set: record.set,
        last4: record.last4,
    })
}

/// Saves the key in the Keychain, records it and rebuilds the provider. The key is kept for the
/// session too, so using it doesn't ask for the Keychain's permission.
pub fn save(core: &Arc<Core>, key: &str) -> Result<KeyStatus, ErrorMessage> {
    let key = key.trim();
    if key.is_empty() {
        return Err(ErrorMessage::new(
            "invalid_llm_settings",
            "Paste your Anthropic API key first.",
        ));
    }
    entry()?.set_password(key).map_err(keychain_error)?;
    *session_key() = Some(key.to_owned());
    record(core, Some(key))?;
    apply_to_core(core)?;
    status(core)
}

/// Removes the key from the Keychain (and memory), records that and drops the provider.
pub fn delete(core: &Arc<Core>) -> Result<KeyStatus, ErrorMessage> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(keychain_error(error)),
    }
    *session_key() = None;
    record(core, None)?;
    apply_to_core(core)?;
    status(core)
}

/// Hands the core a provider when a key is recorded as saved, or clears it. The key itself is
/// read on the first LLM call, not here (see the module docs). Call at startup and whenever the
/// key or the pricing changes.
pub fn apply_to_core(core: &Arc<Core>) -> Result<(), ErrorMessage> {
    let provider = if status(core)?.set {
        let pricing = core.pricing_table().map_err(ErrorMessage::from)?;
        Some(
            Arc::new(KeychainProvider::new(pricing, Arc::downgrade(core)))
                as reviewer_core::SharedLlm,
        )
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
    /// To correct the record from what the Keychain holds (weak: the core holds this provider).
    core: Weak<Core>,
}

impl KeychainProvider {
    fn new(pricing: PricingTable, core: Weak<Core>) -> Self {
        KeychainProvider {
            pricing,
            provider: Mutex::new(None),
            core,
        }
    }

    /// Reads the key (macOS may ask for permission here) the first time; later calls reuse it.
    /// What it finds corrects the record: a key removed in Keychain Access is recorded as gone
    /// (Generate then hides), and an app from before the record learns the last four characters.
    fn get(&self) -> Result<Arc<AnthropicProvider>, LlmError> {
        let mut slot = self.provider.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(provider) = slot.as_ref() {
            return Ok(provider.clone());
        }
        let key = read().map_err(|error| LlmError::InvalidInput(error.message))?;
        if let Some(core) = self.core.upgrade() {
            let known = core.llm_key_record().ok().flatten();
            let found = LlmKeyRecord {
                set: key.is_some(),
                last4: key.as_deref().map(last4),
            };
            if known.as_ref() != Some(&found) {
                let _ = core.record_llm_key(&found);
            }
        }
        let key = key.ok_or_else(|| {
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
