//! Per-repository layer rules (spec: Structure engine › layers; user story 94).
//!
//! A repository never configured has no stored rules and uses the **detected preset**: the
//! structure engine detects it from the revision's paths. Editing stores an ordered list of
//! layers (name, globs, priority). List order is reading order, so a layer's rank is its index,
//! and match precedence: a file goes to the first *priority* layer with a matching glob, else to
//! the first other layer with one; a layer with the glob `**` takes only what nothing else
//! matched (see `reviewer_structure::LayerRules`).
//!
//! The rules are part of the structure cache key ([`Core::structure_at`] fingerprints them), so
//! saving or resetting them makes the next `pr_structure` rebuild; nothing is invalidated by hand.

mod store;

use reviewer_structure as engine;
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::git_store_failure;
use crate::registry::RepositoryId;

/// One layer as edited in settings: a name, its globs, and whether it claims its files before
/// the layers above it (tests, docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerEntry {
    pub name: String,
    pub globs: Vec<String>,
    /// Rules saved before priority existed read as `false`.
    #[serde(default)]
    pub priority: bool,
}

/// The rules in use for a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerRulesView {
    /// Top = read first when reading dependencies first.
    pub layers: Vec<LayerEntry>,
    /// `true` when the rules were edited; `false` when they are the detected preset.
    pub customised: bool,
    /// The detected preset's name ("Python clean architecture"); `None` when none was detected
    /// (no followed PR to detect from, or an unrecognised layout). Also set when customised, to
    /// what "Reset to preset" would restore.
    pub preset: Option<String>,
}

/// One changed file and the layer the rules place it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerFile {
    pub path: String,
    /// `None`: no rule matches, so the file goes to the final "other" layer.
    pub layer: Option<String>,
}

fn clean(layers: Vec<LayerEntry>) -> Result<Vec<LayerEntry>> {
    let mut out: Vec<LayerEntry> = Vec::with_capacity(layers.len());
    for layer in layers {
        let name = layer.name.trim().to_owned();
        let mut globs: Vec<String> = Vec::new();
        for glob in layer.globs {
            let glob = glob.trim().to_owned();
            if !glob.is_empty() && !globs.contains(&glob) {
                globs.push(glob);
            }
        }
        if name.is_empty() {
            return Err(CoreError::InvalidLayerRules {
                message: "Every layer needs a name.".into(),
            });
        }
        if out.iter().any(|l| l.name == name) {
            return Err(CoreError::InvalidLayerRules {
                message: format!("Two layers are called \"{name}\"; layer names must be unique."),
            });
        }
        out.push(LayerEntry {
            name,
            globs,
            priority: layer.priority,
        });
    }
    Ok(out)
}

fn to_rules(layers: &[LayerEntry]) -> engine::LayerRules {
    engine::LayerRules::custom(
        layers
            .iter()
            .zip(0..)
            .map(|(layer, rank)| engine::LayerRule {
                name: layer.name.clone(),
                rank,
                globs: layer.globs.clone(),
                priority: layer.priority,
            })
            .collect(),
    )
}

/// Normalises and validates edited layers (compiling every glob).
fn validated(layers: Vec<LayerEntry>) -> Result<Vec<LayerEntry>> {
    let layers = clean(layers)?;
    to_rules(&layers)
        .assign(std::iter::empty::<&str>())
        .map_err(|error| CoreError::InvalidLayerRules {
            message: match error {
                engine::StructureError::InvalidGlob {
                    layer,
                    glob,
                    message,
                } => format!("Invalid glob \"{glob}\" in layer \"{layer}\": {message}"),
                other => other.to_string(),
            },
        })?;
    Ok(layers)
}

fn entries(rules: &engine::LayerRules) -> Vec<LayerEntry> {
    let mut layers: Vec<&engine::LayerRule> = rules.layers.iter().collect();
    layers.sort_by_key(|l| l.rank); // stable: list order breaks ties
    layers
        .into_iter()
        .map(|l| LayerEntry {
            name: l.name.clone(),
            globs: l.globs.clone(),
            priority: l.priority,
        })
        .collect()
}

fn preset_name(rules: &engine::LayerRules) -> Option<String> {
    match &rules.origin {
        engine::RulesOrigin::Detected { presets } if !presets.is_empty() => Some(
            presets
                .iter()
                .map(|p| p.name())
                .collect::<Vec<_>>()
                .join(" + "),
        ),
        _ => None,
    }
}

impl Core {
    /// The rules in use: the stored ones, or the detected preset.
    pub fn layer_rules_view(&self, repository_id: RepositoryId) -> Result<LayerRulesView> {
        self.repository(repository_id)?;
        let stored = self.stored_layers(repository_id)?;
        let detected = self.detected_layer_rules(repository_id, None)?;
        Ok(match stored {
            Some(layers) => LayerRulesView {
                layers,
                customised: true,
                preset: preset_name(&detected),
            },
            None => LayerRulesView {
                layers: entries(&detected),
                customised: false,
                preset: preset_name(&detected),
            },
        })
    }

    /// Stores edited rules (list order = reading order). Invalid globs, blank or duplicate
    /// layer names are refused with a message naming the layer and glob. Open Layers
    /// views rebuild on their next load: the rules are part of the structure cache key.
    pub fn set_layer_rules(
        &self,
        repository_id: RepositoryId,
        layers: Vec<LayerEntry>,
    ) -> Result<LayerRulesView> {
        self.repository(repository_id)?;
        let layers = validated(layers)?;
        self.store
            .with(|conn| store::save(conn, repository_id, Some(&layers)))?;
        self.layer_rules_view(repository_id)
    }

    /// Back to the detected preset, with no stored configuration.
    pub fn reset_layer_rules(&self, repository_id: RepositoryId) -> Result<LayerRulesView> {
        self.repository(repository_id)?;
        self.store
            .with(|conn| store::save(conn, repository_id, None))?;
        self.layer_rules_view(repository_id)
    }

    /// The rules the structure engine uses: stored ones, or `None` for the detected preset.
    pub(crate) fn layer_rules(
        &self,
        repository_id: RepositoryId,
    ) -> Result<Option<engine::LayerRules>> {
        Ok(self
            .stored_layers(repository_id)?
            .map(|layers| to_rules(&layers)))
    }

    fn stored_layers(&self, repository_id: RepositoryId) -> Result<Option<Vec<LayerEntry>>> {
        self.store.with(|conn| store::load(conn, repository_id))
    }

    /// The preset detected from the paths of a followed PR's head: the given one, or the
    /// repository's most recently numbered followed PR. Empty when there is nothing to read.
    fn detected_layer_rules(
        &self,
        repository_id: RepositoryId,
        number: Option<u64>,
    ) -> Result<engine::LayerRules> {
        let number = match number {
            Some(number) => Some(number),
            None => self
                .list_followed_pull_requests()?
                .iter()
                .filter(|pr| pr.repository_id == repository_id)
                .map(|pr| pr.number)
                .max(),
        };
        let Some(number) = number else {
            return Ok(engine::LayerRules::from_presets(&[]));
        };
        let repository = self.repository(repository_id)?;
        let revision = self.pinned_revision(repository_id, number)?;
        let repo = self.open_git_repo_of(&repository)?;
        let paths = repo
            .list_files(&revision.head)
            .map_err(|error| git_store_failure(&repository, error))?;
        Ok(engine::LayerRules::detect(paths))
    }

    /// Which layer each changed file of a followed PR's pinned revision lands in, under the
    /// saved rules or, to preview an edit, under `layers` instead.
    pub fn layer_preview(
        &self,
        repository_id: RepositoryId,
        number: u64,
        layers: Option<Vec<LayerEntry>>,
    ) -> Result<Vec<LayerFile>> {
        let repository = self.repository(repository_id)?;
        let revision = self.pinned_revision(repository_id, number)?;
        let layers = match layers {
            Some(layers) => Some(validated(layers)?),
            None => self.stored_layers(repository_id)?,
        };
        let rules = match layers {
            Some(layers) => to_rules(&layers),
            None => self.detected_layer_rules(repository_id, Some(number))?,
        };
        let repo = self.open_git_repo_of(&repository)?;
        let mut paths = repo
            .changed_paths(&revision.merge_base, &revision.head)
            .map_err(|error| git_store_failure(&repository, error))?;
        paths.sort();
        let assigned = rules
            .assign(&paths)
            .map_err(|error| CoreError::InvalidLayerRules {
                message: error.to_string(),
            })?;
        Ok(paths
            .into_iter()
            .zip(assigned)
            .map(|(path, index)| LayerFile {
                path,
                layer: index.map(|i| rules.layers[i].name.clone()),
            })
            .collect())
    }
}
