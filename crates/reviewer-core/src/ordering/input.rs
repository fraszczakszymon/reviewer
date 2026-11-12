//! The adapter from a revision's structure to the ordering run's input: every node of the
//! Guided flow (dependencies first) with the diff of its display hunks, its section and module,
//! and its dependency edges. Noise files are left out entirely.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use reviewer_git as git;
use reviewer_llm::{LayerInput, NodeInput, OrderingInput};
use reviewer_structure::{Node, SectionKind};
use sha2::{Digest, Sha256};

use crate::structure::PrStructure;

/// A node of the current structure, as orderings see it: its block identities (sorted) and
/// whether it is a noise file (never sent, never ordered).
#[derive(Debug, Clone)]
pub(super) struct CurrentNode {
    pub id: String,
    pub blocks: Vec<String>,
    pub noise: bool,
}

/// Every node of the structure in reading order, with its noise flag.
pub(super) fn current_nodes(built: &PrStructure, diff: &git::Diff) -> Vec<CurrentNode> {
    built
        .structure
        .nodes()
        .map(|node| {
            let mut blocks = node.blocks.clone();
            blocks.sort();
            CurrentNode {
                id: node.id.clone(),
                blocks,
                noise: is_noise(node, built, diff),
            }
        })
        .collect()
}

/// The fingerprint of what an ordering run sends: node ids and their block identities.
pub(super) fn fingerprint<'a>(nodes: impl Iterator<Item = &'a CurrentNode>) -> String {
    let mut lines: Vec<String> = nodes
        .filter(|n| !n.noise)
        .map(|n| format!("{}\t{}", n.id, n.blocks.join(",")))
        .collect();
    lines.sort();
    let mut hasher = Sha256::new();
    for line in &lines {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// Node id → block identities of the nodes that are sent.
pub(super) fn node_blocks(nodes: &[CurrentNode]) -> BTreeMap<String, Vec<String>> {
    nodes
        .iter()
        .filter(|n| !n.noise)
        .map(|n| (n.id.clone(), n.blocks.clone()))
        .collect()
}

/// The ordering run's input for a structure built dependencies first.
pub(super) fn build(
    title: &str,
    body: &str,
    built: &PrStructure,
    diff: &git::Diff,
) -> OrderingInput {
    let structure = &built.structure;
    let layers = structure
        .sections
        .iter()
        .filter(|section| section.kind != SectionKind::Noise)
        .map(|section| LayerInput {
            name: section.name.clone(),
            description: Some(section_description(section.kind).into()),
        })
        .collect();

    let mut noise_paths = BTreeSet::new();
    let mut noise_ids = HashSet::new();
    for node in structure.nodes() {
        if is_noise(node, built, diff) {
            noise_paths.insert(node.path.clone());
            noise_ids.insert(node.id.as_str());
        }
    }

    let mut nodes = Vec::new();
    for section in &structure.sections {
        for module in &section.modules {
            for file in &module.files {
                for node in &file.nodes {
                    if noise_ids.contains(node.id.as_str()) {
                        continue;
                    }
                    let links = |links: &[reviewer_structure::NodeLink]| {
                        links
                            .iter()
                            .map(|link| link.node.clone())
                            .filter(|id| !noise_ids.contains(id.as_str()))
                            .collect::<Vec<_>>()
                    };
                    nodes.push(NodeInput {
                        id: node.id.clone(),
                        kind: node.kind.as_str().to_string(),
                        symbol: node.symbol.clone(),
                        path: node.path.clone(),
                        layer: section.name.clone(),
                        module: Some(module.name.clone()),
                        diff: node_diff(node, built, diff),
                        depends_on: links(&node.depends_on),
                        used_by: links(&node.used_by),
                        noise: false,
                    });
                }
            }
        }
    }

    OrderingInput {
        title: title.to_string(),
        body: body.to_string(),
        layers,
        nodes,
        noise_paths: noise_paths.into_iter().collect(),
    }
}

/// What a section of the Guided flow is, for the model.
fn section_description(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Intro => "Docs that come with the change.",
        SectionKind::Concepts => {
            "New or changed symbols that much of the rest of the PR uses, in dependency order."
        }
        SectionKind::Thread => {
            "A thread: an entry point and the changed code it uses, in dependency order."
        }
        SectionKind::Adoption => {
            "An adoption group: small changes in several places that pick up the same concept."
        }
        SectionKind::Removal => {
            "Deleted code that belonged together, and the places that dropped it."
        }
        SectionKind::Composition => {
            "A step composing the threads before it (a page, a dependency-injection container)."
        }
        SectionKind::Resources => {
            "Whole files without code dependencies (data, SQL, configuration)."
        }
        SectionKind::FileLevel => "Module-level changes only (imports, constants).",
        SectionKind::Tests => "Tests without one clear subject.",
        SectionKind::Noise => "Generated and noise files.",
    }
}

/// The file of the diff a node's changes are in.
fn file_of<'a>(node: &Node, built: &PrStructure, diff: &'a git::Diff) -> Option<&'a git::FileDiff> {
    node.blocks
        .iter()
        .find_map(|key| built.blocks.get(key))
        .and_then(|at| diff.files.get(at.file))
        .or_else(|| diff.files.iter().find(|file| file.path() == node.path))
}

fn is_noise(node: &Node, built: &PrStructure, diff: &git::Diff) -> bool {
    file_of(node, built, diff).is_some_and(|file| file.noise)
}

/// The diff text of a node: each display hunk holding one of its change blocks, once, in file
/// order (a hunk shared with another node is shown to both). Whole-file changes without text
/// (binary, pure renames, mode changes) are described in a line.
fn node_diff(node: &Node, built: &PrStructure, diff: &git::Diff) -> String {
    let mut out = String::new();
    let mut shown_hunks = BTreeSet::new();
    let mut described_files = BTreeSet::new();
    for key in &node.blocks {
        let Some(at) = built.blocks.get(key) else {
            continue;
        };
        let Some(file) = diff.files.get(at.file) else {
            continue;
        };
        if described_files.insert(at.file)
            && file.status == git::FileStatus::Renamed
            && !file.pure_rename
            && let Some(old) = &file.old_path
        {
            out.push_str(&format!("(renamed from {old})\n"));
        }
        match at.hunk {
            Some(hunk) => {
                if !shown_hunks.insert((at.file, hunk)) {
                    continue;
                }
                if let Some(hunk) = file.hunks.get(hunk) {
                    render_hunk(&mut out, hunk);
                }
            }
            None => {
                let kind = file.blocks.get(at.block).map(|block| block.kind);
                out.push_str(&describe_whole_file(file, kind));
                out.push('\n');
            }
        }
    }
    out
}

fn render_hunk(out: &mut String, hunk: &git::DisplayHunk) {
    out.push_str(&hunk.header());
    if !hunk.section.is_empty() {
        out.push(' ');
        out.push_str(hunk.section.trim_end());
    }
    out.push('\n');
    for line in &hunk.lines {
        out.push(match line.kind {
            git::LineKind::Context => ' ',
            git::LineKind::Removed => '-',
            git::LineKind::Added => '+',
        });
        out.push_str(&line.text);
        out.push('\n');
        if line.no_newline {
            out.push_str("\\ No newline at end of file\n");
        }
    }
}

fn describe_whole_file(file: &git::FileDiff, kind: Option<git::BlockKind>) -> String {
    let path = file.path();
    match kind {
        Some(git::BlockKind::Binary) => format!("Binary file {path} changed."),
        Some(git::BlockKind::PureRename) => format!(
            "Renamed from {} to {path} without content changes.",
            file.old_path.as_deref().unwrap_or("?")
        ),
        _ => match file.status {
            git::FileStatus::Added => format!("Empty file {path} added."),
            git::FileStatus::Deleted => format!("Empty file {path} deleted."),
            git::FileStatus::TypeChanged => {
                format!("{path} changed type (file, symlink or submodule).")
            }
            _ => format!(
                "Mode of {path} changed{}.",
                match (&file.old_mode, &file.new_mode) {
                    (Some(old), Some(new)) => format!(" from {old} to {new}"),
                    _ => String::new(),
                }
            ),
        },
    }
}
