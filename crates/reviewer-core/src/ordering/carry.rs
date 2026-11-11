//! Showing a stored ordering on the revision under review (ticket 28).
//!
//! Every node of the current structure lands in exactly one layer:
//! - **kept**: the ordering placed a node with the same id and the same change blocks (by block
//!   identity, which survives rebases and line shifts). It keeps its place, explanation and flag;
//! - **changed or new**: its blocks differ, or the ordering never saw it. It goes to Unplaced
//!   (after any nodes the model itself left out), flagged as changed;
//! - **noise**: never sent, so never ordered. Noise files close the ordering in a layer of their
//!   own.
//!
//! Nodes of the ordering that are gone from the revision are dropped, and so are layers left
//! empty. For the revision the ordering was made for, every node is kept.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use reviewer_llm::{Attention, OrderedNode, UNPLACED_TITLE};

use super::input::CurrentNode;
use super::{OrderingLayer, OrderingLayerKind, OrderingNode};

/// Title of the layer holding noise files.
pub(super) const NOISE_TITLE: &str = "Noise";
const NOISE_NARRATIVE: &str =
    "Generated and lock files. They are left out of ordering runs, so the model never saw them.";
const CHANGED_NARRATIVE: &str = "Changes that are new or different since this ordering was \
generated, and any the model left out. Regenerate to place them.";

pub(super) struct Carried {
    pub layers: Vec<OrderingLayer>,
    /// Nodes that went to Unplaced because they changed or are new.
    pub changed: u32,
}

pub(super) fn carry_over(
    ordering: &reviewer_llm::Ordering,
    node_blocks: &BTreeMap<String, Vec<String>>,
    current: &[CurrentNode],
    dismissed: &BTreeSet<String>,
) -> Carried {
    let by_id: HashMap<&str, &CurrentNode> = current.iter().map(|n| (n.id.as_str(), n)).collect();
    let kept = |id: &str| -> bool {
        match (by_id.get(id), node_blocks.get(id)) {
            (Some(node), Some(blocks)) if !node.noise => {
                let mut blocks = blocks.clone();
                blocks.sort();
                blocks == node.blocks
            }
            _ => false,
        }
    };
    let view_node = |node: &OrderedNode, changed: bool| OrderingNode {
        node_id: node.node_id.clone(),
        explanation: node.explanation.clone(),
        explanation_dismissed: dismissed.contains(&node.node_id),
        look_closely: match &node.attention {
            Attention::LookClosely(reason) => Some(reason.clone()),
            Attention::Normal => None,
        },
        changed,
    };

    let mut placed_ids = BTreeSet::new();
    let mut layers = Vec::new();
    let mut unplaced: Option<OrderingLayer> = None;
    for layer in &ordering.layers {
        let nodes: Vec<OrderingNode> = layer
            .nodes
            .iter()
            .filter(|node| kept(&node.node_id))
            .map(|node| {
                placed_ids.insert(node.node_id.clone());
                view_node(node, false)
            })
            .collect();
        if layer.unplaced {
            unplaced = Some(OrderingLayer {
                title: layer.title.clone(),
                narrative: layer.narrative.clone(),
                transition: None,
                kind: OrderingLayerKind::Unplaced,
                nodes,
            });
            continue;
        }
        if nodes.is_empty() {
            continue;
        }
        layers.push(OrderingLayer {
            title: layer.title.clone(),
            narrative: layer.narrative.clone(),
            transition: layer.transition.clone(),
            kind: OrderingLayerKind::Placed,
            nodes,
        });
    }
    // The last layer the model placed has nothing to lead into.
    if let Some(last) = layers.last_mut() {
        last.transition = None;
    }

    let mut changed = 0;
    let mut noise = Vec::new();
    for node in current {
        if node.noise {
            noise.push(OrderingNode::plain(&node.id));
            continue;
        }
        if placed_ids.contains(&node.id) {
            continue;
        }
        changed += 1;
        let layer = unplaced.get_or_insert_with(|| OrderingLayer {
            title: UNPLACED_TITLE.to_string(),
            narrative: String::new(),
            transition: None,
            kind: OrderingLayerKind::Unplaced,
            nodes: Vec::new(),
        });
        layer.nodes.push(OrderingNode {
            changed: true,
            ..OrderingNode::plain(&node.id)
        });
    }
    if let Some(mut layer) = unplaced.filter(|layer| !layer.nodes.is_empty()) {
        if changed > 0 {
            layer.narrative = CHANGED_NARRATIVE.to_string();
        }
        layers.push(layer);
    }
    if !noise.is_empty() {
        layers.push(OrderingLayer {
            title: NOISE_TITLE.to_string(),
            narrative: NOISE_NARRATIVE.to_string(),
            transition: None,
            kind: OrderingLayerKind::Noise,
            nodes: noise,
        });
    }
    Carried { layers, changed }
}

impl OrderingNode {
    fn plain(id: &str) -> OrderingNode {
        OrderingNode {
            node_id: id.to_string(),
            explanation: None,
            explanation_dismissed: false,
            look_closely: None,
            changed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reviewer_llm::{OrderedLayer, Ordering};

    fn current(id: &str, blocks: &[&str], noise: bool) -> CurrentNode {
        CurrentNode {
            id: id.into(),
            blocks: blocks.iter().map(|b| b.to_string()).collect(),
            noise,
        }
    }

    fn ordered(id: &str, explanation: Option<&str>) -> OrderedNode {
        OrderedNode {
            node_id: id.into(),
            explanation: explanation.map(Into::into),
            attention: Attention::Normal,
        }
    }

    fn sample() -> (Ordering, BTreeMap<String, Vec<String>>) {
        let ordering = Ordering {
            summary: "S".into(),
            layers: vec![
                OrderedLayer {
                    title: "One".into(),
                    narrative: "N1".into(),
                    nodes: vec![ordered("a", Some("why a")), ordered("b", None)],
                    transition: Some("to two".into()),
                    unplaced: false,
                },
                OrderedLayer {
                    title: "Two".into(),
                    narrative: "N2".into(),
                    nodes: vec![ordered("c", None)],
                    transition: None,
                    unplaced: false,
                },
            ],
        };
        let blocks = [("a", "x1"), ("b", "x2"), ("c", "x3")]
            .into_iter()
            .map(|(id, b)| (id.to_string(), vec![b.to_string()]))
            .collect();
        (ordering, blocks)
    }

    fn ids(layer: &OrderingLayer) -> Vec<&str> {
        layer.nodes.iter().map(|n| n.node_id.as_str()).collect()
    }

    #[test]
    fn the_same_blocks_keep_everything() {
        let (ordering, blocks) = sample();
        let now = [
            current("c", &["x3"], false),
            current("a", &["x1"], false),
            current("b", &["x2"], false),
        ];
        let carried = carry_over(&ordering, &blocks, &now, &BTreeSet::new());
        assert_eq!(carried.changed, 0);
        assert_eq!(carried.layers.len(), 2);
        assert_eq!(ids(&carried.layers[0]), ["a", "b"]);
        assert_eq!(
            carried.layers[0].nodes[0].explanation.as_deref(),
            Some("why a")
        );
        assert_eq!(carried.layers[0].transition.as_deref(), Some("to two"));
    }

    #[test]
    fn changed_and_new_nodes_go_to_unplaced_and_empty_layers_go() {
        let (ordering, blocks) = sample();
        let now = [
            current("a", &["x1"], false),
            current("b", &["x2-changed"], false),
            current("d", &["x4"], false),
            current("lock", &["n"], true),
        ];
        let carried = carry_over(&ordering, &blocks, &now, &BTreeSet::from(["a".to_string()]));
        assert_eq!(carried.changed, 2);
        let titles: Vec<&str> = carried.layers.iter().map(|l| l.title.as_str()).collect();
        // "Two" lost its only node (c is gone); One leads into nothing now.
        assert_eq!(titles, ["One", UNPLACED_TITLE, NOISE_TITLE]);
        assert_eq!(carried.layers[0].transition, None);
        assert_eq!(ids(&carried.layers[0]), ["a"]);
        assert!(carried.layers[0].nodes[0].explanation_dismissed);
        assert_eq!(ids(&carried.layers[1]), ["b", "d"]);
        assert!(carried.layers[1].nodes.iter().all(|n| n.changed));
        assert_eq!(ids(&carried.layers[2]), ["lock"]);
    }
}
