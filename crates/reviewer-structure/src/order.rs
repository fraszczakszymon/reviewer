//! Placing nodes in layers and ordering them.
//!
//! - A node's layer is the first rule matching its path. Nodes of files matching no rule are
//!   placed by depth in the dependency graph among such nodes, in "depth N" layers after the
//!   rule layers.
//! - Within a layer, modules, then files within a module, then nodes within a file are each
//!   put in topological order (dependencies first), with strongly connected components kept
//!   together and ties broken by path, then position, then id.
//! - "Entry points first" reverses the layer order and the dependency direction; ties still
//!   read by ascending path and position.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};

use crate::graph::Edge;
use crate::layers::{LayerMatcher, LayerRules, module_of};
use crate::model::{
    Direction, FileGroup, Layer, LayerPlacement, LayerRef, ModuleGroup, Node, NodeLink, Structure,
};
use crate::nodes::NodeDraft;

/// A layer's files in reading order, grouped by module: `(module, [(path, [node])])`.
type LayerPlan = Vec<(String, Vec<(String, Vec<usize>)>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LayerKey {
    Rule { rank: i32, index: usize },
    Depth(u32),
}

pub(crate) fn arrange(
    drafts: Vec<NodeDraft>,
    edges: Vec<Edge>,
    rules: LayerRules,
    matcher: &LayerMatcher,
    direction: Direction,
) -> Structure {
    let n = drafts.len();
    let deps_first = direction == Direction::DependenciesFirst;
    let deps: Vec<(usize, usize)> = edges.iter().map(|e| (e.from, e.to)).collect();

    let rule_of: Vec<Option<usize>> = drafts.iter().map(|d| matcher.rule_for(&d.path)).collect();
    let unmatched: Vec<usize> = (0..n).filter(|&i| rule_of[i].is_none()).collect();
    let depth_of = graph_depths(&unmatched, &deps);
    let key_of: Vec<LayerKey> = (0..n)
        .map(|i| match rule_of[i] {
            Some(index) => LayerKey::Rule {
                rank: rules.layers[index].rank,
                index,
            },
            None => LayerKey::Depth(depth_of.get(&i).copied().unwrap_or(0)),
        })
        .collect();

    let mut keys: Vec<LayerKey> = key_of
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !deps_first {
        keys.reverse();
    }
    let number_of: HashMap<LayerKey, u32> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| (*k, i as u32 + 1))
        .collect();
    let max_rank = rules.layers.iter().map(|r| r.rank).max();
    let layer_name = |key: LayerKey| match key {
        LayerKey::Rule { index, .. } => rules.layers[index].name.clone(),
        LayerKey::Depth(d) => format!("depth {}", d + 1),
    };

    // "Also in": other layers holding nodes of the same file.
    let mut layers_of_path: HashMap<String, BTreeSet<u32>> = HashMap::new();
    for (i, d) in drafts.iter().enumerate() {
        layers_of_path
            .entry(d.path.clone())
            .or_default()
            .insert(number_of[&key_of[i]]);
    }
    let also_in = |path: &str, key: LayerKey| -> Vec<LayerRef> {
        let here = number_of[&key];
        layers_of_path
            .get(path)
            .into_iter()
            .flatten()
            .filter(|&&num| num != here)
            .map(|&num| LayerRef {
                number: num,
                name: layer_name(keys[num as usize - 1]),
            })
            .collect()
    };

    // Links, with wrong-direction flags (a dependency on a layer of higher rank).
    let wrong = |a: usize, b: usize| match (rule_of[a], rule_of[b]) {
        (Some(ra), Some(rb)) => rules.layers[rb].rank > rules.layers[ra].rank,
        _ => false,
    };
    let node_key = |i: usize| {
        (
            drafts[i].path.as_str(),
            drafts[i].position,
            drafts[i].id.as_str(),
        )
    };
    let mut depends_on: Vec<Vec<(usize, NodeLink)>> = (0..n).map(|_| Vec::new()).collect();
    let mut used_by: Vec<Vec<(usize, NodeLink)>> = (0..n).map(|_| Vec::new()).collect();
    for e in &edges {
        let wrong_direction = wrong(e.from, e.to);
        depends_on[e.from].push((
            e.to,
            NodeLink {
                node: drafts[e.to].id.clone(),
                via: e.via.clone(),
                wrong_direction,
            },
        ));
        used_by[e.to].push((
            e.from,
            NodeLink {
                node: drafts[e.from].id.clone(),
                via: e.via.clone(),
                wrong_direction,
            },
        ));
    }
    for links in depends_on.iter_mut().chain(used_by.iter_mut()) {
        links.sort_by(|a, b| node_key(a.0).cmp(&node_key(b.0)));
    }

    // Order every layer: modules, then files, then nodes.
    let mut plan: Vec<(LayerKey, LayerPlan)> = Vec::new();
    let mut cycle_label: Vec<Option<usize>> = vec![None; n];
    for &key in &keys {
        let members: Vec<usize> = (0..n).filter(|&i| key_of[i] == key).collect();
        let in_layer: HashSet<usize> = members.iter().copied().collect();
        let layer_deps: Vec<(usize, usize)> = deps
            .iter()
            .copied()
            .filter(|(a, b)| in_layer.contains(a) && in_layer.contains(b))
            .collect();

        // Node-level cycles in this layer.
        let local: HashMap<usize, usize> =
            members.iter().enumerate().map(|(p, &i)| (i, p)).collect();
        let mut adj = vec![Vec::new(); members.len()];
        for (a, b) in &layer_deps {
            adj[local[a]].push(local[b]);
        }
        let comp = strongly_connected(&adj);
        let mut comp_size: HashMap<usize, usize> = HashMap::new();
        for c in &comp {
            *comp_size.entry(*c).or_default() += 1;
        }
        for (p, &i) in members.iter().enumerate() {
            if comp_size[&comp[p]] > 1 {
                cycle_label[i] = Some(n * plan.len() + comp[p]);
            }
        }

        let mut by_module: BTreeMap<String, BTreeMap<&str, Vec<usize>>> = BTreeMap::new();
        for &i in &members {
            by_module
                .entry(module_of(&drafts[i].path))
                .or_default()
                .entry(drafts[i].path.as_str())
                .or_default()
                .push(i);
        }
        let modules: Vec<(String, BTreeMap<&str, Vec<usize>>)> = by_module.into_iter().collect();
        let module_index: HashMap<usize, usize> = modules
            .iter()
            .enumerate()
            .flat_map(|(m, (_, files))| files.values().flatten().map(move |&i| (i, m)))
            .collect();
        let module_keys: Vec<(&str, &str)> = modules
            .iter()
            .map(|(name, files)| (files.keys().next().copied().unwrap_or(""), name.as_str()))
            .collect();
        let module_order = order_groups(
            &project(&layer_deps, &module_index),
            &module_keys,
            deps_first,
        );

        let mut ordered_modules = Vec::new();
        for m in module_order.into_iter().flatten() {
            let (name, files) = &modules[m];
            let files: Vec<(&str, &Vec<usize>)> = files.iter().map(|(p, v)| (*p, v)).collect();
            let file_index: HashMap<usize, usize> = files
                .iter()
                .enumerate()
                .flat_map(|(f, (_, nodes))| nodes.iter().map(move |&i| (i, f)))
                .collect();
            let file_keys: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
            let file_order =
                order_groups(&project(&layer_deps, &file_index), &file_keys, deps_first);

            let mut ordered_files = Vec::new();
            for f in file_order.into_iter().flatten() {
                let (path, nodes) = files[f];
                let node_index: HashMap<usize, usize> =
                    nodes.iter().enumerate().map(|(p, &i)| (i, p)).collect();
                let keys: Vec<(u32, &str)> = nodes
                    .iter()
                    .map(|&i| (drafts[i].position, drafts[i].id.as_str()))
                    .collect();
                let order = order_groups(&project(&layer_deps, &node_index), &keys, deps_first);
                ordered_files.push((
                    path.to_string(),
                    order.into_iter().flatten().map(|p| nodes[p]).collect(),
                ));
            }
            ordered_modules.push((name.clone(), ordered_files));
        }
        plan.push((key, ordered_modules));
    }

    // Number cycles in reading order.
    let mut cycle_ids: HashMap<usize, u32> = HashMap::new();
    for (_, modules) in &plan {
        for i in modules
            .iter()
            .flat_map(|(_, files)| files)
            .flat_map(|(_, nodes)| nodes)
        {
            if let Some(label) = cycle_label[*i] {
                let next = cycle_ids.len() as u32 + 1;
                cycle_ids.entry(label).or_insert(next);
            }
        }
    }

    let mut drafts: Vec<Option<NodeDraft>> = drafts.into_iter().map(Some).collect();
    let mut depends_on: Vec<Option<Vec<(usize, NodeLink)>>> =
        depends_on.into_iter().map(Some).collect();
    let mut used_by: Vec<Option<Vec<(usize, NodeLink)>>> = used_by.into_iter().map(Some).collect();
    let layers = plan
        .into_iter()
        .map(|(key, modules)| Layer {
            number: number_of[&key],
            name: layer_name(key),
            rank: match key {
                LayerKey::Rule { rank, .. } => rank,
                LayerKey::Depth(d) => max_rank.map_or(0, |m| m + 1) + d as i32,
            },
            placement: match key {
                LayerKey::Rule { index, .. } => LayerPlacement::Rule { index },
                LayerKey::Depth(depth) => LayerPlacement::GraphDepth { depth },
            },
            modules: modules
                .into_iter()
                .map(|(name, files)| ModuleGroup {
                    name,
                    files: files
                        .into_iter()
                        .map(|(path, nodes)| FileGroup {
                            also_in: also_in(&path, key),
                            nodes: nodes
                                .into_iter()
                                .filter_map(|i| {
                                    let draft = drafts[i].take()?;
                                    let depends_on: Vec<NodeLink> = depends_on[i]
                                        .take()
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(|(_, l)| l)
                                        .collect();
                                    let used_by = used_by[i]
                                        .take()
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(|(_, l)| l)
                                        .collect();
                                    Some(Node {
                                        wrong_direction: depends_on
                                            .iter()
                                            .any(|l| l.wrong_direction),
                                        cycle: cycle_label[i]
                                            .and_then(|l| cycle_ids.get(&l).copied()),
                                        also_in: also_in(&draft.path, key),
                                        id: draft.id,
                                        kind: draft.kind,
                                        symbol: draft.symbol,
                                        path: draft.path,
                                        span: draft.span,
                                        blocks: draft.blocks,
                                        depends_on,
                                        used_by,
                                    })
                                })
                                .collect(),
                            path,
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();

    Structure {
        direction,
        rules,
        layers,
    }
}

/// Maps node edges onto groups (modules, files or nodes), dropping edges within a group and
/// edges leaving the given set.
fn project(deps: &[(usize, usize)], group_of: &HashMap<usize, usize>) -> Vec<Vec<usize>> {
    let size = group_of.values().max().map_or(0, |m| m + 1);
    let mut adj = vec![Vec::new(); size];
    for (a, b) in deps {
        if let (Some(&ga), Some(&gb)) = (group_of.get(a), group_of.get(b))
            && ga != gb
        {
            adj[ga].push(gb);
        }
    }
    for list in &mut adj {
        list.sort_unstable();
        list.dedup();
    }
    adj
}

/// Depth of each node in the dependency graph restricted to `members`: 0 without
/// dependencies, else one more than its deepest dependency (cycles share a depth).
fn graph_depths(members: &[usize], deps: &[(usize, usize)]) -> HashMap<usize, u32> {
    let local: HashMap<usize, usize> = members.iter().enumerate().map(|(p, &i)| (i, p)).collect();
    let adj = project(deps, &local);
    let adj: Vec<Vec<usize>> = (0..members.len())
        .map(|p| adj.get(p).cloned().unwrap_or_default())
        .collect();
    let keys: Vec<usize> = (0..members.len()).collect();
    let mut depth = vec![0u32; members.len()];
    for group in order_groups(&adj, &keys, true) {
        let in_group: HashSet<usize> = group.iter().copied().collect();
        let d = group
            .iter()
            .flat_map(|&v| &adj[v])
            .filter(|w| !in_group.contains(w))
            .map(|&w| depth[w] + 1)
            .max()
            .unwrap_or(0);
        for &v in &group {
            depth[v] = d;
        }
    }
    members
        .iter()
        .enumerate()
        .map(|(p, &i)| (i, depth[p]))
        .collect()
}

/// Topological order of items `0..adj.len()`, where `adj[a]` lists what `a` depends on.
/// Strongly connected components come out as one group (members sorted by key); among
/// items whose turn has come, the smallest key goes first. With `deps_first` false, dependents
/// come before their dependencies.
fn order_groups<K: Ord>(adj: &[Vec<usize>], keys: &[K], deps_first: bool) -> Vec<Vec<usize>> {
    let n = adj.len();
    // `before[x]` lists the items that must come before `x`.
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a, targets) in adj.iter().enumerate() {
        for &b in targets {
            if deps_first {
                before[a].push(b)
            } else {
                before[b].push(a)
            }
        }
    }
    let comp = strongly_connected(&before);
    let count = comp.iter().max().map_or(0, |m| m + 1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (v, &c) in comp.iter().enumerate() {
        members[c].push(v);
    }
    for m in &mut members {
        m.sort_by(|a, b| keys[*a].cmp(&keys[*b]).then(a.cmp(b)));
    }
    let mut waiting = vec![0usize; count];
    let mut unblocks: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut seen = HashSet::new();
    for (v, list) in before.iter().enumerate() {
        for &w in list {
            let (cv, cw) = (comp[v], comp[w]);
            if cv != cw && seen.insert((cv, cw)) {
                waiting[cv] += 1;
                unblocks[cw].push(cv);
            }
        }
    }
    let mut ready: BinaryHeap<Reverse<(&K, usize, usize)>> = BinaryHeap::new();
    for c in 0..count {
        if waiting[c] == 0 {
            let first = members[c][0];
            ready.push(Reverse((&keys[first], first, c)));
        }
    }
    let mut out = Vec::with_capacity(count);
    while let Some(Reverse((_, _, c))) = ready.pop() {
        for &d in &unblocks[c] {
            waiting[d] -= 1;
            if waiting[d] == 0 {
                let first = members[d][0];
                ready.push(Reverse((&keys[first], first, d)));
            }
        }
        out.push(std::mem::take(&mut members[c]));
    }
    out
}

/// Strongly connected components (iterative Tarjan); returns a component id per vertex.
fn strongly_connected(adj: &[Vec<usize>]) -> Vec<usize> {
    const UNSEEN: usize = usize::MAX;
    let n = adj.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut comp = vec![UNSEEN; n];
    let (mut next_index, mut next_comp) = (0, 0);
    let mut calls: Vec<(usize, usize)> = Vec::new();
    for root in 0..n {
        if index[root] != UNSEEN {
            continue;
        }
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        calls.push((root, 0));
        while let Some(&(v, pos)) = calls.last() {
            if let Some(&w) = adj[v].get(pos) {
                if let Some(top) = calls.last_mut() {
                    top.1 += 1;
                }
                if index[w] == UNSEEN {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    calls.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[v]);
            }
            if low[v] == index[v] {
                while let Some(w) = stack.pop() {
                    on_stack[w] = false;
                    comp[w] = next_comp;
                    if w == v {
                        break;
                    }
                }
                next_comp += 1;
            }
        }
    }
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_dependencies_first_and_keeps_cycles_together() {
        // 0 depends on 1, 1 on 2, 2 on 1 (cycle), 3 alone.
        let adj = vec![vec![1], vec![2], vec![1], vec![]];
        let keys = ["d", "b", "a", "c"];
        assert_eq!(
            order_groups(&adj, &keys, true),
            vec![vec![2, 1], vec![3], vec![0]]
        );
        assert_eq!(
            order_groups(&adj, &keys, false),
            vec![vec![3], vec![0], vec![2, 1]]
        );
    }

    #[test]
    fn graph_depth_counts_longest_dependency_chain() {
        // 10 → 11 → 12, 13 → 12
        let depths = graph_depths(&[10, 11, 12, 13], &[(10, 11), (11, 12), (13, 12)]);
        assert_eq!(
            (depths[&12], depths[&11], depths[&13], depths[&10]),
            (0, 1, 1, 2)
        );
    }
}
