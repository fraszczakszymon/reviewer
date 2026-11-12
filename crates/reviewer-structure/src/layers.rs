//! Layer rules (`glob → layer name and rank`), the built-in presets and their detection, and
//! module grouping.

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::error::StructureError;

/// One layer: the globs that place files in it, its name and its rank.
///
/// Lower ranks are read first in "dependencies first" order, and a dependency from a layer to
/// a layer of higher rank is flagged as pointing the wrong way, unless either layer is a
/// catch-all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerRule {
    pub name: String,
    pub rank: i32,
    /// Repository-relative globs (`*` stays within a path segment, `**` crosses segments,
    /// `{a,b}` alternates). A layer with the glob `**` is a **catch-all**: it takes only the
    /// files no other layer matches, wherever it sits in the list.
    pub globs: Vec<String>,
    /// Claims its files before the layers listed above it: a file goes to the first priority
    /// layer with a matching glob, else to the first other layer with one. Tests and docs use
    /// it, so `modules/x/domain/tests/test_a.py` lands in tests while tests are still read last.
    #[serde(default, skip_serializing_if = "is_false")]
    pub priority: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl LayerRule {
    pub fn new(name: impl Into<String>, rank: i32, globs: &[&str]) -> Self {
        Self {
            name: name.into(),
            rank,
            globs: globs.iter().map(|g| g.to_string()).collect(),
            priority: false,
        }
    }

    /// The same rule, claiming its files first (see [`LayerRule::priority`]).
    pub fn with_priority(self) -> Self {
        Self {
            priority: true,
            ..self
        }
    }

    /// Takes only what no other layer matches, and is exempt from the wrong-direction check
    /// (like files matching no layer at all).
    pub fn is_catch_all(&self) -> bool {
        self.globs.iter().any(|glob| glob == "**")
    }
}

/// Docs, read first: an ADR or a context document is the best introduction to a change.
fn docs_rule(rank: i32) -> LayerRule {
    LayerRule::new("docs", rank, &["**/*.{md,mdx,rst,adoc}", "**/docs/**"]).with_priority()
}

/// Tests, fixtures and seed data, read last, wherever they sit (also inside a layer's folder).
fn tests_rule(rank: i32) -> LayerRule {
    LayerRule::new(
        "tests",
        rank,
        &[
            "**/tests/**",
            "**/test/**",
            "**/__tests__/**",
            "**/__mocks__/**",
            "**/fixtures/**",
            "**/{seed,seeds}/**",
            "**/test_*.py",
            "**/*_test.py",
            "**/conftest.py",
            "**/*.{test,spec}.{ts,tsx,js,jsx,mts,cts,mjs,cjs}",
        ],
    )
    .with_priority()
}

/// Everything no other layer matches, read after the code layers and before tests.
fn other_rule(rank: i32) -> LayerRule {
    LayerRule::new("other", rank, &["**"])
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

    /// The preset's own layers, ranked from 0: the code's architecture, also what detection
    /// looks for. [`LayerRules::from_presets`] adds the shared docs, other and tests layers.
    pub fn rules(self) -> Vec<LayerRule> {
        match self {
            Preset::PythonCleanArchitecture => {
                ["domain", "application", "infrastructure", "presentation"]
                    .iter()
                    .zip(0..)
                    .map(|(layer, rank)| {
                        let folder = format!("**/modules/*/{layer}/**");
                        let file = format!("**/modules/*/{layer}.py");
                        let mut globs = vec![folder.as_str(), file.as_str()];
                        if *layer == "presentation" {
                            // Translation catalogs are UI text.
                            globs.push("**/i18n/**");
                        }
                        LayerRule::new(*layer, rank, &globs)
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
/// A file goes to the first priority rule (in list order) with a matching glob, else the first
/// other non-catch-all rule, else a catch-all (`**`); files matching no rule at all go to a
/// final "other" layer. `rank` is reading order.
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

    /// Docs first, then the given presets' layers in order (ranks offset so each preset's
    /// layers follow the previous preset's), then other (catch-all) and tests. With no preset,
    /// just docs, other and tests.
    pub fn from_presets(presets: &[Preset]) -> Self {
        let mut layers = vec![docs_rule(0)];
        let mut offset = 1;
        for preset in presets {
            let rules = preset.rules();
            let next = offset + rules.iter().map(|r| r.rank + 1).max().unwrap_or(0);
            layers.extend(rules.into_iter().map(|r| LayerRule {
                rank: r.rank + offset,
                ..r
            }));
            offset = next;
        }
        layers.push(other_rule(offset));
        layers.push(tests_rule(offset + 1));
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

    /// For each path, the index (in list order) of the layer it goes to (see [`LayerRules`]),
    /// or `None` when no rule matches (such files go to the final "other" layer). Fails on an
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
        // Matching passes: priority layers, then the rest, then catch-alls; list order within.
        let pass = |rule: &LayerRule| match (rule.is_catch_all(), rule.priority) {
            (true, _) => 2,
            (false, true) => 0,
            (false, false) => 1,
        };
        let mut order: Vec<usize> = (0..self.layers.len()).collect();
        order.sort_by_key(|&i| pass(&self.layers[i])); // stable: list order within a pass
        Ok(LayerMatcher { sets, order })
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
    /// Rule indices in matching order (see [`LayerRules`]).
    order: Vec<usize>,
}

impl LayerMatcher {
    /// Index (in list order) of the rule `path` goes to.
    pub(crate) fn rule_for(&self, path: &str) -> Option<usize> {
        self.order.iter().copied().find(|&i| self.sets[i].is_match(path))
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
