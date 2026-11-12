//! Dependency edges between nodes, only what the parser can prove:
//!
//! - **Reference:** A calls, imports or references B, directly or through up to [`MAX_HOPS`]
//!   unchanged symbols (A uses unchanged X, X uses changed B).
//! - **Member:** a member belongs to its class (the nearest enclosing class that is a node).
//! - **Inherits:** a class extends or implements B (`class X(B)`, `extends`, `implements`), and
//!   a member overrides B's member of the same name.
//! - **Removed:** the same, on the old side: what deleted code was used by (and used) on the
//!   base revision. Old-side edges only ever point at deleted symbols.

use std::collections::{HashMap, HashSet};

use crate::error::StructureError;
use crate::input::SourceProvider;
use crate::model::{Hop, NodeKind, Side};
use crate::nodes::NodeDraft;
use crate::resolve::{Resolver, Target};

/// How many unchanged symbols a dependency may pass through.
pub(crate) const MAX_HOPS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EdgeKind {
    Reference,
    Member,
    Inherits,
}

pub(crate) struct Edge {
    pub from: usize,
    pub to: usize,
    pub via: Vec<Hop>,
    pub kind: EdgeKind,
    /// An old-side edge: the dependency existed on the base revision (to deleted code).
    pub removed: bool,
}

/// Whether a node is a deleted symbol (it only exists on the old side).
pub(crate) fn is_deleted(node: &NodeDraft) -> bool {
    node.symbol.is_some() && node.span.is_some_and(|s| s.side == Side::Old)
}

/// Finds the nodes a resolved reference lands on.
struct Lookup<'n> {
    symbol: HashMap<(&'n str, &'n str), usize>,
    module: HashMap<&'n str, usize>,
    whole_file: HashMap<&'n str, usize>,
    symbols_in: HashMap<&'n str, Vec<(&'n str, usize)>>,
}

impl<'n> Lookup<'n> {
    /// What references on `side` can land on: on the new side every node but deleted
    /// symbols; on the old side only deleted symbols.
    fn new(nodes: &'n [NodeDraft], side: Side) -> Self {
        let mut lookup = Self {
            symbol: HashMap::new(),
            module: HashMap::new(),
            whole_file: HashMap::new(),
            symbols_in: HashMap::new(),
        };
        for (i, node) in nodes.iter().enumerate() {
            let path = node.path.as_str();
            match (node.kind, &node.symbol) {
                (NodeKind::Module, _) if side == Side::New => {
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
                (NodeKind::File, _) if side == Side::New => {
                    lookup.whole_file.insert(path, i);
                }
                (NodeKind::Module | NodeKind::File, _) => {}
                (_, Some(q)) if is_deleted(node) == (side == Side::Old) => {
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

/// Every edge between `nodes`: new-side references, old-side references (with `old`, the
/// base revision's resolver), containment and inheritance. One edge per (from, to, side),
/// preferring the most specific kind.
pub(crate) fn build_edges<S: SourceProvider + ?Sized>(
    nodes: &[NodeDraft],
    new: &Resolver<S>,
    old: Option<&Resolver<S>>,
) -> Result<Vec<Edge>, StructureError> {
    let mut all = reference_edges(nodes, new, Side::New)?;
    if let Some(old) = old {
        all.extend(reference_edges(nodes, old, Side::Old)?);
    }
    all.extend(containment_edges(nodes));
    all.extend(inheritance_edges(nodes, new, old)?);
    let mut best: HashMap<(usize, usize, bool), Edge> = HashMap::new();
    for edge in all {
        let key = (edge.from, edge.to, edge.removed);
        match best.get(&key) {
            Some(kept) if kept.kind >= edge.kind => {}
            _ => {
                best.insert(key, edge);
            }
        }
    }
    let mut edges: Vec<Edge> = best.into_values().collect();
    edges.sort_by_key(|e| (e.from, e.to, e.removed));
    Ok(edges)
}

/// A member → the nearest enclosing class that is a node of the same file and side.
fn containment_edges(nodes: &[NodeDraft]) -> Vec<Edge> {
    let index: HashMap<(&str, &str, bool), usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some(((n.path.as_str(), n.symbol.as_deref()?, is_deleted(n)), i)))
        .collect();
    let mut edges = Vec::new();
    for (from, node) in nodes.iter().enumerate() {
        let Some(mut current) = node.symbol.as_deref() else {
            continue;
        };
        while let Some((parent, _)) = current.rsplit_once('.') {
            if let Some(&to) = index.get(&(node.path.as_str(), parent, is_deleted(node))) {
                edges.push(Edge {
                    from,
                    to,
                    via: Vec::new(),
                    kind: EdgeKind::Member,
                    removed: is_deleted(node),
                });
                break;
            }
            current = parent;
        }
    }
    edges
}

/// A class → the classes it extends or implements, and a member → the base member it
/// overrides, when those are nodes on the same side.
fn inheritance_edges<S: SourceProvider + ?Sized>(
    nodes: &[NodeDraft],
    new: &Resolver<S>,
    old: Option<&Resolver<S>>,
) -> Result<Vec<Edge>, StructureError> {
    let index: HashMap<(&str, &str, bool), usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some(((n.path.as_str(), n.symbol.as_deref()?, is_deleted(n)), i)))
        .collect();
    let mut edges = Vec::new();
    for (from, node) in nodes.iter().enumerate() {
        let Some(q) = node.symbol.as_deref() else {
            continue;
        };
        let deleted = is_deleted(node);
        let resolver = match (deleted, old) {
            (false, _) => new,
            (true, Some(old)) => old,
            (true, None) => continue,
        };
        // The class whose bases matter, and the member name (for an override).
        let (class, member) = if node.kind == NodeKind::Class {
            (q, None)
        } else {
            match q.rsplit_once('.') {
                Some((class, member)) => (class, Some(member)),
                None => continue,
            }
        };
        let Some(syn) = resolver.syntax(&node.path)? else {
            continue;
        };
        let Some(def) = syn.symbol_index(class).map(|i| &syn.symbols[i]) else {
            continue;
        };
        for base in &def.bases {
            let Some(Target::Symbol { path, qualified }) =
                resolver.resolve(&node.path, &syn, &base.0, None)?
            else {
                continue;
            };
            let target = match member {
                Some(m) => format!("{qualified}.{m}"),
                None => qualified.clone(),
            };
            if let Some(&to) = index.get(&(path.as_str(), target.as_str(), deleted))
                && to != from
            {
                edges.push(Edge {
                    from,
                    to,
                    via: Vec::new(),
                    kind: EdgeKind::Inherits,
                    removed: deleted,
                });
            }
        }
    }
    Ok(edges)
}

/// For each node that existed before the change, what it **started using**: the symbols and
/// modules its references resolve to now but not before (changed or not; in other files). A
/// module target is `(path, "")`. Empty for new code, and without the base revision.
pub(crate) fn adopted_targets<S: SourceProvider + ?Sized>(
    nodes: &[NodeDraft],
    new: &Resolver<S>,
    old: Option<&Resolver<S>>,
) -> Result<Vec<Vec<(String, String)>>, StructureError> {
    let Some(old) = old else {
        return Ok(vec![Vec::new(); nodes.len()]);
    };
    let targets = |resolver: &Resolver<S>,
                   node: &NodeDraft,
                   refs: &[(crate::syntax::Ref, Option<String>)]|
     -> Result<HashSet<(String, String)>, StructureError> {
        let mut out = HashSet::new();
        let Some(syn) = resolver.syntax(&node.path)? else {
            return Ok(out);
        };
        for (r, self_class) in refs {
            let target = resolver.resolve(&node.path, &syn, &r.0, self_class.as_deref())?;
            let (path, symbol) = match target {
                Some(Target::Symbol { path, qualified }) => (path, qualified),
                Some(Target::Module { path }) => (path, String::new()),
                None => continue,
            };
            if path != node.path {
                out.insert((path, symbol));
            }
        }
        Ok(out)
    };
    let mut adopted = Vec::with_capacity(nodes.len());
    for node in nodes {
        if !node.existed || node.refs.is_empty() || is_deleted(node) {
            adopted.push(Vec::new());
            continue;
        }
        let now = targets(new, node, &node.refs)?;
        let before = targets(old, node, &node.old_refs)?;
        let mut started: Vec<(String, String)> = now.difference(&before).cloned().collect();
        started.sort();
        adopted.push(started);
    }
    Ok(adopted)
}

fn reference_edges<S: SourceProvider + ?Sized>(
    nodes: &[NodeDraft],
    resolver: &Resolver<S>,
    side: Side,
) -> Result<Vec<Edge>, StructureError> {
    let lookup = Lookup::new(nodes, side);
    let mut edges = Vec::new();
    for (from, node) in nodes.iter().enumerate() {
        let refs = match side {
            Side::New => &node.refs,
            Side::Old => &node.old_refs,
        };
        if refs.is_empty() {
            continue;
        }
        let Some(syn) = resolver.syntax(&node.path)? else {
            continue;
        };
        let mut seen: HashSet<Target> = HashSet::new();
        let mut frontier: Vec<(Target, Vec<Hop>)> = Vec::new();
        for (r, self_class) in refs {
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
        edges.extend(found.into_iter().map(|(to, via)| Edge {
            from,
            to,
            via,
            kind: EdgeKind::Reference,
            removed: side == Side::Old,
        }));
    }
    Ok(edges)
}
