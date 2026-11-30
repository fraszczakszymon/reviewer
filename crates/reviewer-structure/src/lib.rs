//! reviewer-structure — the M3 structure engine behind the Guided view.
//!
//! Turns a PR's changed files into **nodes** (changed or deleted symbols, a file's
//! module-level code, or whole files, each with its change blocks), links them with
//! dependency **edges** the parser can prove (references, containment, inheritance, and the
//! old side's references to deleted code), and arranges them into the **Guided flow**: intro,
//! new concepts, threads, adoption groups, removals, wiring, resources, file-level changes,
//! tests and noise (see `flow.rs`). Fully generic: no layer rules or naming conventions; the
//! only input besides the code is the repository's extra test-file globs.
//!
//! Pure and synchronous: the caller provides the changed files ([`ChangedFile`]) and
//! [`SourceProvider`]s for the rest of the repository at the revision and, optionally, at the
//! base. Start at [`build_structure`].
//!
//! Python, TypeScript/TSX, JavaScript, Go, Java, Kotlin, C# and PHP are parsed (`syntax`, with
//! each language's imports, packages or namespaces resolved in `resolve`); files in other
//! languages are whole-file nodes.
//!
//! Precision is best-effort by design: resolution is syntactic (no type information), so
//! calls through instances (`calc.compute()`), dynamic imports and runtime indirection are not
//! seen; such code ends up in one-step threads.

mod definitions;
mod error;
mod flow;
mod graph;
mod input;
mod lang;
mod model;
mod nodes;
mod order;
mod paths;
mod resolve;
mod syntax;
mod tags;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use definitions::{
    DEFINITIONS_VERSION, Definition, DefinitionKind, definitions, indexes as indexes_definitions,
};
pub use error::StructureError;
pub use input::{
    BlockId, ChangeBlock, ChangedFile, LineRange, MemorySource, SourceError, SourceProvider,
};
pub use model::{
    Direction, FileGroup, Hop, LineSpan, LinkKind, ModuleGroup, Node, NodeId, NodeKind, NodeLink,
    Section, SectionKind, SectionRef, Side, Structure,
};
pub use paths::{BUILT_IN_TEST_GLOBS, TestMatcher, is_doc, module_of};

/// How to build a structure.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureOptions {
    /// The repository's test-file globs, on top of [`BUILT_IN_TEST_GLOBS`].
    pub test_globs: Vec<String>,
    pub direction: Direction,
}

/// Builds the Guided flow of a PR at a revision.
///
/// `source` reads the repository at the revision under review; `base`, when given, reads it
/// at the base (merge base), so deleted code gets its old-side edges (who used it before).
/// Deterministic: the same input always gives the same output, whatever the order of `files`.
/// Fails only when a source provider fails, a test glob is invalid, or a path or block id is
/// listed twice.
pub fn build_structure<S: SourceProvider + ?Sized>(
    files: &[ChangedFile],
    source: &S,
    base: Option<&S>,
    options: &StructureOptions,
) -> Result<Structure, StructureError> {
    validate(files)?;
    let tests = TestMatcher::new(&options.test_globs)?;
    let mut paths = source.list_paths().map_err(StructureError::ListPaths)?;
    paths.extend(
        files
            .iter()
            .filter(|f| f.new_source.is_some())
            .map(|f| f.path.clone()),
    );
    let index = resolve::PathIndex::new(paths);
    let old_index = match base {
        Some(base) => Some(resolve::PathIndex::new(
            base.list_paths().map_err(StructureError::ListPaths)?,
        )),
        None => None,
    };

    let mut sorted: Vec<&ChangedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut drafts = Vec::new();
    let mut known = HashMap::new();
    let mut known_old = HashMap::new();
    for file in sorted {
        let file_nodes = nodes::file_nodes(file);
        known.insert(file.path.clone(), file_nodes.new_syntax);
        known_old.insert(file.path.clone(), file_nodes.old_syntax);
        drafts.extend(file_nodes.nodes);
    }

    let resolver = resolve::Resolver::new(&index, source, known);
    let old_resolver = match (base, &old_index) {
        (Some(base), Some(old_index)) => Some(resolve::Resolver::new(old_index, base, known_old)),
        _ => None,
    };
    let edges = graph::build_edges(&drafts, &resolver, old_resolver.as_ref())?;
    let adopted = graph::adopted_targets(&drafts, &resolver, old_resolver.as_ref())?;
    Ok(flow::arrange(
        drafts,
        edges,
        adopted,
        &tests,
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
