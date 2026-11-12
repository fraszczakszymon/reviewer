//! Dev tool: prints a followed PR's Guided flow as text, to tune the engine on real PRs.
//!
//! Run it on a *copy* of the app's database (never the live one):
//!
//! ```sh
//! sqlite3 "$HOME/Library/Application Support/io.fraszczakszymon.reviewer/reviewer.sqlite3" \
//!   ".backup '/tmp/reviewer-copy/reviewer.sqlite3'"
//! cargo run -q -p reviewer-core --example flow_dump -- /tmp/reviewer-copy <repository id> <PR>
//! ```
//!
//! Add `entry` as a fourth argument to read entry points first.

use reviewer_core::{Core, CoreConfig, ReadingDirection, RepositoryId};
use reviewer_structure::{LinkKind, Node, NodeKind, SectionKind, Side};

fn short(path: &str) -> String {
    match path.find("modules/") {
        Some(i) => path[i + "modules/".len()..].to_string(),
        None => path.to_string(),
    }
}

fn name(node: &Node) -> String {
    match node.kind {
        NodeKind::Module => "(imports, constants)".into(),
        NodeKind::File => "(whole file)".into(),
        _ => node.symbol.clone().unwrap_or_default(),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(repo), Some(number)) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: flow_dump <data dir copy> <repository id> <PR number> [entry]");
        std::process::exit(2);
    };
    let direction = match args.next().as_deref() {
        Some("entry") => ReadingDirection::EntryPointsFirst,
        _ => ReadingDirection::DependenciesFirst,
    };
    let core = Core::open(CoreConfig::new(dir)).expect("open the database copy");
    let built = core
        .pr_structure(
            RepositoryId(repo.parse().expect("repository id")),
            number.parse().expect("PR number"),
            direction,
        )
        .expect("structure");
    let s = &built.structure;
    let names: std::collections::HashMap<&str, String> =
        s.nodes().map(|n| (n.id.as_str(), name(n))).collect();
    let count = |kind: SectionKind| s.sections.iter().filter(|x| x.kind == kind).count();
    let steps = |kind: SectionKind| -> usize {
        s.sections
            .iter()
            .filter(|x| x.kind == kind)
            .flat_map(|x| &x.modules)
            .flat_map(|m| &m.files)
            .map(|f| f.nodes.len())
            .sum()
    };
    let single = s
        .sections
        .iter()
        .filter(|x| {
            x.kind == SectionKind::Thread
                && x.modules
                    .iter()
                    .flat_map(|m| &m.files)
                    .map(|f| f.nodes.len())
                    .sum::<usize>()
                    == 1
        })
        .count();
    println!(
        "#{number}: {} nodes · {} threads ({single} single steps) · {} adoption groups ({} steps) · {} removal clusters · tests left over {}",
        s.nodes().count(),
        count(SectionKind::Thread),
        count(SectionKind::Adoption),
        steps(SectionKind::Adoption),
        count(SectionKind::Removal),
        steps(SectionKind::Tests),
    );
    let mut step = 0;
    for section in &s.sections {
        println!(
            "\n{}. {:?} — {}",
            section.number, section.kind, section.name
        );
        for module in &section.modules {
            for file in &module.files {
                for (k, node) in file.nodes.iter().enumerate() {
                    step += 1;
                    let label = if k == 0 {
                        short(&file.path)
                    } else {
                        "  ⋮".into()
                    };
                    let mark = if node.test {
                        "✓ "
                    } else if node.span.is_some_and(|s| s.side == Side::Old) {
                        "✗ "
                    } else {
                        ""
                    };
                    let uses: Vec<String> = node
                        .depends_on
                        .iter()
                        .filter(|l| l.kind != LinkKind::Member)
                        .map(|l| {
                            let n = names.get(l.node.as_str()).cloned().unwrap_or_default();
                            if l.removed { format!("✗{n}") } else { n }
                        })
                        .collect();
                    let more = if uses.len() > 3 {
                        format!(" +{}", uses.len() - 3)
                    } else {
                        String::new()
                    };
                    let uses = if uses.is_empty() || node.test {
                        String::new()
                    } else {
                        format!(
                            "   ← {}{more}",
                            uses.into_iter().take(3).collect::<Vec<_>>().join(", ")
                        )
                    };
                    println!("{step:>4}. {mark}{label} :: {}{uses}", name(node));
                }
            }
        }
    }
}
