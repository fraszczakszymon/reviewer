//! The Guided flow: the PR's nodes arranged into sections, from nothing but the graph and a
//! few path facts (docs by extension, tests by glob, noise). No layer rules, no naming
//! conventions.
//!
//! Sections, in reading order:
//!
//! 1. **Intro:** docs.
//! 2. **New concepts:** changed symbols used by at least max(3, 5% of the PR's changed code
//!    symbols) other changed symbols over 2+ files; a concept class's changed members join it.
//!    Dependencies first in both directions.
//! 3. **Threads:** a depth-first walk from each entry point (changed code no other changed code
//!    uses) through what it uses, concepts and hubs aside. Largest first, ties by path.
//!    Dependencies first = post-order, entry points first = pre-order.
//! 4. **Adoption groups:** a thread confined to one file whose only changed dependencies are
//!    concepts, or a file whose only change is module-level, is an adoption site. It adopts
//!    what its existing code started using (a new concept, a moved module, an unchanged library
//!    it switched to) and the concepts it uses; sites group by the target most sites adopt.
//!    Two or more sites make a group.
//! 5. **Removals:** deleted code clustered by old-side edges, in dependency order, then the
//!    lone one-step threads that only dropped it.
//! 6. **Compositions:** hubs, changed code nothing changed uses whose dependencies would
//!    otherwise fall into 3+ separate threads (a page composing hooks, a DI container), each
//!    read right after the last thread it composes.
//! 7. **Resources:** whole files without edges. 8. **File-level changes:** files whose only
//!    change is module-level. 9. **Tests** without one clear subject. 10. **Noise.**
//!
//! Module-level code is a file's **preamble** (shown before the file's first step), unless
//! changed symbols in other files use it (a TS type, a constant): then it is a step like any
//! other.
//!
//! A test goes right after its subject: the changed code it uses directly (concepts aside),
//! when that sits in one section; otherwise word overlap between its names and a step's names
//! decides, and failing that it waits in Tests. A file's module-level changes (its preamble)
//! come right before the file's first step.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::graph::{Edge, EdgeKind};
use crate::model::{
    Direction, FileGroup, LinkKind, ModuleGroup, Node, NodeKind, NodeLink, Section, SectionKind,
    SectionRef, Side, Structure,
};
use crate::nodes::NodeDraft;
use crate::order::{order_groups, project};
use crate::paths::{TestMatcher, is_doc, module_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Noise,
    Doc,
    Test,
    Preamble,
    Resource,
    Deleted,
    Code,
}

/// What an adoption site adopts: `(path, symbol)`; `(path, "")` for a module or file, and
/// `("<folder>/", "*")` for a folder.
type Target = (String, String);

struct Draft {
    kind: SectionKind,
    id: String,
    name: String,
    steps: Vec<usize>,
}

pub(crate) fn arrange(
    drafts: Vec<NodeDraft>,
    edges: Vec<Edge>,
    adopted: Vec<Vec<(String, String)>>,
    tests: &TestMatcher,
    direction: Direction,
) -> Structure {
    let n = drafts.len();
    let deps_first = direction == Direction::DependenciesFirst;
    let key = |i: usize| {
        (
            drafts[i].path.as_str(),
            drafts[i].position,
            drafts[i].id.as_str(),
        )
    };

    let mut out_new: Vec<Vec<(usize, EdgeKind)>> = vec![Vec::new(); n];
    let mut in_new: Vec<Vec<(usize, EdgeKind)>> = vec![Vec::new(); n];
    let mut out_old: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_old: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in &edges {
        if e.from == e.to {
            continue;
        }
        if e.removed {
            out_old[e.from].push(e.to);
            in_old[e.to].push(e.from);
        } else {
            out_new[e.from].push((e.to, e.kind));
            in_new[e.to].push((e.from, e.kind));
        }
    }

    // ── Roles ───────────────────────────────────────────────────────────────────────────────
    // Module-level code that changed symbols in other files use declares something (a TS type,
    // a constant): it is a step of its own, not a preamble.
    let declares_for_others = |i: usize| {
        in_new[i].iter().any(|(j, _)| {
            drafts[*j].path != drafts[i].path
                && drafts[*j].kind != NodeKind::Module
                && !tests.is_test(&drafts[*j].path)
        })
    };
    let role: Vec<Role> = (0..n)
        .map(|i| {
            let d = &drafts[i];
            if d.noise {
                Role::Noise
            } else if is_doc(&d.path) {
                Role::Doc
            } else if tests.is_test(&d.path) {
                Role::Test
            } else if d.kind == NodeKind::Module && !declares_for_others(i) {
                Role::Preamble
            } else if d.span.is_some_and(|s| s.side == Side::Old) {
                Role::Deleted
            } else if d.kind == NodeKind::File && out_new[i].is_empty() && in_new[i].is_empty() {
                Role::Resource
            } else {
                Role::Code
            }
        })
        .collect();
    let code: Vec<usize> = (0..n).filter(|&i| role[i] == Role::Code).collect();

    // ── New concepts ────────────────────────────────────────────────────────────────────────
    let code_users = |i: usize| -> Vec<usize> {
        let mut users: Vec<usize> = in_new[i]
            .iter()
            .filter(|(j, k)| *k != EdgeKind::Member && *j != i && role[*j] == Role::Code)
            .map(|(j, _)| *j)
            .collect();
        users.sort_unstable();
        users.dedup();
        users
    };
    let threshold = 3.max((code.len() as f64 * 0.05).ceil() as usize);
    let mut concept = vec![false; n];
    for &i in &code {
        let users = code_users(i);
        let files: HashSet<&str> = users.iter().map(|&u| drafts[u].path.as_str()).collect();
        concept[i] = users.len() >= threshold && files.len() >= 2;
    }
    for &i in &code {
        if !concept[i]
            && out_new[i]
                .iter()
                .any(|(t, k)| *k == EdgeKind::Member && concept[*t])
        {
            concept[i] = true;
        }
    }
    // A member concept counts as its class.
    let concept_root = |c: usize| -> usize {
        out_new[c]
            .iter()
            .find(|(t, k)| *k == EdgeKind::Member && concept[*t])
            .map_or(c, |(t, _)| *t)
    };

    // ── Hubs ────────────────────────────────────────────────────────────────────────────────
    let mut hub = vec![false; n];
    let has_flow_users = |i: usize, hub: &[bool]| {
        in_new[i]
            .iter()
            .any(|(j, _)| *j != i && role[*j] == Role::Code && !concept[*j] && !hub[*j])
    };
    let mut candidates: Vec<usize> = code
        .iter()
        .copied()
        .filter(|&i| !concept[i] && !has_flow_users(i, &hub))
        .collect();
    candidates.sort_by_key(|&i| (Reverse(out_new[i].len()), key(i)));
    for h in candidates {
        let in_flow = |i: usize| role[i] == Role::Code && !concept[i] && !hub[i] && i != h;
        let deps: BTreeSet<usize> = out_new[h]
            .iter()
            .map(|(t, _)| *t)
            .filter(|&t| in_flow(t))
            .collect();
        if deps.len() < 3 {
            continue;
        }
        let component = components(n, &in_flow, &out_new);
        let distinct: HashSet<usize> = deps.iter().map(|d| component[*d]).collect();
        if distinct.len() >= 3 {
            hub[h] = true;
        }
    }

    // ── Threads ─────────────────────────────────────────────────────────────────────────────
    let flow = |i: usize| role[i] == Role::Code && !concept[i] && !hub[i];
    let flow_deps = |i: usize| -> Vec<usize> {
        let mut deps: Vec<usize> = out_new[i]
            .iter()
            .map(|(t, _)| *t)
            .filter(|&t| t != i && flow(t))
            .collect();
        deps.sort_by(|a, b| key(*a).cmp(&key(*b)));
        deps.dedup();
        deps
    };
    let closure = |start: usize| -> usize {
        let mut seen = HashSet::new();
        let mut stack = vec![start];
        while let Some(v) = stack.pop() {
            if seen.insert(v) {
                stack.extend(flow_deps(v));
            }
        }
        seen.len()
    };
    let mut entries: Vec<usize> = (0..n)
        .filter(|&i| flow(i) && !in_new[i].iter().any(|(j, _)| *j != i && flow(*j)))
        .collect();
    entries.sort_by_key(|&i| (Reverse(closure(i)), key(i)));
    let mut visited = vec![false; n];
    let mut threads: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut leftovers: Vec<usize> = (0..n).filter(|&i| flow(i)).collect();
    leftovers.sort_by_key(|&i| key(i));
    for start in entries.into_iter().chain(leftovers) {
        if visited[start] {
            continue;
        }
        let mut out = Vec::new();
        walk(start, &flow_deps, deps_first, &mut visited, &mut out);
        threads.push((start, out));
    }

    // ── Adoption groups ─────────────────────────────────────────────────────────────────────
    // A site is a thread confined to one file with no changed dependencies outside it but
    // concepts, or a file whose only change is module-level. It *adopts* what its existing code
    // started using (changed or not: a new concept, a moved module, a generated client) and the
    // concepts it uses. Sites group by the target most sites adopt.
    let target = |c: usize| -> (String, String) {
        (
            drafts[c].path.clone(),
            drafts[c].symbol.clone().unwrap_or_default(),
        )
    };
    struct Site {
        entry: usize,
        steps: Vec<usize>,
        targets: BTreeSet<(String, String)>,
    }
    let mut candidates: Vec<Site> = Vec::new();
    let mut kept: Vec<(usize, Vec<usize>)> = Vec::new();
    for (entry, steps) in threads {
        let path = drafts[steps[0]].path.as_str();
        let inside: HashSet<usize> = steps.iter().copied().collect();
        let one_file = steps.iter().all(|&i| drafts[i].path == path);
        let reaches_out = steps.iter().any(|&i| {
            out_new[i]
                .iter()
                .any(|(d, _)| flow(*d) && !inside.contains(d))
        });
        let mut targets: BTreeSet<(String, String)> = steps
            .iter()
            .flat_map(|&i| adopted[i].iter().cloned())
            .collect();
        targets.extend(
            steps
                .iter()
                .flat_map(|&i| out_new[i].iter().filter(|(d, _)| concept[*d]))
                .map(|(d, _)| target(concept_root(*d))),
        );
        if one_file && !reaches_out && !targets.is_empty() {
            candidates.push(Site {
                entry,
                steps,
                targets,
            });
        } else {
            kept.push((entry, steps));
        }
    }
    let preamble_only = |i: usize| {
        role[i] == Role::Preamble
            && !(0..n)
                .any(|j| j != i && drafts[j].path == drafts[i].path && role[j] != Role::Preamble)
    };
    for i in (0..n).filter(|&i| preamble_only(i) && !adopted[i].is_empty()) {
        candidates.push(Site {
            entry: i,
            steps: vec![i],
            targets: adopted[i].iter().cloned().collect(),
        });
    }
    // Keys at three levels: the target itself, its file, its folder. A site takes its most
    // adopted target, coarsened to the file and then the folder while that at least doubles
    // the group (many files each adopting one generated model become one group).
    let levels = |t: &(String, String)| -> [(String, String); 3] {
        let folder = t.0.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
        [
            t.clone(),
            (t.0.clone(), String::new()),
            (format!("{folder}/"), "*".into()),
        ]
    };
    let mut adopters: BTreeMap<(String, String), usize> = BTreeMap::new();
    for site in &candidates {
        let keys: BTreeSet<(String, String)> = site.targets.iter().flat_map(levels).collect();
        for k in keys {
            *adopters.entry(k).or_default() += 1;
        }
    }
    let best_at = |site: &Site, level: usize| -> (String, String) {
        site.targets
            .iter()
            .map(|t| levels(t)[level].clone())
            .max_by(|a, b| adopters[a].cmp(&adopters[b]).then(b.cmp(a)))
            .expect("a site adopts something")
    };
    let mut by_target: BTreeMap<(String, String), Vec<Site>> = BTreeMap::new();
    for site in candidates {
        let mut best = best_at(&site, 0);
        for level in 1..3 {
            let coarser = best_at(&site, level);
            if adopters[&coarser] >= 2 * adopters[&best] {
                best = coarser;
            }
        }
        by_target.entry(best).or_default().push(site);
    }
    let mut adoption: Vec<(Target, Vec<Vec<usize>>)> = Vec::new();
    let mut moved: HashSet<usize> = HashSet::new();
    for (adopted_target, mut group) in by_target {
        if group.len() < 2 {
            // A lone site stays a thread; a lone module-level file stays a file-level change.
            for site in group {
                if role[site.entry] != Role::Preamble {
                    kept.push((site.entry, site.steps));
                }
            }
            continue;
        }
        group.sort_by(|a, b| key(a.steps[0]).cmp(&key(b.steps[0])));
        let mut steps: Vec<Vec<usize>> = group.into_iter().map(|site| site.steps).collect();
        // What's adopted, read first when it has no place of its own (a moved module's code,
        // a resource): the symbol itself, or the file's module code or whole-file node.
        let (path, symbol) = &adopted_target;
        let head = (0..n).find(|&i| {
            drafts[i].path == *path
                && matches!(role[i], Role::Preamble | Role::Resource)
                && (symbol.is_empty() || drafts[i].symbol.as_deref() == Some(symbol.as_str()))
                && !steps.iter().flatten().any(|&s| s == i)
        });
        if let Some(h) = head {
            moved.insert(h);
            steps.insert(0, vec![h]);
        }
        adoption.push((adopted_target, steps));
    }
    adoption.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));

    // ── Removals ────────────────────────────────────────────────────────────────────────────
    let deleted = |i: usize| role[i] == Role::Deleted;
    let component = components(
        n,
        &deleted,
        &out_old
            .iter()
            .map(|d| d.iter().map(|t| (*t, EdgeKind::Reference)).collect())
            .collect::<Vec<_>>(),
    );
    let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in (0..n).filter(|&i| deleted(i)) {
        clusters.entry(component[i]).or_default().push(i);
    }
    let mut removals: Vec<(usize, Vec<usize>)> = clusters
        .into_values()
        .map(|members| {
            let local: HashMap<usize, usize> =
                members.iter().enumerate().map(|(p, &i)| (i, p)).collect();
            let deps: Vec<(usize, usize)> = members
                .iter()
                .flat_map(|&i| out_old[i].iter().map(move |&t| (i, t)))
                .collect();
            let adj = project(&deps, &local);
            let adj: Vec<Vec<usize>> = (0..members.len())
                .map(|p| adj.get(p).cloned().unwrap_or_default())
                .collect();
            let keys: Vec<_> = members.iter().map(|&i| key(i)).collect();
            let ordered: Vec<usize> = order_groups(&adj, &keys, deps_first)
                .into_iter()
                .flatten()
                .map(|p| members[p])
                .collect();
            let root = *members
                .iter()
                .max_by_key(|&&i| (in_old[i].len(), Reverse(key(i))))
                .unwrap_or(&members[0]);
            (root, ordered)
        })
        .collect();
    removals.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(key(a.0).cmp(&key(b.0))));
    // Lone one-step threads that only dropped deleted code move to their cluster.
    let cluster_of: HashMap<usize, usize> = removals
        .iter()
        .enumerate()
        .flat_map(|(c, (_, members))| members.iter().map(move |&m| (m, c)))
        .collect();
    let mut droppers: Vec<Vec<usize>> = vec![Vec::new(); removals.len()];
    kept.retain(|(_, steps)| {
        if steps.len() != 1 {
            return true;
        }
        let i = steps[0];
        let dropped = out_old[i].iter().filter_map(|t| cluster_of.get(t)).min();
        let only_dropping = out_new[i].iter().all(|(d, _)| !flow(*d));
        match dropped {
            Some(&c) if only_dropping => {
                droppers[c].push(i);
                false
            }
            _ => true,
        }
    });
    kept.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(key(a.0).cmp(&key(b.0))));

    // ── Section skeletons (tests and preambles go in afterwards) ────────────────────────────
    let display = |i: usize| -> String {
        drafts[i]
            .symbol
            .clone()
            .unwrap_or_else(|| drafts[i].path.rsplit('/').next().unwrap_or("").to_string())
    };
    let sorted = |pred: &dyn Fn(usize) -> bool| -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).filter(|&i| pred(i)).collect();
        v.sort_by_key(|&i| key(i));
        v
    };
    let mut sections: Vec<Draft> = Vec::new();
    let mut push = |kind: SectionKind, id: String, name: String, steps: Vec<usize>| {
        if !steps.is_empty() {
            sections.push(Draft {
                kind,
                id,
                name,
                steps,
            });
        }
    };
    push(
        SectionKind::Intro,
        "intro".into(),
        "Intro".into(),
        sorted(&|i| role[i] == Role::Doc),
    );
    // Concepts: dependencies first among themselves, whatever the reading direction.
    let concept_nodes = sorted(&|i| concept[i]);
    let local: HashMap<usize, usize> = concept_nodes
        .iter()
        .enumerate()
        .map(|(p, &i)| (i, p))
        .collect();
    let concept_deps: Vec<(usize, usize)> = concept_nodes
        .iter()
        .flat_map(|&i| out_new[i].iter().map(move |(t, _)| (i, *t)))
        .collect();
    let adj = project(&concept_deps, &local);
    let adj: Vec<Vec<usize>> = (0..concept_nodes.len())
        .map(|p| adj.get(p).cloned().unwrap_or_default())
        .collect();
    let keys: Vec<_> = concept_nodes.iter().map(|&i| key(i)).collect();
    push(
        SectionKind::Concepts,
        "concepts".into(),
        "New concepts".into(),
        order_groups(&adj, &keys, true)
            .into_iter()
            .flatten()
            .map(|p| concept_nodes[p])
            .collect(),
    );
    // A hub (composition) is read right after the last thread it composes.
    let thread_of: HashMap<usize, usize> = kept
        .iter()
        .enumerate()
        .flat_map(|(t, (_, steps))| steps.iter().map(move |&i| (i, t)))
        .collect();
    let mut compositions: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for h in sorted(&|i| hub[i]) {
        let last = out_new[h]
            .iter()
            .filter_map(|(d, _)| thread_of.get(d).copied())
            .max()
            .unwrap_or(kept.len().saturating_sub(1));
        compositions.entry(last).or_default().push(h);
    }
    if kept.is_empty() {
        for h in compositions.remove(&0).unwrap_or_default() {
            push(
                SectionKind::Composition,
                format!("composition:{}", drafts[h].id),
                display(h),
                vec![h],
            );
        }
    }
    for (t, (entry, steps)) in kept.into_iter().enumerate() {
        push(
            SectionKind::Thread,
            format!("thread:{}", drafts[entry].id),
            display(entry),
            steps,
        );
        for h in compositions.remove(&t).unwrap_or_default() {
            push(
                SectionKind::Composition,
                format!("composition:{}", drafts[h].id),
                display(h),
                vec![h],
            );
        }
    }
    for ((path, symbol), groups) in adoption {
        let shown = if symbol == "*" {
            // A folder: its last two segments.
            let segments: Vec<&str> = path.trim_end_matches('/').rsplit('/').take(2).collect();
            format!(
                "{}/",
                segments.into_iter().rev().collect::<Vec<_>>().join("/")
            )
        } else if symbol.is_empty() {
            path.rsplit('/').next().unwrap_or(&path).to_string()
        } else {
            symbol.clone()
        };
        push(
            SectionKind::Adoption,
            format!("adoption:{path}#{symbol}"),
            format!("Adopting {shown}"),
            groups.into_iter().flatten().collect(),
        );
    }
    for ((root, members), mut dropped) in removals.into_iter().zip(droppers) {
        dropped.sort_by_key(|&i| key(i));
        push(
            SectionKind::Removal,
            format!("removal:{}", drafts[root].id),
            format!("Removed {}", display(root)),
            members.into_iter().chain(dropped).collect(),
        );
    }
    push(
        SectionKind::Resources,
        "resources".into(),
        "Resources".into(),
        sorted(&|i| role[i] == Role::Resource && !moved.contains(&i)),
    );

    // ── Tests ───────────────────────────────────────────────────────────────────────────────
    let mut position: HashMap<usize, (usize, usize)> = HashMap::new();
    for (s, section) in sections.iter().enumerate() {
        for (p, &i) in section.steps.iter().enumerate() {
            position.insert(i, (s, p));
        }
    }
    let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut unplaced: Vec<usize> = Vec::new();
    for t in sorted(&|i| role[i] == Role::Test) {
        let mut direct: Vec<usize> = out_new[t]
            .iter()
            .map(|(d, _)| *d)
            .chain(out_old[t].iter().copied())
            .filter(|d| {
                position.contains_key(d)
                    && !concept[*d]
                    && matches!(role[*d], Role::Code | Role::Deleted)
            })
            .collect();
        direct.sort_unstable();
        direct.dedup();
        let in_sections: HashSet<usize> = direct.iter().map(|d| position[d].0).collect();
        let anchor = if in_sections.len() == 1 {
            direct.iter().copied().max_by_key(|d| position[d])
        } else {
            let pool: Vec<usize> = if direct.is_empty() {
                // Name matching looks at code only, never docs, resources or preambles.
                position
                    .keys()
                    .copied()
                    .filter(|&i| matches!(role[i], Role::Code | Role::Deleted))
                    .collect()
            } else {
                direct.clone()
            };
            best_name_match(&drafts[t], &pool, &drafts, &position)
        };
        match anchor {
            Some(a) => after.entry(a).or_default().push(t),
            None => unplaced.push(t),
        }
    }
    for section in &mut sections {
        let mut steps = Vec::with_capacity(section.steps.len());
        for &i in &section.steps {
            steps.push(i);
            if let Some(tests) = after.get(&i) {
                steps.extend(tests.iter().copied());
            }
        }
        section.steps = steps;
    }

    // ── Preambles, file-level changes, tests, noise ─────────────────────────────────────────
    let mut placed_files: HashSet<&str> = HashSet::new();
    let preambles: HashMap<&str, usize> = (0..n)
        .filter(|&i| role[i] == Role::Preamble)
        .map(|i| (drafts[i].path.as_str(), i))
        .collect();
    for section in &mut sections {
        let mut steps = Vec::with_capacity(section.steps.len());
        for &i in &section.steps {
            let path = drafts[i].path.as_str();
            let first = placed_files.insert(path);
            // A preamble listed itself (an adopting module-level change) isn't repeated.
            if first
                && role[i] != Role::Preamble
                && let Some(&p) = preambles.get(path)
            {
                steps.push(p);
            }
            steps.push(i);
        }
        section.steps = steps;
    }
    let file_level: Vec<usize> =
        sorted(&|i| role[i] == Role::Preamble && !placed_files.contains(drafts[i].path.as_str()));
    push_into(
        &mut sections,
        SectionKind::FileLevel,
        "file-level",
        "File-level changes",
        file_level,
    );
    unplaced.sort_by_key(|&i| key(i));
    push_into(
        &mut sections,
        SectionKind::Tests,
        "tests",
        "Tests",
        unplaced,
    );
    push_into(
        &mut sections,
        SectionKind::Noise,
        "noise",
        "Generated and noise",
        sorted(&|i| role[i] == Role::Noise),
    );

    build(drafts, &edges, sections, direction, &role)
}

fn push_into(
    sections: &mut Vec<Draft>,
    kind: SectionKind,
    id: &str,
    name: &str,
    steps: Vec<usize>,
) {
    if !steps.is_empty() {
        sections.push(Draft {
            kind,
            id: id.into(),
            name: name.into(),
            steps,
        });
    }
}

/// Depth-first from `start` over `deps`, appending newly visited nodes: post-order (what's
/// used first) or pre-order (the user first).
fn walk(
    start: usize,
    deps: &dyn Fn(usize) -> Vec<usize>,
    deps_first: bool,
    visited: &mut [bool],
    out: &mut Vec<usize>,
) {
    if visited[start] {
        return;
    }
    visited[start] = true;
    if !deps_first {
        out.push(start);
    }
    for d in deps(start) {
        walk(d, deps, deps_first, visited, out);
    }
    if deps_first {
        out.push(start);
    }
}

/// Connected components (undirected) of the nodes `keep` accepts, over `out` edges.
fn components(
    n: usize,
    keep: &dyn Fn(usize) -> bool,
    out: &[Vec<(usize, EdgeKind)>],
) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], x: usize) -> usize {
        let mut root = x;
        while parent[root] != root {
            root = parent[root];
        }
        let mut cur = x;
        while parent[cur] != root {
            let next = parent[cur];
            parent[cur] = root;
            cur = next;
        }
        root
    }
    for a in (0..n).filter(|&a| keep(a)) {
        for (b, _) in &out[a] {
            if keep(*b) {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, *b));
                if ra != rb {
                    parent[ra.max(rb)] = ra.min(rb);
                }
            }
        }
    }
    (0..n).map(|i| find(&mut parent, i)).collect()
}

// ── Name similarity ─────────────────────────────────────────────────────────────────────────

const STOPWORDS: &[&str] = &[
    "test", "tests", "describe", "it", "should", "spec", "py", "ts", "tsx", "js", "jsx", "the",
    "a", "an", "of", "for", "to", "and", "with", "when", "init", "self",
];

/// Lowercase words of an identifier or path segment: split on `_`, `.`, `-`, `/`, spaces and
/// camelCase boundaries; stopwords and one-letter words dropped.
fn words(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut current = String::new();
    let mut prev_lower = false;
    let flush = |current: &mut String, out: &mut BTreeSet<String>| {
        if current.len() > 1 && !STOPWORDS.contains(&current.as_str()) {
            out.insert(current.clone());
        }
        current.clear();
    };
    for c in text.chars() {
        if !c.is_alphanumeric() {
            flush(&mut current, &mut out);
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower {
            flush(&mut current, &mut out);
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        current.extend(c.to_lowercase());
    }
    flush(&mut current, &mut out);
    out
}

fn file_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// The step whose names a test's names cover best: all words of the step's own name (or its
/// class's, for a member) appear in the test's symbol and file name. A symbol match beats a
/// file-name match; ties go to the step read last.
fn best_name_match(
    test: &NodeDraft,
    pool: &[usize],
    drafts: &[NodeDraft],
    position: &HashMap<usize, (usize, usize)>,
) -> Option<usize> {
    let mut test_words = words(file_stem(&test.path));
    if let Some(symbol) = &test.symbol {
        test_words.extend(words(symbol));
    }
    if test_words.is_empty() {
        return None;
    }
    let specific = |w: &BTreeSet<String>| w.len() >= 2 || w.iter().any(|x| x.len() >= 5);
    let score = |i: usize| -> usize {
        let d = &drafts[i];
        let mut best = 0;
        if let Some(symbol) = &d.symbol {
            let mut segments = symbol.rsplit('.');
            let own = words(segments.next().unwrap_or(""));
            if specific(&own) && own.is_subset(&test_words) {
                best = best.max(100 + own.len());
            }
            if let Some(class) = segments.next() {
                let class_words = words(class);
                if specific(&class_words) && class_words.is_subset(&test_words) {
                    best = best.max(50 + class_words.len());
                }
            }
        }
        let stem = words(file_stem(&d.path));
        if specific(&stem) && stem.is_subset(&test_words) {
            best = best.max(stem.len());
        }
        best
    };
    pool.iter()
        .copied()
        .filter_map(|i| {
            let s = score(i);
            (s > 0).then_some((s, position.get(&i).copied(), i))
        })
        .max()
        .map(|(_, _, i)| i)
}

// ── Output ──────────────────────────────────────────────────────────────────────────────────

fn build(
    drafts: Vec<NodeDraft>,
    edges: &[Edge],
    sections: Vec<Draft>,
    direction: Direction,
    role: &[Role],
) -> Structure {
    let n = drafts.len();
    let key = |i: usize| {
        (
            drafts[i].path.as_str(),
            drafts[i].position,
            drafts[i].id.as_str(),
        )
    };

    // Cycles among the new-side dependencies.
    let all: HashMap<usize, usize> = (0..n).map(|i| (i, i)).collect();
    let deps: Vec<(usize, usize)> = edges
        .iter()
        .filter(|e| !e.removed && e.kind != EdgeKind::Member)
        .map(|e| (e.from, e.to))
        .collect();
    let adj = project(&deps, &all);
    let adj: Vec<Vec<usize>> = (0..n)
        .map(|p| adj.get(p).cloned().unwrap_or_default())
        .collect();
    let keys: Vec<_> = (0..n).map(key).collect();
    let mut cycle: Vec<Option<u32>> = vec![None; n];
    let mut next_cycle = 0;
    for group in order_groups(&adj, &keys, true) {
        if group.len() > 1 {
            for &i in &group {
                cycle[i] = Some(next_cycle);
            }
            next_cycle += 1;
        }
    }

    let link = |e: &Edge, other: usize| NodeLink {
        node: drafts[other].id.clone(),
        via: e.via.clone(),
        kind: match e.kind {
            EdgeKind::Reference => LinkKind::Reference,
            EdgeKind::Member => LinkKind::Member,
            EdgeKind::Inherits => LinkKind::Inherits,
        },
        removed: e.removed,
    };
    let mut depends_on: Vec<Vec<(usize, NodeLink)>> = vec![Vec::new(); n];
    let mut used_by: Vec<Vec<(usize, NodeLink)>> = vec![Vec::new(); n];
    for e in edges.iter().filter(|e| e.from != e.to) {
        depends_on[e.from].push((e.to, link(e, e.to)));
        used_by[e.to].push((e.from, link(e, e.from)));
    }
    for links in depends_on.iter_mut().chain(used_by.iter_mut()) {
        links.sort_by(|a, b| key(a.0).cmp(&key(b.0)).then(a.1.removed.cmp(&b.1.removed)));
    }

    // "Also in": the other sections holding a file.
    let mut sections_of_path: HashMap<String, BTreeSet<usize>> = HashMap::new();
    for (s, section) in sections.iter().enumerate() {
        for &i in &section.steps {
            sections_of_path
                .entry(drafts[i].path.clone())
                .or_default()
                .insert(s);
        }
    }
    let refs: Vec<SectionRef> = sections
        .iter()
        .enumerate()
        .map(|(s, d)| SectionRef {
            number: s as u32 + 1,
            name: d.name.clone(),
        })
        .collect();
    let also_in = |path: &str, here: usize| -> Vec<SectionRef> {
        sections_of_path
            .get(path)
            .into_iter()
            .flatten()
            .filter(|&&s| s != here)
            .map(|&s| refs[s].clone())
            .collect()
    };

    let test_flag: Vec<bool> = role.iter().map(|r| *r == Role::Test).collect();
    let mut slots: Vec<Option<NodeDraft>> = drafts.into_iter().map(Some).collect();
    let mut depends_on: Vec<Option<Vec<(usize, NodeLink)>>> =
        depends_on.into_iter().map(Some).collect();
    let mut used_by: Vec<Option<Vec<(usize, NodeLink)>>> = used_by.into_iter().map(Some).collect();
    let mut placed = vec![false; n];
    let sections = sections
        .into_iter()
        .enumerate()
        .map(|(s, draft)| {
            let mut modules: Vec<ModuleGroup> = Vec::new();
            for i in draft.steps {
                // A node is listed once; a repeat (shouldn't happen) is skipped.
                if placed[i] {
                    continue;
                }
                placed[i] = true;
                let Some(d) = slots[i].take() else { continue };
                let node = Node {
                    id: d.id,
                    kind: d.kind,
                    symbol: d.symbol,
                    path: d.path.clone(),
                    span: d.span,
                    blocks: d.blocks,
                    depends_on: depends_on[i]
                        .take()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(_, l)| l)
                        .collect(),
                    used_by: used_by[i]
                        .take()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(_, l)| l)
                        .collect(),
                    cycle: cycle[i],
                    test: test_flag[i],
                    also_in: also_in(&d.path, s),
                };
                let module = module_of(&d.path);
                if modules.last().is_none_or(|m| m.name != module) {
                    modules.push(ModuleGroup {
                        name: module,
                        files: Vec::new(),
                    });
                }
                let files = &mut modules.last_mut().expect("a module").files;
                if files.last().is_none_or(|f| f.path != d.path) {
                    files.push(FileGroup {
                        path: d.path.clone(),
                        nodes: Vec::new(),
                        also_in: also_in(&d.path, s),
                    });
                }
                files.last_mut().expect("a file").nodes.push(node);
            }
            Section {
                number: s as u32 + 1,
                id: draft.id,
                kind: draft.kind,
                name: draft.name,
                modules,
            }
        })
        .collect();
    Structure {
        direction,
        sections,
    }
}
