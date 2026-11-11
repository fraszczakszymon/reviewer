use serde::{Deserialize, Serialize};

/// A layer produced by the deterministic structure engine (rules/presets), in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// One node (symbol-level unit of change) of the PR graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInput {
    pub id: String,
    /// e.g. "function", "class", "file".
    pub kind: String,
    #[serde(default)]
    pub symbol: Option<String>,
    pub path: String,
    /// Name of the layer the engine put this node in.
    pub layer: String,
    #[serde(default)]
    pub module: Option<String>,
    /// The diff text of the node's change blocks.
    pub diff: String,
    /// Ids of nodes this node depends on.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Ids of nodes that use this node.
    #[serde(default)]
    pub used_by: Vec<String>,
    /// Set by the caller for noise files (lockfiles, generated code). Never sent.
    #[serde(default)]
    pub noise: bool,
}

/// Everything the ordering run needs. Noise nodes are filtered defensively: a node is dropped when
/// `noise` is set or its path is in `noise_paths`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderingInput {
    pub title: String,
    pub body: String,
    pub layers: Vec<LayerInput>,
    pub nodes: Vec<NodeInput>,
    #[serde(default)]
    pub noise_paths: Vec<String>,
}

impl OrderingInput {
    /// Nodes that are actually sent (and expected back), in input order.
    pub fn sendable_nodes(&self) -> Vec<&NodeInput> {
        self.nodes
            .iter()
            .filter(|n| !n.noise && !self.noise_paths.iter().any(|p| p == &n.path))
            .collect()
    }
}
