//! Stack trees for the PR list: a PR whose base branch is another open PR's head branch nests
//! under it (`main ← #1960 ← #1961 ← …`). Pure: works on any list of open PRs.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::types::PullRequestSummary;

/// What stack building needs from a PR.
pub trait StackMember {
    fn number(&self) -> u64;
    fn base_ref_name(&self) -> &str;
    fn head_ref_name(&self) -> &str;
    /// A fork's head branch lives in another repository, so it can never be another PR's base.
    fn is_cross_repository(&self) -> bool {
        false
    }
}

impl StackMember for PullRequestSummary {
    fn number(&self) -> u64 {
        self.number
    }
    fn base_ref_name(&self) -> &str {
        &self.base_ref_name
    }
    fn head_ref_name(&self) -> &str {
        &self.head_ref_name
    }
    fn is_cross_repository(&self) -> bool {
        self.is_cross_repository
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackNode {
    pub number: u64,
    pub children: Vec<StackNode>,
}

/// One root PR and everything stacked on it. `base_ref_name` is the root's base branch: usually
/// the default branch, or a branch with no open PR (e.g. its PR was merged or closed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackTree {
    pub base_ref_name: String,
    pub root: StackNode,
}

impl StackTree {
    /// Number of PRs on the longest path from the root (a lone PR has depth 1).
    pub fn depth(&self) -> usize {
        fn depth(n: &StackNode) -> usize {
            1 + n.children.iter().map(depth).max().unwrap_or(0)
        }
        depth(&self.root)
    }

    /// PR numbers from the root down to `number`, if it is in this tree.
    pub fn path_to(&self, number: u64) -> Option<Vec<u64>> {
        fn walk(n: &StackNode, target: u64, path: &mut Vec<u64>) -> bool {
            path.push(n.number);
            if n.number == target || n.children.iter().any(|c| walk(c, target, path)) {
                return true;
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        walk(&self.root, number, &mut path).then_some(path)
    }
}

/// Builds the stack forest. Roots and children keep the order of `prs`, so sort the input the
/// way the list should read.
///
/// - A PR's parent is the open, same-repository PR whose head branch is its base branch. When
///   several open PRs share that head branch, the lowest number wins.
/// - A PR whose base matches no open PR (default branch, or a merged/closed parent) is a root.
/// - Should base/head links ever form a cycle, the lowest-numbered PR in it becomes a root.
pub fn build_stack_trees<P: StackMember>(prs: &[P]) -> Vec<StackTree> {
    let mut by_head: HashMap<&str, usize> = HashMap::new();
    for (i, pr) in prs.iter().enumerate() {
        if pr.is_cross_repository() {
            continue;
        }
        by_head
            .entry(pr.head_ref_name())
            .and_modify(|j| {
                if prs[i].number() < prs[*j].number() {
                    *j = i;
                }
            })
            .or_insert(i);
    }

    let mut parent: Vec<Option<usize>> = prs
        .iter()
        .enumerate()
        .map(|(i, pr)| by_head.get(pr.base_ref_name()).copied().filter(|&p| p != i))
        .collect();
    break_cycles(prs, &mut parent);

    let mut children: Vec<Vec<usize>> = vec![Vec::new(); prs.len()];
    for (i, p) in parent.iter().enumerate() {
        if let Some(p) = p {
            children[*p].push(i);
        }
    }

    fn node<P: StackMember>(i: usize, prs: &[P], children: &[Vec<usize>]) -> StackNode {
        StackNode {
            number: prs[i].number(),
            children: children[i]
                .iter()
                .map(|&c| node(c, prs, children))
                .collect(),
        }
    }

    (0..prs.len())
        .filter(|&i| parent[i].is_none())
        .map(|i| StackTree {
            base_ref_name: prs[i].base_ref_name().to_owned(),
            root: node(i, prs, &children),
        })
        .collect()
}

fn break_cycles<P: StackMember>(prs: &[P], parent: &mut [Option<usize>]) {
    // 0 = unvisited, 1 = on the current walk, 2 = known to reach a root.
    let mut mark = vec![0u8; prs.len()];
    for start in 0..prs.len() {
        let mut walk: Vec<usize> = Vec::new();
        let mut cur = Some(start);
        while let Some(i) = cur {
            match mark[i] {
                2 => break,
                1 => {
                    let cycle = &walk[walk.iter().position(|&w| w == i).unwrap_or(0)..];
                    if let Some(&lowest) = cycle.iter().min_by_key(|&&w| prs[w].number()) {
                        parent[lowest] = None;
                    }
                    break;
                }
                _ => {
                    mark[i] = 1;
                    walk.push(i);
                    cur = parent[i];
                }
            }
        }
        for i in walk {
            mark[i] = 2;
        }
    }
}

/// PR numbers from the stack's root down to `number` (for the header breadcrumb).
pub fn stack_path(trees: &[StackTree], number: u64) -> Option<Vec<u64>> {
    trees.iter().find_map(|t| t.path_to(number))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct P(u64, &'static str, &'static str, bool);
    impl StackMember for P {
        fn number(&self) -> u64 {
            self.0
        }
        fn base_ref_name(&self) -> &str {
            self.1
        }
        fn head_ref_name(&self) -> &str {
            self.2
        }
        fn is_cross_repository(&self) -> bool {
            self.3
        }
    }

    fn leaf(n: u64) -> StackNode {
        StackNode {
            number: n,
            children: vec![],
        }
    }

    fn with(n: u64, children: Vec<StackNode>) -> StackNode {
        StackNode {
            number: n,
            children,
        }
    }

    #[test]
    fn four_deep_stack_nests_in_any_input_order() {
        let prs = [
            P(1963, "c", "d", false),
            P(1960, "main", "a", false),
            P(1962, "b", "c", false),
            P(1961, "a", "b", false),
        ];
        let trees = build_stack_trees(&prs);
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].base_ref_name, "main");
        assert_eq!(
            trees[0].root,
            with(1960, vec![with(1961, vec![with(1962, vec![leaf(1963)])])])
        );
        assert_eq!(trees[0].depth(), 4);
        assert_eq!(stack_path(&trees, 1963), Some(vec![1960, 1961, 1962, 1963]));
    }

    #[test]
    fn missing_parent_makes_a_root_on_its_base_branch() {
        // #5's parent (head `feature-a`) was merged, so #5 still targets `feature-a`.
        let prs = [
            P(5, "feature-a", "feature-b", false),
            P(6, "feature-b", "feature-c", false),
            P(7, "main", "x", false),
        ];
        let trees = build_stack_trees(&prs);
        assert_eq!(trees.len(), 2);
        assert_eq!(trees[0].base_ref_name, "feature-a");
        assert_eq!(trees[0].root, with(5, vec![leaf(6)]));
        assert_eq!(trees[1].root, leaf(7));
    }

    #[test]
    fn siblings_keep_input_order_and_forks_never_parent() {
        let prs = [
            P(1, "main", "base", false),
            P(3, "base", "y", false),
            P(2, "base", "x", false),
            P(9, "main", "base", true),   // fork with the same branch name
            P(10, "main", "base", false), // duplicate head: lowest number (#1) wins
        ];
        let trees = build_stack_trees(&prs);
        let roots: Vec<_> = trees.iter().map(|t| t.root.number).collect();
        assert_eq!(roots, vec![1, 9, 10]);
        assert_eq!(trees[0].root, with(1, vec![leaf(3), leaf(2)]));
    }

    #[test]
    fn cycles_are_broken_at_the_lowest_number() {
        let prs = [P(8, "a", "b", false), P(4, "b", "a", false)];
        let trees = build_stack_trees(&prs);
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].root, with(4, vec![leaf(8)]));
    }
}
