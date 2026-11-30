//! Attributing a file's change blocks to nodes.
//!
//! - A block goes to the smallest symbol containing all its non-blank lines (a symbol's range
//!   includes its decorators and directly preceding comments). The new side decides; pure
//!   deletions use the old side, and a deleted symbol that no longer exists becomes its own
//!   node with an old-side span.
//! - Blocks outside every symbol go to the file's module-level node. That includes blocks
//!   spanning several symbols (an added file is a single block); the module node then stands
//!   for the symbols it overlaps.
//! - Import-only blocks go to the first changed symbol (by position) that uses one of the
//!   names the block imports or stops importing, else to the module-level node.
//! - Noise files, unparsed languages, files that don't parse on a side some block needs, and
//!   files whose blocks carry no lines (renames, binary changes) become one whole-file node.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::input::{BlockId, ChangedFile, LineRange};
use crate::lang::Lang;
use crate::model::{LineSpan, NodeId, NodeKind, Side};
use crate::syntax::{self, FileSyntax, Ref, SymbolKind};

pub(crate) struct NodeDraft {
    pub id: NodeId,
    pub path: String,
    pub kind: NodeKind,
    pub symbol: Option<String>,
    pub span: Option<LineSpan>,
    pub blocks: Vec<BlockId>,
    /// Tie-break position within the file (module and file nodes first).
    pub position: u32,
    /// References to resolve into dependencies, each with the class `self`/`this` means there.
    /// Empty for whole-file nodes and deleted symbols.
    pub refs: Vec<(Ref, Option<String>)>,
    /// References the symbol made on the old side (a deleted symbol, or a changed one as it
    /// was), resolved against the base revision to find who used deleted code.
    pub old_refs: Vec<(Ref, Option<String>)>,
    /// From a noise file (lockfile, generated code).
    pub noise: bool,
    /// Existed before the change too (a modified symbol, the module code of a modified file, a
    /// deleted symbol). Only such code can *adopt* something.
    pub existed: bool,
    /// For a module node: symbols its blocks overlap that have no node of their own (e.g.
    /// every function of an added file, which is one block). References to them land here.
    pub covers: Vec<String>,
}

pub(crate) struct FileNodes {
    pub nodes: Vec<NodeDraft>,
    /// The file's new-side syntax, reused when resolving references.
    pub new_syntax: Option<Rc<FileSyntax>>,
    /// The file's old-side syntax, reused when resolving old-side references.
    pub old_syntax: Option<Rc<FileSyntax>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Module,
    New(String),
    Old(String),
}

pub(crate) fn file_nodes(file: &ChangedFile) -> FileNodes {
    let lang = Lang::for_path(&file.path).filter(|_| !file.noise);
    let parse = |source: &Option<String>| match (lang, source) {
        (Some(lang), Some(text)) => syntax::parse(lang, text),
        _ => None,
    };
    let new_syn = parse(&file.new_source).map(Rc::new);
    let old_syn = parse(&file.old_source).map(Rc::new);
    if file.blocks.is_empty() {
        return FileNodes {
            nodes: Vec::new(),
            new_syntax: new_syn,
            old_syntax: old_syn,
        };
    }
    let needs_new = file.blocks.iter().any(|b| !b.new.is_empty());
    let needs_old = file
        .blocks
        .iter()
        .any(|b| b.new.is_empty() && !b.old.is_empty());
    let unusable = lang.is_none()
        || !(needs_new || needs_old)
        || (needs_new && new_syn.is_none())
        || (needs_old && old_syn.is_none());
    if unusable {
        return FileNodes {
            nodes: vec![whole_file(file)],
            new_syntax: new_syn,
            old_syntax: old_syn,
        };
    }

    let attribution = Attribution {
        file,
        new_syn: new_syn.as_deref(),
        old_syn: old_syn.as_deref(),
        new_lines: file
            .new_source
            .as_deref()
            .map(|s| s.lines().collect())
            .unwrap_or_default(),
        old_lines: file
            .old_source
            .as_deref()
            .map(|s| s.lines().collect())
            .unwrap_or_default(),
    };
    let nodes = attribution.nodes();
    FileNodes {
        nodes,
        new_syntax: new_syn,
        old_syntax: old_syn,
    }
}

struct Attribution<'a> {
    file: &'a ChangedFile,
    new_syn: Option<&'a FileSyntax>,
    old_syn: Option<&'a FileSyntax>,
    new_lines: Vec<&'a str>,
    old_lines: Vec<&'a str>,
}

impl Attribution<'_> {
    fn nodes(&self) -> Vec<NodeDraft> {
        let mut slots: BTreeMap<Slot, Vec<usize>> = BTreeMap::new();
        let mut import_blocks = Vec::new();
        for (i, block) in self.file.blocks.iter().enumerate() {
            match self.slot_for(block.old, block.new) {
                Some(slot) => slots.entry(slot).or_default().push(i),
                None => import_blocks.push(i),
            }
        }

        let symbol_nodes: BTreeSet<String> = slots
            .keys()
            .filter_map(|s| match s {
                Slot::New(q) => Some(q.clone()),
                _ => None,
            })
            .collect();
        let mut module_imports = BTreeSet::new();
        // Candidates in file order: new-side symbols, then deleted ones.
        let mut candidates: Vec<(u32, u32, Slot)> = slots
            .keys()
            .filter_map(|slot| match slot {
                Slot::New(q) => Some((
                    0,
                    self.span_of(self.new_syn?, q, Side::New)?.start,
                    slot.clone(),
                )),
                Slot::Old(q) => Some((
                    1,
                    self.span_of(self.old_syn?, q, Side::Old)?.start,
                    slot.clone(),
                )),
                Slot::Module => None,
            })
            .collect();
        candidates.sort();
        for i in import_blocks {
            let names = self.imported_names(i);
            let user = candidates.iter().find(|(_, _, slot)| {
                let heads = self.used_names(slot, &symbol_nodes);
                names.iter().any(|n| heads.contains(n))
            });
            match user {
                Some((_, _, slot)) => slots.entry(slot.clone()).or_default().push(i),
                None => {
                    module_imports.extend(names);
                    slots.entry(Slot::Module).or_default().push(i);
                }
            }
        }

        let covered = slots
            .get(&Slot::Module)
            .map(|b| self.covered_symbols(b, &symbol_nodes))
            .unwrap_or_default();
        slots
            .into_iter()
            .map(|(slot, mut blocks)| {
                blocks.sort_unstable();
                let blocks = blocks
                    .into_iter()
                    .map(|i| self.file.blocks[i].id.clone())
                    .collect();
                self.draft(slot, blocks, &symbol_nodes, &module_imports, &covered)
            })
            .collect()
    }

    /// New-side symbols overlapping the non-blank lines of `blocks` that aren't nodes.
    fn covered_symbols(
        &self,
        blocks: &[usize],
        symbol_nodes: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let Some(syn) = self.new_syn else {
            return BTreeSet::new();
        };
        let mut covered = BTreeSet::new();
        for &i in blocks {
            let lines = significant_lines(&self.new_lines, self.file.blocks[i].new);
            for symbol in &syn.symbols {
                let overlaps = lines
                    .iter()
                    .any(|l| symbol.attr_start <= *l && *l <= symbol.end);
                if overlaps && !symbol_nodes.contains(&symbol.qualified) {
                    covered.insert(symbol.qualified.clone());
                }
            }
        }
        covered
    }

    /// The slot for a block, or `None` for an import-only block.
    fn slot_for(&self, old: LineRange, new: LineRange) -> Option<Slot> {
        if old.is_empty() && new.is_empty() {
            return Some(Slot::Module);
        }
        let (syn, lines, range, side) = if !new.is_empty() {
            (self.new_syn, &self.new_lines, new, Side::New)
        } else {
            (self.old_syn, &self.old_lines, old, Side::Old)
        };
        let Some(syn) = syn else {
            return Some(Slot::Module);
        };
        let lines = significant_lines(lines, range);
        if lines.is_empty() {
            return Some(Slot::Module);
        }
        if lines.iter().all(|l| syn.is_import_line(*l)) {
            return None;
        }
        let Some(qualified) = smallest_symbol(syn, &lines) else {
            return Some(Slot::Module);
        };
        let exists_now =
            side == Side::New || self.new_syn.is_some_and(|s| s.has_symbol(&qualified));
        Some(if exists_now {
            Slot::New(qualified)
        } else {
            Slot::Old(qualified)
        })
    }

    /// Names an import-only block adds or removes; all names it touches if it only reorders
    /// or reformats them.
    fn imported_names(&self, block: usize) -> BTreeSet<String> {
        let block = &self.file.blocks[block];
        let names = |syn: Option<&FileSyntax>, range: LineRange| match syn {
            Some(syn) if !range.is_empty() => syn.imported_names(range.lines()),
            _ => BTreeSet::new(),
        };
        let new = names(self.new_syn, block.new);
        let old = names(self.old_syn, block.old);
        let changed: BTreeSet<String> = new.symmetric_difference(&old).cloned().collect();
        if changed.is_empty() {
            new.union(&old).cloned().collect()
        } else {
            changed
        }
    }

    /// First segments of the references a symbol slot makes, on both sides.
    fn used_names(&self, slot: &Slot, symbol_nodes: &BTreeSet<String>) -> BTreeSet<String> {
        let mut refs = Vec::new();
        match slot {
            Slot::New(q) => {
                if let Some(syn) = self.new_syn {
                    refs.extend(owned_refs(syn, q, symbol_nodes));
                }
                if let Some(syn) = self.old_syn {
                    refs.extend(owned_refs(syn, q, symbol_nodes));
                }
            }
            Slot::Old(q) => {
                if let Some(syn) = self.old_syn {
                    refs.extend(owned_refs(syn, q, &BTreeSet::new()));
                }
            }
            Slot::Module => {}
        }
        refs.iter().map(|(r, _)| r.head().to_string()).collect()
    }

    fn span_of(&self, syn: &FileSyntax, qualified: &str, side: Side) -> Option<LineSpan> {
        let defs = syn.symbols.iter().filter(|s| s.qualified == qualified);
        let (start, end) = defs.fold(None, |acc: Option<(u32, u32)>, s| {
            Some(acc.map_or((s.start, s.end), |(a, b)| (a.min(s.start), b.max(s.end))))
        })?;
        Some(LineSpan { side, start, end })
    }

    fn draft(
        &self,
        slot: Slot,
        blocks: Vec<BlockId>,
        symbol_nodes: &BTreeSet<String>,
        module_imports: &BTreeSet<String>,
        covered: &BTreeSet<String>,
    ) -> NodeDraft {
        let path = self.file.path.clone();
        let (q, syn, side) = match slot {
            Slot::Module => {
                let mut refs: Vec<(Ref, Option<String>)> = Vec::new();
                // What the module-level code used before: its module references and the
                // names the changed import lines imported then.
                let mut old_refs: Vec<(Ref, Option<String>)> = Vec::new();
                if let Some(syn) = self.old_syn {
                    old_refs.extend(syn.module_refs.iter().map(|r| (r.clone(), None)));
                    old_refs.extend(module_imports.iter().map(|n| (Ref(vec![n.clone()]), None)));
                }
                if let Some(syn) = self.new_syn {
                    refs.extend(syn.module_refs.iter().map(|r| (r.clone(), None)));
                    refs.extend(module_imports.iter().map(|n| (Ref(vec![n.clone()]), None)));
                    for symbol in syn
                        .symbols
                        .iter()
                        .filter(|s| covered.contains(&s.qualified))
                    {
                        refs.extend(
                            symbol
                                .refs
                                .iter()
                                .map(|r| (r.clone(), symbol.self_class.clone())),
                        );
                    }
                }
                return NodeDraft {
                    id: format!("{path}#module"),
                    path,
                    kind: NodeKind::Module,
                    symbol: None,
                    span: None,
                    blocks,
                    position: 0,
                    refs,
                    old_refs,
                    noise: false,
                    existed: self.file.old_source.is_some() && self.file.new_source.is_some(),
                    covers: covered.iter().cloned().collect(),
                };
            }
            Slot::New(q) => (q, self.new_syn, Side::New),
            Slot::Old(q) => (q, self.old_syn, Side::Old),
        };
        let def = syn.and_then(|s| s.symbol_index(&q).map(|i| &s.symbols[i]));
        let kind = def.map_or(NodeKind::Function, |d| node_kind(d.kind));
        let span = syn.and_then(|s| self.span_of(s, &q, side));
        // Deleted symbols have no dependencies at the revision; what they (and changed
        // symbols, as they were) used on the base revision comes from the old side.
        let refs = match (side, syn) {
            (Side::New, Some(syn)) => owned_refs(syn, &q, symbol_nodes),
            _ => Vec::new(),
        };
        let existed = self.old_syn.is_some_and(|old| old.has_symbol(&q));
        let old_refs = match self.old_syn {
            Some(old) if existed => owned_refs(old, &q, symbol_nodes),
            _ => Vec::new(),
        };
        NodeDraft {
            id: symbol_id(&path, kind, &q),
            path,
            kind,
            symbol: Some(q),
            position: span.map_or(0, |s| s.start),
            span,
            blocks,
            refs,
            old_refs,
            noise: false,
            existed,
            covers: Vec::new(),
        }
    }
}

fn whole_file(file: &ChangedFile) -> NodeDraft {
    let span = [(Side::New, &file.new_source), (Side::Old, &file.old_source)]
        .into_iter()
        .find_map(|(side, src)| {
            let count = src.as_deref()?.lines().count() as u32;
            (count > 0).then_some(LineSpan {
                side,
                start: 1,
                end: count,
            })
        });
    NodeDraft {
        id: format!("{}#file", file.path),
        path: file.path.clone(),
        kind: NodeKind::File,
        symbol: None,
        span,
        blocks: file.blocks.iter().map(|b| b.id.clone()).collect(),
        position: 0,
        refs: Vec::new(),
        old_refs: Vec::new(),
        noise: file.noise,
        existed: file.old_source.is_some() && file.new_source.is_some(),
        covers: Vec::new(),
    }
}

fn symbol_id(path: &str, kind: NodeKind, qualified: &str) -> NodeId {
    format!("{path}#{}:{qualified}", kind.as_str())
}

fn node_kind(kind: SymbolKind) -> NodeKind {
    match kind {
        SymbolKind::Function => NodeKind::Function,
        SymbolKind::Method => NodeKind::Method,
        SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum => NodeKind::Class,
        SymbolKind::Component => NodeKind::Component,
        SymbolKind::Hook => NodeKind::Hook,
    }
}

/// Non-blank lines of `range` (all of its lines if every one is blank), clipped to the file.
fn significant_lines(lines: &[&str], range: LineRange) -> Vec<u32> {
    let in_file = range.lines();
    let last = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    let all: Vec<u32> = (in_file.start.max(1)..in_file.end.min(last.saturating_add(1))).collect();
    let significant: Vec<u32> = all
        .iter()
        .copied()
        .filter(|l| !lines[*l as usize - 1].trim().is_empty())
        .collect();
    if significant.is_empty() {
        all
    } else {
        significant
    }
}

/// The innermost symbol containing all of `lines`.
fn smallest_symbol(syn: &FileSyntax, lines: &[u32]) -> Option<String> {
    let (lo, hi) = (*lines.iter().min()?, *lines.iter().max()?);
    syn.symbols
        .iter()
        .filter(|s| s.attr_start <= lo && hi <= s.end)
        .min_by_key(|s| (std::cmp::Reverse(s.depth), s.end - s.attr_start))
        .map(|s| s.qualified.clone())
}

/// References of the symbol(s) named `qualified`, plus those of nested symbols that aren't
/// nodes of their own (an unchanged method is part of its changed class).
fn owned_refs(
    syn: &FileSyntax,
    qualified: &str,
    nodes: &BTreeSet<String>,
) -> Vec<(Ref, Option<String>)> {
    let roots: Vec<usize> = (0..syn.symbols.len())
        .filter(|&i| syn.symbols[i].qualified == qualified)
        .collect();
    let owned = |i: usize| {
        let mut cur = Some(i);
        while let Some(c) = cur {
            if roots.contains(&c) {
                return true;
            }
            if nodes.contains(&syn.symbols[c].qualified) {
                return false;
            }
            cur = syn.symbols[c].parent;
        }
        false
    };
    (0..syn.symbols.len())
        .filter(|&i| owned(i))
        .flat_map(|i| {
            let s = &syn.symbols[i];
            s.refs
                .iter()
                .map(move |r| (r.clone(), s.self_class.clone()))
        })
        .collect()
}
