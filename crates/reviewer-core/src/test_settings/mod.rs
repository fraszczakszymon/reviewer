//! Per-repository test-file globs (spec: Structure engine › roles; user story 160): the only
//! per-repository input of the Guided flow besides noise. The engine recognises tests in the
//! common ecosystems by itself ([`reviewer_structure::BUILT_IN_TEST_GLOBS`]); a repository adds
//! its own conventions here (a `seed/**` folder of factories, say). Empty by default.
//!
//! The globs are part of the structure cache key ([`Core::structure_at`] fingerprints them), so
//! saving them makes the next `pr_structure` rebuild.

mod store;

use reviewer_structure as engine;
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// A repository's test-file globs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSettings {
    /// Extra globs that mark test files (tests, fakes, fixtures, factories).
    pub globs: Vec<String>,
    /// The built-in globs, for display. Ignored when setting.
    #[serde(default)]
    pub default_globs: Vec<String>,
}

impl TestSettings {
    fn with_defaults(mut self) -> Self {
        self.default_globs = engine::BUILT_IN_TEST_GLOBS
            .iter()
            .map(|g| (*g).to_owned())
            .collect();
        self
    }
}

/// Trimmed, deduplicated, validated globs.
fn validated(globs: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for glob in globs {
        let glob = glob.trim().to_owned();
        if !glob.is_empty() && !out.contains(&glob) {
            out.push(glob);
        }
    }
    engine::TestMatcher::new(&out).map_err(|error| CoreError::InvalidTestGlobs {
        message: match error {
            engine::StructureError::InvalidGlob { glob, message } => {
                format!("Invalid glob \"{glob}\": {message}")
            }
            other => other.to_string(),
        },
    })?;
    Ok(out)
}

impl Core {
    /// The repository's test-file globs and the built-in ones.
    pub fn test_settings(&self, repository_id: RepositoryId) -> Result<TestSettings> {
        self.repository(repository_id)?;
        Ok(TestSettings {
            globs: self.test_globs(repository_id)?,
            default_globs: Vec::new(),
        }
        .with_defaults())
    }

    /// Replaces the repository's extra test-file globs (blank and duplicate ones dropped). An
    /// invalid glob is refused and nothing is saved. Open Guided views rebuild on their next
    /// load.
    pub fn set_test_settings(
        &self,
        repository_id: RepositoryId,
        globs: Vec<String>,
    ) -> Result<TestSettings> {
        self.repository(repository_id)?;
        let globs = validated(globs)?;
        self.store
            .with(|conn| store::save(conn, repository_id, &globs))?;
        Ok(TestSettings {
            globs,
            default_globs: Vec::new(),
        }
        .with_defaults())
    }

    /// The repository's extra test-file globs; empty when never set.
    pub(crate) fn test_globs(&self, repository_id: RepositoryId) -> Result<Vec<String>> {
        self.store.with(|conn| store::load(conn, repository_id))
    }
}
