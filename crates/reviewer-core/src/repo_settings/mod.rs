//! Per-repository settings (spec: Repository registry › per-repository settings).
//!
//! Today: **noise files**. A repository can add its own noise patterns and list patterns that
//! are never noise; both are empty by default, so the built-in patterns and `.gitattributes`
//! apply with no configuration. [`Core::noise_rules`] builds the repository's rules and is the
//! only way the rest of the core gets them (diffs, review state, the revision banner).
//!
//! Changing the rules changes which files are collapsed noise files, and a noise file is one
//! change block with a different identity than the blocks of its hunks. So changing the rules
//! changes block identities: the cached diffs are keyed on the rules' fingerprint and are
//! recomputed, and blocks applied under the old rules no longer match. That is expected.

mod store;

use reviewer_git::{DEFAULT_NOISE_PATTERNS, NoiseReason, NoiseRules};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::Result;
use crate::follow::git_store_failure;
use crate::registry::RepositoryId;

/// A repository's editable noise settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoiseSettings {
    /// Extra globs that make a file noise, on top of the defaults.
    pub patterns: Vec<String>,
    /// Globs that force a file not to be noise (they beat the defaults, `.gitattributes` and
    /// your own patterns).
    pub opt_outs: Vec<String>,
    /// The built-in patterns, for display. Ignored when setting.
    #[serde(default)]
    pub default_patterns: Vec<String>,
}

impl NoiseSettings {
    fn normalized(self) -> Self {
        fn clean(list: Vec<String>) -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            for pattern in list {
                let pattern = pattern.trim().to_owned();
                if !pattern.is_empty() && !out.contains(&pattern) {
                    out.push(pattern);
                }
            }
            out
        }
        NoiseSettings {
            patterns: clean(self.patterns),
            opt_outs: clean(self.opt_outs),
            default_patterns: Vec::new(),
        }
    }

    fn rules(&self) -> NoiseRules {
        NoiseRules::default()
            .with_extra_patterns(self.patterns.iter().cloned())
            .with_opt_outs(self.opt_outs.iter().cloned())
    }

    fn with_defaults(mut self) -> Self {
        self.default_patterns = DEFAULT_NOISE_PATTERNS
            .iter()
            .map(|p| (*p).to_owned())
            .collect();
        self
    }
}

/// Why a file is (or is not) noise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "pattern")]
pub enum NoiseSource {
    /// `.gitattributes` marks it `linguist-generated`.
    Generated,
    /// `.gitattributes` disables its diff (`-diff`).
    DiffDisabled,
    /// A built-in pattern.
    DefaultPattern(String),
    /// One of the repository's own patterns.
    YourPattern(String),
    /// Never noise, though a pattern may match it.
    Migration,
    /// Never noise, because one of your "never noise" patterns matches it.
    OptedOut(String),
}

/// One changed file of a PR and whether it is noise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoiseFile {
    pub path: String,
    /// `None`: reviewed normally. Otherwise why it is noise.
    pub noise: Option<NoiseSource>,
    /// `Some` when the file is not noise although it would otherwise be (a migration or an
    /// opt-out), so the preview can explain why it isn't collapsed.
    pub never_noise: Option<NoiseSource>,
}

impl Core {
    /// The repository's noise settings; empty lists when never changed.
    pub fn noise_settings(&self, repository_id: RepositoryId) -> Result<NoiseSettings> {
        self.repository(repository_id)?;
        Ok(self.stored_noise_settings(repository_id)?.with_defaults())
    }

    /// Replaces the repository's noise settings (blank and duplicate patterns are dropped).
    /// Open PRs pick the change up on their next diff load: cached diffs are keyed on the rules.
    pub fn set_noise_settings(
        &self,
        repository_id: RepositoryId,
        settings: NoiseSettings,
    ) -> Result<NoiseSettings> {
        self.repository(repository_id)?;
        let settings = settings.normalized();
        self.store
            .with(|conn| store::save(conn, repository_id, &settings))?;
        Ok(settings.with_defaults())
    }

    /// Back to the defaults: no extra patterns, no opt-outs.
    pub fn reset_noise_settings(&self, repository_id: RepositoryId) -> Result<NoiseSettings> {
        self.set_noise_settings(repository_id, NoiseSettings::default())
    }

    /// The repository's noise rules: the defaults plus its settings. Everything that classifies
    /// noise (diffs, review state, banner counts) goes through here.
    pub(crate) fn noise_rules(&self, repository_id: RepositoryId) -> Result<NoiseRules> {
        Ok(self.stored_noise_settings(repository_id)?.rules())
    }

    fn stored_noise_settings(&self, repository_id: RepositoryId) -> Result<NoiseSettings> {
        Ok(self
            .store
            .with(|conn| store::load(conn, repository_id))?
            .unwrap_or_default())
    }

    /// Which changed files of a followed PR's pinned revision are noise, and why, under the
    /// repository's saved settings or, to preview an edit, under `settings` instead.
    pub fn noise_preview(
        &self,
        repository_id: RepositoryId,
        number: u64,
        settings: Option<NoiseSettings>,
    ) -> Result<Vec<NoiseFile>> {
        let repository = self.repository(repository_id)?;
        let revision = self.pinned_revision(repository_id, number)?;
        let settings = match settings {
            Some(settings) => settings.normalized(),
            None => self.stored_noise_settings(repository_id)?,
        };
        let rules = settings.rules();
        // The same rules without the opt-outs, to explain files kept out of noise.
        let without_opt_outs =
            NoiseRules::default().with_extra_patterns(settings.patterns.iter().cloned());
        let repo = self.open_git_repo_of(&repository)?;
        let failure = |error| git_store_failure(&repository, error);
        let paths = repo
            .changed_paths(&revision.merge_base, &revision.head)
            .map_err(failure)?;
        let attributes = repo
            .noise_attributes(&revision.head, &paths)
            .map_err(failure)?;
        let is_default = |pattern: &str| DEFAULT_NOISE_PATTERNS.contains(&pattern);
        let mut files: Vec<NoiseFile> = paths
            .iter()
            .map(|path| {
                let attrs = attributes.get(path).copied().unwrap_or_default();
                let noise = rules.classify(path, attrs).map(|reason| match reason {
                    NoiseReason::Generated => NoiseSource::Generated,
                    NoiseReason::DiffDisabled => NoiseSource::DiffDisabled,
                    NoiseReason::Pattern(p) if is_default(&p) => NoiseSource::DefaultPattern(p),
                    NoiseReason::Pattern(p) => NoiseSource::YourPattern(p),
                });
                let never_noise = if noise.is_some() {
                    None
                } else if reviewer_git::is_migration(path) {
                    // Only worth saying when something would have made it noise.
                    NoiseRules::default()
                        .with_extra_patterns(settings.patterns.iter().cloned())
                        .matching_pattern(path)
                        .map(|_| NoiseSource::Migration)
                } else {
                    rules
                        .opt_outs()
                        .iter()
                        .find(|p| reviewer_git::glob_match(p.trim(), path))
                        .filter(|_| without_opt_outs.classify(path, attrs).is_some())
                        .map(|p| NoiseSource::OptedOut(p.clone()))
                };
                NoiseFile {
                    path: path.clone(),
                    noise,
                    never_noise,
                }
            })
            .collect();
        files.sort_by(|a, b| (a.noise.is_none(), &a.path).cmp(&(b.noise.is_none(), &b.path)));
        Ok(files)
    }
}
