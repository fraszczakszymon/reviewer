use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::LlmError;
use crate::input::OrderingInput;
use crate::pricing::Usage;

/// Title of the layer that collects nodes the model left out.
pub const UNPLACED_TITLE: &str = "Unplaced";
const UNPLACED_NARRATIVE: &str = "Changes the model did not place in any layer. Review them here.";
const DEFAULT_FLAG_REASON: &str = "Flagged by the model.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "level", content = "reason", rename_all = "snake_case")]
pub enum Attention {
    Normal,
    /// One-line reason the reviewer should slow down.
    LookClosely(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderedNode {
    pub node_id: String,
    /// Only where the model judged the change non-obvious.
    pub explanation: Option<String>,
    pub attention: Attention,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderedLayer {
    pub title: String,
    pub narrative: String,
    pub nodes: Vec<OrderedNode>,
    /// How this layer leads into the next one; `None` on the last layer and on Unplaced.
    pub transition: Option<String>,
    /// True for the synthetic "Unplaced" layer.
    pub unplaced: bool,
}

/// A validated ordering: every sendable input node appears exactly once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ordering {
    pub summary: String,
    pub layers: Vec<OrderedLayer>,
}

impl Ordering {
    /// Nothing from the model: no summary, every node in Unplaced, no explanation or flag. A
    /// schema-valid answer can still be this (all strings and arrays empty).
    pub fn is_empty(&self) -> bool {
        self.summary.trim().is_empty()
            && self.layers.iter().all(|layer| {
                (layer.unplaced || layer.nodes.is_empty())
                    && layer.nodes.iter().all(|node| {
                        node.explanation.is_none() && node.attention == Attention::Normal
                    })
            })
    }
}

/// What validation had to repair, for diagnostics and tests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Node ids the model returned that are not in the input (rejected).
    pub unknown_ids: Vec<String>,
    /// Node ids the model placed more than once (later occurrences dropped).
    pub duplicate_ids: Vec<String>,
    /// Input nodes missing from the output, now in the Unplaced layer.
    pub unplaced_ids: Vec<String>,
    /// Layers that became empty after rejecting ids and were dropped.
    pub dropped_empty_layers: usize,
}

// ---- raw model output (matches `ordering_schema`) ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOrdering {
    summary: String,
    layers: Vec<RawLayer>,
    #[serde(default)]
    nodes: Vec<RawNodeNote>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLayer {
    title: String,
    narrative: String,
    node_ids: Vec<String>,
    transition: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNodeNote {
    node_id: String,
    #[serde(default)]
    explanation: Option<String>,
    attention: RawAttention,
    #[serde(default)]
    attention_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawAttention {
    Normal,
    LookClosely,
}

/// JSON schema sent as `output_config.format.schema`. Every object sets
/// `additionalProperties: false`, as structured outputs require.
pub fn ordering_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": {
                "type": "string",
                "description": "A short summary of what the PR does and how to approach reviewing it."
            },
            "layers": {
                "type": "array",
                "description": "Review layers in the order the reviewer should read them.",
                "items": {
                    "type": "object",
                    "properties": {
                        "title": {"type": "string"},
                        "narrative": {
                            "type": "string",
                            "description": "What this layer does and why it matters, in a few sentences."
                        },
                        "node_ids": {
                            "type": "array",
                            "description": "Node ids in reading order. Use ids from the input only.",
                            "items": {"type": "string"}
                        },
                        "transition": {
                            "type": "string",
                            "description": "One or two sentences on how this layer leads into the next. Empty string for the last layer."
                        }
                    },
                    "required": ["title", "narrative", "node_ids", "transition"],
                    "additionalProperties": false
                }
            },
            "nodes": {
                "type": "array",
                "description": "Notes for nodes that need an explanation or a look-closely flag. Omit nodes that need neither.",
                "items": {
                    "type": "object",
                    "properties": {
                        "node_id": {"type": "string"},
                        "explanation": {
                            "type": "string",
                            "description": "Only for non-obvious changes: what it does and why."
                        },
                        "attention": {"type": "string", "enum": ["normal", "look_closely"]},
                        "attention_reason": {
                            "type": "string",
                            "description": "Required when attention is look_closely: one line on the risk."
                        }
                    },
                    "required": ["node_id", "attention"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["summary", "layers", "nodes"],
        "additionalProperties": false
    })
}

/// Parse the model's structured-output text and validate it against the input:
/// unknown node ids are rejected, repeats deduplicated (first placement wins), and any sendable
/// input node the model left out goes into a trailing "Unplaced" layer.
///
/// `usage` is attached to a parse failure so the caller can still bill the call.
pub fn validate_ordering(
    input: &OrderingInput,
    raw_text: &str,
    usage: Option<Usage>,
) -> Result<(Ordering, ValidationReport), LlmError> {
    let invalid = |reason: String| LlmError::InvalidOutput { reason, usage };
    let raw: RawOrdering = serde_json::from_str(raw_text.trim())
        .map_err(|e| invalid(format!("not valid ordering JSON: {e}")))?;

    let known: Vec<&str> = input
        .sendable_nodes()
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let known_set: HashSet<&str> = known.iter().copied().collect();

    // Notes by node id; the first note for an id wins.
    let mut notes: BTreeMap<&str, &RawNodeNote> = BTreeMap::new();
    for n in &raw.nodes {
        notes.entry(n.node_id.as_str()).or_insert(n);
    }

    let mut report = ValidationReport::default();
    let mut placed: HashSet<String> = HashSet::new();
    let mut layers: Vec<OrderedLayer> = Vec::new();

    for layer in &raw.layers {
        let mut nodes = Vec::new();
        for id in &layer.node_ids {
            if !known_set.contains(id.as_str()) {
                if !report.unknown_ids.contains(id) {
                    report.unknown_ids.push(id.clone());
                }
                continue;
            }
            if !placed.insert(id.clone()) {
                if !report.duplicate_ids.contains(id) {
                    report.duplicate_ids.push(id.clone());
                }
                continue;
            }
            nodes.push(ordered_node(id, notes.get(id.as_str()).copied()));
        }
        if nodes.is_empty() {
            report.dropped_empty_layers += 1;
            continue;
        }
        let transition = layer.transition.trim();
        layers.push(OrderedLayer {
            title: layer.title.clone(),
            narrative: layer.narrative.clone(),
            nodes,
            transition: (!transition.is_empty()).then(|| transition.to_string()),
            unplaced: false,
        });
    }
    // Notes for ids that don't exist are also unknown ids.
    for n in &raw.nodes {
        if !known_set.contains(n.node_id.as_str()) && !report.unknown_ids.contains(&n.node_id) {
            report.unknown_ids.push(n.node_id.clone());
        }
    }
    // The last real layer has nothing to lead into.
    if let Some(last) = layers.last_mut() {
        last.transition = None;
    }

    let missing: Vec<&str> = known
        .iter()
        .copied()
        .filter(|id| !placed.contains(*id))
        .collect();
    if !missing.is_empty() {
        report.unplaced_ids = missing.iter().map(|s| s.to_string()).collect();
        layers.push(OrderedLayer {
            title: UNPLACED_TITLE.to_string(),
            narrative: UNPLACED_NARRATIVE.to_string(),
            nodes: missing.iter().map(|id| ordered_node(id, None)).collect(),
            transition: None,
            unplaced: true,
        });
    }

    Ok((
        Ordering {
            summary: raw.summary,
            layers,
        },
        report,
    ))
}

fn ordered_node(id: &str, note: Option<&RawNodeNote>) -> OrderedNode {
    let explanation = note
        .and_then(|n| n.explanation.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let attention = match note.map(|n| (&n.attention, n.attention_reason.as_deref())) {
        Some((RawAttention::LookClosely, reason)) => Attention::LookClosely(
            reason
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_FLAG_REASON)
                .to_string(),
        ),
        _ => Attention::Normal,
    };
    OrderedNode {
        node_id: id.to_string(),
        explanation,
        attention,
    }
}
