//! The output: the Guided flow's sections in reading order, each grouped by module and file
//! (consecutive steps of one file share a group), with nodes carrying their change blocks and
//! dependency links. Rendered by the Guided view and its outline.

use serde::{Deserialize, Serialize};

use crate::input::BlockId;

/// Stable node id: `<path>#<kind>:<qualified symbol>` for symbols (e.g.
/// `modules/payroll/domain/shift.py#method:ShiftCalculator.compute`), `<path>#module` for a
/// file's module-level node and `<path>#file` for a whole-file node.
pub type NodeId = String;

/// Reading direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Each thread (and removal cluster) from its foundations to its entry point: what's used
    /// before what uses it.
    #[default]
    DependenciesFirst,
    /// Each thread from its entry point down to what it uses. New concepts lead either way.
    EntryPointsFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Function,
    Method,
    Class,
    Component,
    Hook,
    /// Module-level code of a file (imports, constants, types, top-level statements).
    Module,
    /// A whole file: unparsed languages, noise files, parse failures, renames and binary files.
    File,
}

impl NodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NodeKind::Function => "function",
            NodeKind::Method => "method",
            NodeKind::Class => "class",
            NodeKind::Component => "component",
            NodeKind::Hook => "hook",
            NodeKind::Module => "module",
            NodeKind::File => "file",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Old,
    New,
}

/// Lines `start..=end` (1-based) on one side. Symbols use the new side; symbols that only
/// exist on the old side (deleted ones) use the old side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineSpan {
    pub side: Side,
    pub start: u32,
    pub end: u32,
}

/// A section in reading order, as rendered by "also in" links.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SectionRef {
    /// 1-based position in reading order.
    pub number: u32,
    pub name: String,
}

/// An unchanged symbol a dependency passes through.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hop {
    pub path: String,
    pub symbol: String,
}

/// What a dependency edge is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Calls, imports or references.
    Reference,
    /// A member and its class.
    Member,
    /// A class and what it extends or implements; a member and the member it overrides.
    Inherits,
}

/// One end of a dependency edge, seen from a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeLink {
    pub node: NodeId,
    /// Unchanged symbols the dependency passes through, in order from the dependent (empty
    /// for a direct dependency; at most 2).
    pub via: Vec<Hop>,
    pub kind: LinkKind,
    /// The dependency existed on the base revision and points at deleted code.
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    /// Qualified symbol name (`ShiftCalculator.compute`); `None` for module and file nodes.
    pub symbol: Option<String>,
    pub path: String,
    /// The symbol's lines, or the whole file for a file node; `None` for module nodes and
    /// files without text. Deleted symbols have an old-side span.
    pub span: Option<LineSpan>,
    /// Change blocks attached to this node, in input order.
    pub blocks: Vec<BlockId>,
    /// Nodes this node depends on (calls, imports, references, its class, its base).
    pub depends_on: Vec<NodeLink>,
    /// Nodes that depend on this node.
    pub used_by: Vec<NodeLink>,
    /// Nodes sharing a cycle id form one dependency cycle.
    pub cycle: Option<u32>,
    /// In a test file (by the built-in test globs or the repository's extra ones).
    pub test: bool,
    /// Other sections holding nodes of the same file.
    pub also_in: Vec<SectionRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileGroup {
    pub path: String,
    pub nodes: Vec<Node>,
    /// Other sections holding nodes of this file.
    pub also_in: Vec<SectionRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleGroup {
    /// The Python module, TS package or app, else the top-level directory (see
    /// [`module_of`](crate::module_of)).
    pub name: String,
    pub files: Vec<FileGroup>,
}

/// What a section of the Guided flow holds. Sections come in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// Docs (Markdown and friends): read first.
    Intro,
    /// Changed symbols many other changed symbols use, in dependency order.
    Concepts,
    /// A walk from an entry point through the changed code it uses.
    Thread,
    /// Short single-file changes that only pick up the same concept.
    Adoption,
    /// Deleted code that belonged together, then the lone sites that dropped it.
    Removal,
    /// One step composing several threads (a page, a DI container), right after the last
    /// thread it composes.
    Composition,
    /// Whole files without dependencies (data, SQL, configuration).
    Resources,
    /// Files whose only changes are module-level (imports, constants).
    FileLevel,
    /// Tests without one clear subject, by directory.
    Tests,
    /// Noise files (lockfiles, generated code).
    Noise,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// 1-based position in reading order.
    pub number: u32,
    /// Stable within the input: `intro`, `concepts`, `thread:<entry node id>`,
    /// `adoption:<path>#<symbol>`, `removal:<node id>`, `composition:<node id>`, `resources`,
    /// `file-level`, `tests`, `noise`.
    pub id: String,
    pub kind: SectionKind,
    /// Deterministic label: the entry point of a thread, the adopted target, the main removed
    /// symbol, the composing step, or the section kind's name.
    pub name: String,
    pub modules: Vec<ModuleGroup>,
}

/// The PR's structure: the Guided flow's non-empty sections in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Structure {
    pub direction: Direction,
    pub sections: Vec<Section>,
}

impl Structure {
    /// Every node in reading order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.sections
            .iter()
            .flat_map(|s| &s.modules)
            .flat_map(|m| &m.files)
            .flat_map(|f| &f.nodes)
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes().find(|n| n.id == id)
    }

    /// The section holding a node.
    pub fn section_of(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| {
            s.modules
                .iter()
                .flat_map(|m| &m.files)
                .flat_map(|f| &f.nodes)
                .any(|n| n.id == id)
        })
    }
}
