//! reviewer-structure — the M3 structure engine.
//!
//! Turns a PR's changed files into **nodes** (changed symbols, a file's module-level code, or
//! whole files, each with its change blocks), links them with dependency **edges**, places
//! them in **layers** from the repository's layer rules (or by graph depth), and orders them
//! for the top-to-bottom view and the depth rail.
//!
//! Pure and synchronous: the caller provides the changed files ([`ChangedFile`]) and a
//! [`SourceProvider`] for the rest of the repository at the revision. Start at
//! [`build_structure`].
//!
//! Precision is best-effort by design: resolution is syntactic (no type information), so
//! calls through instances (`calc.compute()`), dynamic imports and runtime indirection are not
//! seen. Path-based layer rules carry most of the ordering.

mod error;
mod graph;
mod input;
mod lang;
mod layers;
mod model;
mod nodes;
mod order;
mod resolve;
mod syntax;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use error::StructureError;
pub use input::{
    BlockId, ChangeBlock, ChangedFile, LineRange, MemorySource, SourceError, SourceProvider,
};
pub use layers::{LayerRule, LayerRules, Preset, RulesOrigin, detect_presets, module_of};
pub use model::{
    Direction, FileGroup, Hop, Layer, LayerPlacement, LayerRef, LineSpan, ModuleGroup, Node,
    NodeId, NodeKind, NodeLink, Side, Structure,
};

/// How to build a structure.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureOptions {
    /// The repository's layer rules; `None` detects the built-in presets from its paths.
    pub layer_rules: Option<LayerRules>,
    pub direction: Direction,
}

/// Builds the structure of a PR at a revision.
///
/// Deterministic: the same input always gives the same output, whatever the order of
/// `files`. Fails only when the source provider fails, a layer glob is invalid, or a path or
/// block id is listed twice.
pub fn build_structure<S: SourceProvider + ?Sized>(
    files: &[ChangedFile],
    source: &S,
    options: &StructureOptions,
) -> Result<Structure, StructureError> {
    validate(files)?;
    let mut paths = source.list_paths().map_err(StructureError::ListPaths)?;
    paths.extend(
        files
            .iter()
            .filter(|f| f.new_source.is_some())
            .map(|f| f.path.clone()),
    );
    let index = resolve::PathIndex::new(paths);

    let rules = match &options.layer_rules {
        Some(rules) => rules.clone(),
        None => LayerRules::detect(index.files()),
    };
    let matcher = rules.compile()?;

    let mut sorted: Vec<&ChangedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut drafts = Vec::new();
    let mut known = HashMap::new();
    for file in sorted {
        let file_nodes = nodes::file_nodes(file);
        known.insert(file.path.clone(), file_nodes.new_syntax);
        drafts.extend(file_nodes.nodes);
    }

    let resolver = resolve::Resolver::new(&index, source, known);
    let edges = graph::build_edges(&drafts, &resolver)?;
    Ok(order::arrange(
        drafts,
        edges,
        rules,
        &matcher,
        options.direction,
    ))
}

fn validate(files: &[ChangedFile]) -> Result<(), StructureError> {
    let mut paths = HashSet::new();
    let mut blocks = HashSet::new();
    for file in files {
        if !paths.insert(file.path.as_str()) {
            return Err(StructureError::DuplicateFile(file.path.clone()));
        }
        for block in &file.blocks {
            if !blocks.insert(block.id.as_str()) {
                return Err(StructureError::DuplicateBlock(block.id.clone()));
            }
        }
    }
    Ok(())
}
