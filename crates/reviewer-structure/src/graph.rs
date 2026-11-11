//! Dependency edges between nodes: A → B when A calls, imports or references B, directly or
//! through up to [`MAX_HOPS`] unchanged symbols (A uses unchanged X, X uses changed B).

use std::collections::{HashMap, HashSet};

use crate::error::StructureError;
use crate::input::SourceProvider;
use crate::model::{Hop, NodeKind, Side};
use crate::nodes::NodeDraft;
use crate::resolve::{Resolver, Target};

/// How many unchanged symbols a dependency may pass through.
pub(crate) const MAX_HOPS: usize = 2;

pub(crate) struct Edge {
    pub from: usize,
    pub to: usize,
    pub via: Vec<Hop>,
}

/// Finds the nodes a resolved reference lands on.
struct Lookup<'n> {
    symbol: HashMap<(&'n str, &'n str), usize>,
    module: HashMap<&'n str, usize>,
    whole_file: HashMap<&'n str, usize>,
    symbols_in: HashMap<&'n str, Vec<(&'n str, usize)>>,
}

impl<'n> Lookup<'n> {
    fn new(nodes: &'n [NodeDraft]) -> Self {
        let mut lookup = Self {
            symbol: HashMap::new(),
            module: HashMap::new(),
            whole_file: HashMap::new(),
            symbols_in: HashMap::new(),
        };
        for (i, node) in nodes.iter().enumerate() {
            let path = node.path.as_str();
            match (node.kind, &node.symbol) {
                (NodeKind::Module, _) => {
                    lookup.module.insert(path, i);
                    for q in &node.covers {
                        lookup.symbol.insert((path, q.as_str()), i);
                        lookup
                            .symbols_in
                            .entry(path)
                            .or_default()
                            .push((q.as_str(), i));
                    }
                }
                (NodeKind::File, _) => {
                    lookup.whole_file.insert(path, i);
                }
                // Deleted symbols can't be depended on.
                (_, Some(q)) if node.span.is_none_or(|s| s.side == Side::New) => {
                    lookup.symbol.insert((path, q.as_str()), i);
                    lookup
                        .symbols_in
                        .entry(path)
                        .or_default()
                        .push((q.as_str(), i));
                }
                _ => {}
            }
        }
        lookup
    }

    /// The nodes `target` stands for, seen from `source`, and whether to look through it
    /// (it is an unchanged symbol).
    fn nodes_for(&self, target: &Target, source: &NodeDraft) -> (Vec<usize>, bool) {
        let (path, qualified) = match target {
            Target::Module { path } => {
                let node = self
                    .module
                    .get(path.as_str())
                    .or_else(|| self.whole_file.get(path.as_str()));
                return (node.copied().into_iter().collect(), false);
            }
            Target::Symbol { path, qualified } => (path.as_str(), qualified.as_str()),
        };
        if let Some(&node) = self.symbol.get(&(path, qualified)) {
            return (vec![node], false);
        }
        if let Some(&node) = self.whole_file.get(path) {
            return (vec![node], false);
        }
        // `source` sits inside `symbol` of the same file: don't link it to its own enclosure.
        let inside = |symbol: &str| {
            source.path == path
                && source
                    .symbol
                    .as_deref()
                    .is_some_and(|s| s == symbol || s.starts_with(&format!("{symbol}.")))
        };
        // An unchanged class whose members changed stands for those members.
        if !inside(qualified) {
            let prefix = format!("{qualified}.");
            let members: Vec<usize> = self
                .symbols_in
                .get(path)
                .into_iter()
                .flatten()
                .filter(|(q, _)| q.starts_with(&prefix))
                .map(|(_, i)| *i)
                .collect();
            if !members.is_empty() {
                return (members, false);
            }
        }
        // An unchanged member of a changed class depends on that class; and it is looked
        // through like any unchanged symbol.
        let mut enclosing = Vec::new();
        let mut current = qualified;
        while let Some((parent, _)) = current.rsplit_once('.') {
            if let Some(&node) = self.symbol.get(&(path, parent)) {
                if !inside(parent) {
                    enclosing.push(node);
                }
                break;
            }
            current = parent;
        }
        (enclosing, true)
    }
}

pub(crate) fn build_edges<S: SourceProvider + ?Sized>(
    nodes: &[NodeDraft],
    resolver: &Resolver<S>,
) -> Result<Vec<Edge>, StructureError> {
    let lookup = Lookup::new(nodes);
    let mut edges = Vec::new();
    for (from, node) in nodes.iter().enumerate() {
        if node.refs.is_empty() {
            continue;
        }
        let Some(syn) = resolver.syntax(&node.path)? else {
            continue;
        };
        let mut seen: HashSet<Target> = HashSet::new();
        let mut frontier: Vec<(Target, Vec<Hop>)> = Vec::new();
        for (r, self_class) in &node.refs {
            if let Some(target) = resolver.resolve(&node.path, &syn, &r.0, self_class.as_deref())?
                && seen.insert(target.clone())
            {
                frontier.push((target, Vec::new()));
            }
        }
        // Breadth-first, so each dependency keeps its shortest path.
        let mut found: Vec<(usize, Vec<Hop>)> = Vec::new();
        let mut found_set: HashSet<usize> = HashSet::new();
        for hops in 0..=MAX_HOPS {
            let mut next = Vec::new();
            for (target, via) in frontier {
                let (direct, look_through) = lookup.nodes_for(&target, node);
                for to in direct {
                    if to != from && found_set.insert(to) {
                        found.push((to, via.clone()));
                    }
                }
                let Target::Symbol { path, qualified } = &target else {
                    continue;
                };
                if !look_through || hops == MAX_HOPS {
                    continue;
                }
                let Some(hop_syn) = resolver.syntax(path)? else {
                    continue;
                };
                let mut hop_via = via.clone();
                hop_via.push(Hop {
                    path: path.clone(),
                    symbol: qualified.clone(),
                });
                let defs: Vec<usize> = (0..hop_syn.symbols.len())
                    .filter(|&i| hop_syn.symbols[i].qualified == *qualified)
                    .collect();
                for (r, self_class) in defs.into_iter().flat_map(|i| hop_syn.all_refs(i)) {
                    if let Some(t) =
                        resolver.resolve(path, &hop_syn, &r.0, self_class.as_deref())?
                        && seen.insert(t.clone())
                    {
                        next.push((t, hop_via.clone()));
                    }
                }
            }
            frontier = next;
        }
        edges.extend(found.into_iter().map(|(to, via)| Edge { from, to, via }));
    }
    Ok(edges)
}
