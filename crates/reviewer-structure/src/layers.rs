//! Layer rules (`glob → layer name and rank`), the built-in presets and their detection, and
//! module grouping.

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::error::StructureError;

/// One layer: the globs that place files in it, its name and its rank.
///
/// Lower ranks are read first in "dependencies first" order, and a dependency from a layer to
/// a layer of higher rank is flagged as pointing the wrong way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerRule {
    pub name: String,
    pub rank: i32,
    /// Repository-relative globs (`*` stays within a path segment, `**` crosses segments,
    /// `{a,b}` alternates).
    pub globs: Vec<String>,
}

impl LayerRule {
    pub fn new(name: impl Into<String>, rank: i32, globs: &[&str]) -> Self {
        Self {
            name: name.into(),
            rank,
            globs: globs.iter().map(|g| g.to_string()).collect(),
        }
    }
}

/// A built-in rule set, detected from the repository's paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// `modules/<name>/{domain,application,infrastructure,presentation}`.
    PythonCleanArchitecture,
    /// `types|schemas → api|services → hooks|providers → components → routes`, at any depth.
    TsFrontend,
}

impl Preset {
    pub const ALL: [Preset; 2] = [Preset::PythonCleanArchitecture, Preset::TsFrontend];

    pub fn name(self) -> &'static str {
        match self {
            Preset::PythonCleanArchitecture => "Python clean architecture",
            Preset::TsFrontend => "TS frontend",
        }
    }

    /// The preset's rules, ranked from 0.
    pub fn rules(self) -> Vec<LayerRule> {
        match self {
            Preset::PythonCleanArchitecture => {
                ["domain", "application", "infrastructure", "presentation"]
                    .iter()
                    .zip(0..)
                    .map(|(layer, rank)| {
                        LayerRule::new(
                            *layer,
                            rank,
                            &[
                                &format!("**/modules/*/{layer}/**"),
                                &format!("**/modules/*/{layer}.py"),
                            ],
                        )
                    })
                    .collect()
            }
            Preset::TsFrontend => vec![
                LayerRule::new(
                    "types/schemas",
                    0,
                    &[
                        "**/types/**",
                        "**/schemas/**",
                        "**/{types,schemas}.{ts,tsx}",
                        "**/*.d.ts",
                    ],
                ),
                LayerRule::new("api/services", 1, &["**/api/**", "**/services/**"]),
                LayerRule::new("hooks/providers", 2, &["**/hooks/**", "**/providers/**"]),
                LayerRule::new("components", 3, &["**/components/**"]),
                LayerRule::new("routes", 4, &["**/routes/**"]),
            ],
        }
    }

    /// File extensions whose paths count when detecting this preset.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Preset::PythonCleanArchitecture => &["py", "pyi"],
            Preset::TsFrontend => &["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"],
        }
    }
}

/// Where a repository's layer rules came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RulesOrigin {
    /// Detected from the repository's paths; empty when no preset matched.
    Detected { presets: Vec<Preset> },
    /// Edited by the user.
    Custom,
}

/// A repository's layer rules.
///
/// A file goes to the first rule (in list order) with a matching glob; files matching no rule
/// are placed by graph depth. Rule order is match precedence, `rank` is reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerRules {
    pub origin: RulesOrigin,
    pub layers: Vec<LayerRule>,
}

impl LayerRules {
    /// User-edited rules.
    pub fn custom(layers: Vec<LayerRule>) -> Self {
        Self {
            origin: RulesOrigin::Custom,
            layers,
        }
    }

    /// The rules of the given presets, in order, with ranks offset so each preset's layers
    /// follow the previous preset's.
    pub fn from_presets(presets: &[Preset]) -> Self {
        let mut layers = Vec::new();
        let mut offset = 0;
        for preset in presets {
            let rules = preset.rules();
            let next = offset + rules.iter().map(|r| r.rank + 1).max().unwrap_or(0);
            layers.extend(rules.into_iter().map(|r| LayerRule {
                rank: r.rank + offset,
                ..r
            }));
            offset = next;
        }
        Self {
            origin: RulesOrigin::Detected {
                presets: presets.to_vec(),
            },
            layers,
        }
    }

    /// Detects the presets that fit the repository's paths ("Reset to preset" in settings).
    pub fn detect<I, P>(paths: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<str>,
    {
        Self::from_presets(&detect_presets(paths))
    }

    /// For each path, the index (in list order) of the first layer with a matching glob, or
    /// `None` when no rule matches (such files are placed by dependency depth). Fails on an
    /// invalid glob.
    pub fn assign<I, P>(&self, paths: I) -> Result<Vec<Option<usize>>, StructureError>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<str>,
    {
        let matcher = self.compile()?;
        Ok(paths
            .into_iter()
            .map(|path| matcher.rule_for(path.as_ref()))
            .collect())
    }

    pub(crate) fn compile(&self) -> Result<LayerMatcher, StructureError> {
        let sets = self
            .layers
            .iter()
            .map(|rule| compile_globs(&rule.name, &rule.globs))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(LayerMatcher { sets })
    }
}

/// Presets whose layout appears in `paths`: at least two of a preset's layers must be present
/// among files of its language, so a stray `api/` folder doesn't trigger the TS preset.
pub fn detect_presets<I, P>(paths: I) -> Vec<Preset>
where
    I: IntoIterator<Item = P>,
    P: AsRef<str>,
{
    let matchers: Vec<(Preset, Vec<GlobSet>)> = Preset::ALL
        .iter()
        .filter_map(|preset| {
            let sets = preset
                .rules()
                .iter()
                .map(|rule| compile_globs(&rule.name, &rule.globs))
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some((*preset, sets))
        })
        .collect();
    let mut seen: Vec<std::collections::BTreeSet<usize>> = vec![Default::default(); matchers.len()];
    for path in paths {
        let path = path.as_ref();
        if path.split('/').any(|seg| seg == "node_modules") {
            continue;
        }
        let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        for (i, (preset, sets)) in matchers.iter().enumerate() {
            if preset.extensions().contains(&ext)
                && let Some(layer) = sets.iter().position(|s| s.is_match(path))
            {
                seen[i].insert(layer);
            }
        }
    }
    matchers
        .iter()
        .zip(seen)
        .filter(|(_, layers)| layers.len() >= 2)
        .map(|((preset, _), _)| *preset)
        .collect()
}

fn compile_globs(layer: &str, globs: &[String]) -> Result<GlobSet, StructureError> {
    let mut builder = GlobSetBuilder::new();
    for glob in globs {
        let compiled = GlobBuilder::new(glob)
            .literal_separator(true)
            .build()
            .map_err(|e| StructureError::InvalidGlob {
                layer: layer.into(),
                glob: glob.clone(),
                message: e.kind().to_string(),
            })?;
        builder.add(compiled);
    }
    builder.build().map_err(|e| StructureError::InvalidGlob {
        layer: layer.into(),
        glob: globs.join(", "),
        message: e.kind().to_string(),
    })
}

pub(crate) struct LayerMatcher {
    sets: Vec<GlobSet>,
}

impl LayerMatcher {
    /// Index of the first rule matching `path`.
    pub(crate) fn rule_for(&self, path: &str) -> Option<usize> {
        self.sets.iter().position(|s| s.is_match(path))
    }
}

/// The module a file is grouped under within a layer: the segment after the first
/// `modules/`, `packages/`, `apps/` or `libs/` directory (the Python module, or the TS package
/// or app); otherwise the top-level directory, or `(root)` for files at the root.
pub fn module_of(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    let dirs = &segments[..segments.len().saturating_sub(1)];
    for (i, seg) in dirs.iter().enumerate() {
        if matches!(*seg, "modules" | "packages" | "apps" | "libs")
            && let Some(name) = dirs.get(i + 1)
        {
            return (*name).to_string();
        }
    }
    dirs.first()
        .map(|d| (*d).to_string())
        .unwrap_or_else(|| "(root)".to_string())
}
