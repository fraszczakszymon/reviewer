//! Generic graph ordering: topological order with strongly connected components collapsed
//! into one group, ties broken by a key. Used by the flow for concepts, removal clusters and
//! cycle detection.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// Maps node edges onto groups (modules, files or nodes), dropping edges within a group and
/// edges leaving the given set.
pub(crate) fn project(
    deps: &[(usize, usize)],
    group_of: &HashMap<usize, usize>,
) -> Vec<Vec<usize>> {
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

/// Topological order of items `0..adj.len()`, where `adj[a]` lists what `a` depends on.
/// Strongly connected components come out as one group (members sorted by key); among
/// items whose turn has come, the smallest key goes first. With `deps_first` false, dependents
/// come before their dependencies.
pub(crate) fn order_groups<K: Ord>(
    adj: &[Vec<usize>],
    keys: &[K],
    deps_first: bool,
) -> Vec<Vec<usize>> {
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
}
