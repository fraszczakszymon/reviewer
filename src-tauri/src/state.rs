//! The app's single [`Core`], opened lazily on first use.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use reviewer_core::{Core, CoreConfig, ErrorMessage, ToolEnv};

use crate::github_token;
use crate::llm_key;
use crate::shell_path;

pub struct AppState {
    data_dir: Result<PathBuf, String>,
    core: OnceLock<Result<Arc<Core>, ErrorMessage>>,
}

impl AppState {
    pub fn new(data_dir: Result<PathBuf, String>) -> Self {
        Self {
            data_dir,
            core: OnceLock::new(),
        }
    }

    /// The core, opening it on first use. Blocks while it opens, so call it off the main thread.
    /// A failure to open is remembered and returned to every command, so the UI can show it.
    pub fn core(&self) -> Result<Arc<Core>, ErrorMessage> {
        self.core.get_or_init(|| self.open()).clone()
    }

    fn open(&self) -> Result<Arc<Core>, ErrorMessage> {
        let data_dir = self.data_dir.clone().map_err(|error| {
            ErrorMessage::new(
                "startup",
                format!("Couldn't find the Application Support folder: {error}"),
            )
        })?;
        let tools = ToolEnv::with_path(shell_path::enriched_path());
        let core = Core::open(CoreConfig::new(data_dir).tools(tools))
            .map(Arc::new)
            .map_err(ErrorMessage::from)?;
        // The LLM provider, when a key is saved in the Keychain. The key itself is read on the
        // first LLM call, so a Keychain prompt never holds up opening the app. No key just means
        // no provider; Settings › LLM shows the state.
        let _ = llm_key::apply_to_core(&core);
        // Token mode (chosen in Settings › GitHub access) swaps the `gh` client for the Keychain
        // token's. In `gh` mode, the default client is already in place.
        if core.github_access().mode == reviewer_core::AccessMode::Pat {
            let _ = github_token::apply_stored_mode(&core);
        }
        Ok(core)
    }
}
