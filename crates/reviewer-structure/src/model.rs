//! The output: layers in reading order, grouped by module and file, with nodes carrying their
//! change blocks and dependency links. Rendered by the Layers view and the depth rail.

use serde::{Deserialize, Serialize};

use crate::input::BlockId;
use crate::layers::LayerRules;

/// Stable node id: `<path>#<kind>:<qualified symbol>` for symbols (e.g.
/// `modules/payroll/domain/shift.py#method:ShiftCalculator.compute`), `<path>#module` for a
/// file's module-level node and `<path>#file` for a whole-file node.
pub type NodeId = String;

/// Reading direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Foundations first: layers by ascending rank, and within a layer what's used before what
    /// uses it.
    #[default]
    DependenciesFirst,
    /// The reverse: layers by descending rank, and within a layer what uses before what's used.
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

/// A layer in reading order, as rendered by "also in Layer N" links.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LayerRef {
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

/// One end of a dependency edge, seen from a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeLink {
    pub node: NodeId,
    /// Unchanged symbols the dependency passes through, in order from the dependent (empty
    /// for a direct dependency; at most 2).
    pub via: Vec<Hop>,
    /// The dependent's layer ranks below the dependency's (e.g. domain → infrastructure).
    pub wrong_direction: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    /// Qualified symbol name (`ShiftCalculator.compute`); `None` for module and file nodes.
    pub symbol: Option<String>,
    pub path: String,
    /// The symbol's lines, or the whole file for a file node; `None` for module nodes and
    /// files without text.
    pub span: Option<LineSpan>,
    /// Change blocks attached to this node, in input order.
    pub blocks: Vec<BlockId>,
    /// Nodes this node calls, imports or references.
    pub depends_on: Vec<NodeLink>,
    /// Nodes that depend on this node.
    pub used_by: Vec<NodeLink>,
    /// Any of `depends_on` points against the layer order.
    pub wrong_direction: bool,
    /// Nodes sharing a cycle id form one dependency cycle within their layer and are kept
    /// together.
    pub cycle: Option<u32>,
    /// Other layers holding nodes of the same file.
    pub also_in: Vec<LayerRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileGroup {
    pub path: String,
    pub nodes: Vec<Node>,
    /// Other layers holding nodes of this file.
    pub also_in: Vec<LayerRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleGroup {
    /// The Python module, TS package or app, else the top-level directory (see
    /// [`module_of`](crate::module_of)).
    pub name: String,
    pub files: Vec<FileGroup>,
}

/// How a layer was formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerPlacement {
    /// Files matching the layer rule at this index of [`Structure::rules`].
    Rule { index: usize },
    /// Nodes of files matching no rule: one final "other" layer, in dependency order like any
    /// layer. (Repositories with a catch-all rule, as every preset has, never get it.)
    Unmatched,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    /// 1-based position in reading order (`Layer 2/4`).
    pub number: u32,
    pub name: String,
    /// The rule's rank; depth layers rank after every rule (`max rule rank + 1 + depth`).
    pub rank: i32,
    pub placement: LayerPlacement,
    pub modules: Vec<ModuleGroup>,
}

/// The PR's structure: only layers holding nodes, in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Structure {
    pub direction: Direction,
    /// The rules used, with where they came from (detected presets or custom).
    pub rules: LayerRules,
    pub layers: Vec<Layer>,
}

impl Structure {
    /// Every node in reading order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.layers
            .iter()
            .flat_map(|l| &l.modules)
            .flat_map(|m| &m.files)
            .flat_map(|f| &f.nodes)
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes().find(|n| n.id == id)
    }

    /// The layer holding a node.
    pub fn layer_of(&self, id: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| {
            l.modules
                .iter()
                .flat_map(|m| &m.files)
                .flat_map(|f| &f.nodes)
                .any(|n| n.id == id)
        })
    }
}
