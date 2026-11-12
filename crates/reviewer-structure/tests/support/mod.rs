//! Test support: an in-memory repository at the revision and at the base, plus the PR's changed
//! files with change blocks computed by a small zero-context line diff (no git needed).

#![allow(dead_code)]

pub mod fixtures;

use reviewer_structure::{
    ChangeBlock, ChangedFile, Direction, LineRange, MemorySource, Node, Section, SectionKind,
    Structure, StructureOptions, build_structure,
};

#[derive(Clone, Default)]
pub struct Fixture {
    /// The repository at the revision.
    pub source: MemorySource,
    /// The repository at the base (merge base).
    pub base: MemorySource,
    pub files: Vec<ChangedFile>,
}

impl Fixture {
    pub fn new() -> Self {
        Self::default()
    }

    /// A file the PR doesn't touch.
    pub fn unchanged(mut self, path: &str, text: &str) -> Self {
        self.source.insert(path, src(text));
        self.base.insert(path, src(text));
        self
    }

    pub fn modified(self, path: &str, old: &str, new: &str) -> Self {
        self.change(path, Some(old), Some(new), false)
    }

    pub fn added(self, path: &str, new: &str) -> Self {
        self.change(path, None, Some(new), false)
    }

    pub fn deleted(self, path: &str, old: &str) -> Self {
        self.change(path, Some(old), None, false)
    }

    pub fn noise(self, path: &str, old: &str, new: &str) -> Self {
        self.change(path, Some(old), Some(new), true)
    }

    /// A file whose only block carries no lines (a pure rename).
    pub fn renamed(mut self, path: &str, text: &str) -> Self {
        self.source.insert(path, src(text));
        self.base.insert(path, src(text));
        self.files.push(ChangedFile {
            path: path.into(),
            old_source: Some(src(text)),
            new_source: Some(src(text)),
            noise: false,
            blocks: vec![ChangeBlock {
                id: format!("{path}@rename"),
                old: LineRange::EMPTY,
                new: LineRange::EMPTY,
            }],
        });
        self
    }

    fn change(mut self, path: &str, old: Option<&str>, new: Option<&str>, noise: bool) -> Self {
        let (old, new) = (old.map(src), new.map(src));
        if let Some(new) = &new {
            self.source.insert(path, new.clone());
        }
        if let Some(old) = &old {
            self.base.insert(path, old.clone());
        }
        let blocks = diff_blocks(
            path,
            old.as_deref().unwrap_or(""),
            new.as_deref().unwrap_or(""),
        );
        self.files.push(ChangedFile {
            path: path.into(),
            old_source: old,
            new_source: new,
            noise,
            blocks,
        });
        self
    }

    pub fn build(&self) -> Structure {
        self.build_with(&StructureOptions::default())
    }

    pub fn build_with(&self, options: &StructureOptions) -> Structure {
        build_structure(&self.files, &self.source, Some(&self.base), options)
            .expect("structure builds")
    }

    /// Without the base revision: no old-side edges.
    pub fn build_without_base(&self) -> Structure {
        build_structure(
            &self.files,
            &self.source,
            None,
            &StructureOptions::default(),
        )
        .expect("structure builds")
    }

    pub fn entry_points_first(&self) -> Structure {
        self.build_with(&StructureOptions {
            direction: Direction::EntryPointsFirst,
            ..Default::default()
        })
    }

    pub fn with_test_globs(&self, globs: &[&str]) -> Structure {
        self.build_with(&StructureOptions {
            test_globs: globs.iter().map(|g| g.to_string()).collect(),
            ..Default::default()
        })
    }

    /// The change block ids of a file, in order.
    pub fn block_ids(&self, path: &str) -> Vec<String> {
        let file = self
            .files
            .iter()
            .find(|f| f.path == path)
            .expect("changed file");
        file.blocks.iter().map(|b| b.id.clone()).collect()
    }
}

/// Fixture sources are written flush-left after an opening newline.
fn src(text: &str) -> String {
    text.strip_prefix('\n').unwrap_or(text).to_string()
}

/// Zero-context change blocks between two texts (ids `<path>@<n>`), with git's convention
/// for empty sides: `start` is the line before the change.
pub fn diff_blocks(path: &str, old: &str, new: &str) -> Vec<ChangeBlock> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut blocks = Vec::new();
    // (old lines consumed before the block, new lines consumed before, removed, added)
    let mut current: Option<(usize, usize, usize, usize)> = None;
    let flush = |current: &mut Option<(usize, usize, usize, usize)>,
                 blocks: &mut Vec<ChangeBlock>| {
        if let Some((o, nw, removed, added)) = current.take() {
            let side = |before: usize, count: usize| {
                if count == 0 {
                    LineRange::new(before as u32, 0)
                } else {
                    LineRange::new(before as u32 + 1, count as u32)
                }
            };
            blocks.push(ChangeBlock {
                id: format!("{path}@{}", blocks.len() + 1),
                old: side(o, removed),
                new: side(nw, added),
            });
        }
    };
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            flush(&mut current, &mut blocks);
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            current.get_or_insert((i, j, 0, 0)).3 += 1;
            j += 1;
        } else {
            current.get_or_insert((i, j, 0, 0)).2 += 1;
            i += 1;
        }
    }
    flush(&mut current, &mut blocks);
    blocks
}

// --- reading a structure -----------------------------------------------------------------

/// Sections as `kind: name`, in reading order.
pub fn sections(s: &Structure) -> Vec<String> {
    s.sections
        .iter()
        .map(|x| format!("{}: {}", kind(x.kind), x.name))
        .collect()
}

pub fn kind(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Intro => "intro",
        SectionKind::Concepts => "concepts",
        SectionKind::Thread => "thread",
        SectionKind::Adoption => "adoption",
        SectionKind::Removal => "removal",
        SectionKind::Composition => "composition",
        SectionKind::Resources => "resources",
        SectionKind::FileLevel => "file-level",
        SectionKind::Tests => "tests",
        SectionKind::Noise => "noise",
    }
}

pub fn section<'s>(s: &'s Structure, name: &str) -> &'s Section {
    s.sections
        .iter()
        .find(|x| x.name == name || format!("{}: {}", kind(x.kind), x.name) == name)
        .unwrap_or_else(|| panic!("no section {name}; sections: {:#?}", sections(s)))
}

/// Prints the flow (for writing tests).
pub fn dump(s: &Structure) -> String {
    let mut out = String::new();
    for x in &s.sections {
        out.push_str(&format!("{}: {}\n", kind(x.kind), x.name));
        for id in x
            .modules
            .iter()
            .flat_map(|m| &m.files)
            .flat_map(|f| &f.nodes)
            .map(|n| &n.id)
        {
            out.push_str(&format!("    {id}\n"));
        }
    }
    out
}

pub fn node<'s>(s: &'s Structure, id: &str) -> &'s Node {
    s.node(id)
        .unwrap_or_else(|| panic!("no node {id}; nodes: {:#?}", node_ids(s)))
}

/// Node ids in reading order.
pub fn node_ids(s: &Structure) -> Vec<String> {
    s.nodes().map(|n| n.id.clone()).collect()
}

/// Node ids of one section (by name, or `kind: name`) in reading order.
pub fn section_node_ids(s: &Structure, name: &str) -> Vec<String> {
    section(s, name)
        .modules
        .iter()
        .flat_map(|m| &m.files)
        .flat_map(|f| &f.nodes)
        .map(|n| n.id.clone())
        .collect()
}

pub fn depends_on(s: &Structure, id: &str) -> Vec<String> {
    node(s, id)
        .depends_on
        .iter()
        .map(|l| l.node.clone())
        .collect()
}

pub fn used_by(s: &Structure, id: &str) -> Vec<String> {
    node(s, id).used_by.iter().map(|l| l.node.clone()).collect()
}

/// Position of a node in reading order.
pub fn position(s: &Structure, id: &str) -> usize {
    s.nodes()
        .position(|n| n.id == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}
