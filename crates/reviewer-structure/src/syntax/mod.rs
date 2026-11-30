//! Per-file syntax facts extracted with tree-sitter: symbols with their line ranges and the
//! names they reference, import bindings, exports and module-level names. Everything later
//! stages need, without keeping trees around.

mod csharp;
mod go;
mod java;
mod kotlin;
mod php;
mod python;
mod typescript;

use std::collections::{BTreeSet, HashSet};

use tree_sitter::{Node, Parser};

use crate::lang::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SymbolKind {
    Function,
    Method,
    /// A class, a Go struct, a Kotlin object, a record.
    Class,
    /// An interface with members (Go, Java, Kotlin, C#, PHP; also a PHP trait). TS interfaces
    /// are names.
    Interface,
    /// An enum with a body (Java, Kotlin, C#, PHP). TS enums are names.
    Enum,
    Component,
    Hook,
}

/// A reference as written: a name, or a dotted chain such as `models.Shift` or `self.compute`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ref(pub Vec<String>);

impl Ref {
    pub(crate) fn head(&self) -> &str {
        self.0.first().map(String::as_str).unwrap_or("")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SymbolDef {
    /// Dotted name within the file, e.g. `ShiftCalculator.compute`.
    pub qualified: String,
    pub kind: SymbolKind,
    /// First line of the definition, including decorators and an `export` keyword.
    pub start: u32,
    /// First line used when attributing change blocks: `start` extended over directly
    /// preceding comments (and decorators that the grammar keeps as siblings).
    pub attr_start: u32,
    pub end: u32,
    /// Nesting depth: 0 for module-level symbols, +1 per enclosing class.
    pub depth: u32,
    pub parent: Option<usize>,
    /// The class that `self`/`cls`/`this` refers to inside this symbol.
    pub self_class: Option<String>,
    /// References in this symbol's own code, excluding nested symbols.
    pub refs: Vec<Ref>,
    /// For a class: the classes it extends or implements, as written (`Base`,
    /// `models.Base`); generic arguments and call expressions (mixin factories) are skipped.
    pub bases: Vec<Ref>,
}

/// What a [`NameDef`] defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameKind {
    /// A module-level variable or constant.
    Variable,
    /// A class-level attribute (a model's column, a dataclass field).
    Field,
    Interface,
    Type,
    Enum,
    Namespace,
}

/// A named definition that isn't a symbol (a constant, a type, a class field), with its lines:
/// for the symbol index, not the flow.
#[derive(Debug, Clone)]
pub(crate) struct NameDef {
    /// Dotted name within the file, e.g. `Shift.starts_at`.
    pub qualified: String,
    pub kind: NameKind,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct ImportBinding {
    /// The local name the import binds.
    pub local: String,
    /// Module specifier as written: Python dotted (with leading dots when relative), the TS
    /// module string, or a Go import path. In Java, Kotlin, C# and PHP, the fully qualified
    /// name of what is imported, dotted (`com.acme.Invoice`, `App.Models.Invoice`).
    pub spec: String,
    /// The imported name; `None` when the binding is the module itself.
    pub name: Option<String>,
    /// Python `import a.b.c` without an alias: binds `a`, names module `a.b.c`.
    pub implicit_package: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ImportStmt {
    pub start: u32,
    pub end: u32,
    pub bindings: Vec<ImportBinding>,
}

/// TS exports that don't simply export a declaration of the same name.
#[derive(Debug, Clone)]
pub(crate) enum ExportDef {
    /// `export { name as exported } [from spec]`, `export default name`.
    Named {
        exported: String,
        spec: Option<String>,
        name: String,
    },
    /// `export * as exported from spec`.
    Namespace { exported: String, spec: String },
}

#[derive(Debug, Clone)]
pub(crate) struct FileSyntax {
    pub lang: Lang,
    /// The package or namespace the file declares: Go's package name; a Java or Kotlin package
    /// or a C# or PHP namespace, dotted (`com.acme.billing`, `App.Billing`; for a C# file
    /// declaring several, the one around its first type).
    pub package: Option<String>,
    pub symbols: Vec<SymbolDef>,
    pub imports: Vec<ImportStmt>,
    /// Python `from spec import *`; Go dot imports (paths); Java and Kotlin `.*` imports and
    /// C# `using` namespaces (static ones included), dotted.
    pub wildcard_imports: Vec<String>,
    pub exports: Vec<ExportDef>,
    /// TS `export * from spec`.
    pub star_exports: Vec<String>,
    /// References in module-level code outside symbols and import statements.
    pub module_refs: Vec<Ref>,
    /// Module-level names that aren't symbols (constants, TS types and interfaces, …).
    pub top_level_names: BTreeSet<String>,
    /// Those names, and class-level attributes, with their lines.
    pub names: Vec<NameDef>,
}

impl FileSyntax {
    fn new(lang: Lang) -> Self {
        Self {
            lang,
            package: None,
            symbols: Vec::new(),
            imports: Vec::new(),
            wildcard_imports: Vec::new(),
            exports: Vec::new(),
            star_exports: Vec::new(),
            module_refs: Vec::new(),
            top_level_names: BTreeSet::new(),
            names: Vec::new(),
        }
    }

    pub(crate) fn symbol_index(&self, qualified: &str) -> Option<usize> {
        self.symbols.iter().position(|s| s.qualified == qualified)
    }

    pub(crate) fn has_symbol(&self, qualified: &str) -> bool {
        self.symbol_index(qualified).is_some()
    }

    pub(crate) fn top_level_symbol(&self, name: &str) -> Option<&SymbolDef> {
        self.symbols
            .iter()
            .find(|s| s.parent.is_none() && s.qualified == name)
    }

    /// The import binding for a local name; a later import shadows an earlier one.
    pub(crate) fn binding(&self, local: &str) -> Option<&ImportBinding> {
        self.imports
            .iter()
            .flat_map(|i| &i.bindings)
            .rfind(|b| b.local == local)
    }

    /// Whether `idx` is nested (at any depth) inside `ancestor`.
    pub(crate) fn is_descendant(&self, idx: usize, ancestor: usize) -> bool {
        let mut cur = self.symbols[idx].parent;
        while let Some(p) = cur {
            if p == ancestor {
                return true;
            }
            cur = self.symbols[p].parent;
        }
        false
    }

    /// References of a symbol including everything nested in it, each with the class that
    /// `self`/`this` means at that point.
    pub(crate) fn all_refs(&self, idx: usize) -> Vec<(Ref, Option<String>)> {
        (0..self.symbols.len())
            .filter(|&i| i == idx || self.is_descendant(i, idx))
            .flat_map(|i| {
                let s = &self.symbols[i];
                s.refs
                    .iter()
                    .map(move |r| (r.clone(), s.self_class.clone()))
            })
            .collect()
    }

    pub(crate) fn is_import_line(&self, line: u32) -> bool {
        self.imports
            .iter()
            .any(|i| i.start <= line && line <= i.end)
    }

    /// Local names bound by import statements that overlap `lines`.
    pub(crate) fn imported_names(&self, lines: std::ops::Range<u32>) -> BTreeSet<String> {
        self.imports
            .iter()
            .filter(|i| i.start < lines.end && lines.start <= i.end)
            .flat_map(|i| i.bindings.iter().map(|b| b.local.clone()))
            .collect()
    }
}

/// Parses `source`; `None` when the grammar can't be loaded or the file has syntax errors.
pub(crate) fn parse(lang: Lang, source: &str) -> Option<FileSyntax> {
    parse_with(lang, source, false)
}

/// Parses `source` even when parts of it don't parse (what does parse is extracted); `None`
/// only when the grammar can't be loaded.
pub(crate) fn parse_tolerant(lang: Lang, source: &str) -> Option<FileSyntax> {
    parse_with(lang, source, true)
}

fn parse_with(lang: Lang, source: &str, tolerant: bool) -> Option<FileSyntax> {
    let mut parser = Parser::new();
    parser.set_language(&lang.grammar()).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() && !tolerant && !only_quirks(root, lang) {
        return None;
    }
    Some(match lang {
        Lang::Python => python::extract(root, source),
        Lang::TypeScript | Lang::Tsx => typescript::extract(root, source, lang),
        Lang::Go => go::extract(root, source),
        Lang::Java => java::extract(root, source),
        Lang::Kotlin => kotlin::extract(root, source),
        Lang::CSharp => csharp::extract(root, source),
        Lang::Php => php::extract(root, source),
    })
}

/// Whether every error in the tree is a grammar quirk that leaves it intact: kotlin-ng (1.1)
/// wants a separator before the `}` of a one-line class body (`object Keys { val A = 1 }`).
fn only_quirks(root: Node, lang: Lang) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.is_error() {
            return false;
        }
        if node.is_missing() {
            if !(lang == Lang::Kotlin && node.kind() == "_class_member_semi") {
                return false;
            }
            continue;
        }
        if node.has_error() {
            let mut cursor = node.walk();
            stack.extend(node.children(&mut cursor));
        }
    }
    true
}

// --- helpers shared by the extractors -----------------------------------------------------

fn text<'a>(node: Node, src: &'a str) -> &'a str {
    node.utf8_text(src.as_bytes()).unwrap_or("")
}

fn start_line(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}

fn end_line(node: Node) -> u32 {
    let (start, end) = (node.start_position(), node.end_position());
    if end.column == 0 && end.row > start.row {
        end.row as u32
    } else {
        end.row as u32 + 1
    }
}

/// First line of `node` extended upward over directly adjacent preceding siblings of the
/// given kinds (comments, decorators).
fn leading_start(node: Node, kinds: &[&str]) -> u32 {
    let mut first = start_line(node);
    let mut cur = node.prev_named_sibling();
    while let Some(prev) = cur {
        if !kinds.contains(&prev.kind()) || end_line(prev) + 1 < first {
            break;
        }
        first = start_line(prev);
        cur = prev.prev_named_sibling();
    }
    first
}

/// `s` without whitespace (`com . acme` is `com.acme`).
fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// A base-class expression as a reference: a name or a plain dotted chain.
fn base_ref(node: Node, src: &str) -> Option<Ref> {
    let t = text(node, src).trim();
    if is_identifier(t) {
        return Some(Ref(vec![t.to_string()]));
    }
    pure_chain(t).map(Ref)
}

/// A name or a plain dotted chain (`a.b.c`, whitespace ignored) as a chain.
fn dotted(text: &str) -> Option<Vec<String>> {
    let t = text.trim();
    if is_identifier(t) {
        return Some(vec![t.to_string()]);
    }
    pure_chain(t)
}

/// `a.b.c` (whitespace ignored) as a chain, or `None` if the text isn't a plain dotted chain.
fn pure_chain(text: &str) -> Option<Vec<String>> {
    const MAX_CHAIN: usize = 6;
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let parts: Vec<String> = compact.split('.').map(str::to_string).collect();
    (parts.len() >= 2 && parts.len() <= MAX_CHAIN && parts.iter().all(|p| is_identifier(p)))
        .then_some(parts)
}

fn contains_kind(node: Node, kinds: &[&str]) -> bool {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if kinds.contains(&n.kind()) {
            return true;
        }
        let mut cursor = n.walk();
        stack.extend(n.named_children(&mut cursor));
    }
    false
}

/// Where a chain node keeps its member's name, left out when the chain isn't a plain one.
#[derive(Clone, Copy)]
enum Member {
    /// In this field.
    Field(&'static str),
    /// The last named child (Kotlin's `a().b`).
    Last,
    /// Nowhere apart: every child is read (Kotlin's `List<Line>`).
    Nowhere,
}

/// Language-specific rules for collecting references.
struct RefRules {
    /// Node kinds that may form a dotted chain, with where they keep the member name.
    chains: &'static [(&'static str, Member)],
    /// Node kinds naming a member of an object held in another field, as `(kind, object field,
    /// member field)` (Java's `a.b.call()`): the object's chain plus the member, when the object
    /// is a plain chain (or absent: the member alone).
    members: &'static [(&'static str, &'static str, &'static str)],
    /// Node kinds that are plain name references.
    names: &'static [&'static str],
    /// Whether a name node is a binding rather than a reference, given its parent's kind and
    /// its field in the parent.
    is_binding: fn(parent: &str, field: Option<&str>) -> bool,
    /// A reference's text as a chain; `None` when it isn't a plain one.
    split: fn(&str) -> Option<Vec<String>>,
}

/// Collects references under `root` in source order, skipping subtrees whose node id is in
/// `skip`.
fn collect_refs(root: Node, src: &str, rules: &RefRules, skip: &HashSet<usize>) -> Vec<Ref> {
    let mut out = Vec::new();
    let mut stack: Vec<(Node, Option<&'static str>)> = vec![(root, None)];
    while let Some((node, field)) = stack.pop() {
        if skip.contains(&node.id()) {
            continue;
        }
        let kind = node.kind();
        // Children already part of a reference (a member's name, its object).
        let mut left_out: Vec<usize> = Vec::new();
        if let Some((_, member)) = rules.chains.iter().find(|(k, _)| *k == kind) {
            if let Some(chain) = (rules.split)(text(node, src)) {
                out.push(Ref(chain));
                continue;
            }
            let member = match member {
                Member::Field(field) => node.child_by_field_name(field),
                Member::Last => node.named_child(node.named_child_count().saturating_sub(1)),
                Member::Nowhere => None,
            };
            left_out.extend(member.map(|m| m.id()));
        }
        if let Some((_, object_field, member_field)) =
            rules.members.iter().find(|(k, ..)| *k == kind)
            && let Some(member) = node.child_by_field_name(member_field)
        {
            left_out.push(member.id());
            let object = node.child_by_field_name(object_field);
            let chain = match object {
                Some(object) => (rules.split)(text(object, src)),
                None => Some(Vec::new()),
            };
            if let Some(mut chain) = chain {
                chain.push(text(member, src).to_string());
                out.push(Ref(chain));
                left_out.extend(object.map(|o| o.id()));
            }
        }
        if rules.names.contains(&kind) {
            let parent = node.parent().map(|p| p.kind()).unwrap_or("");
            if !(rules.is_binding)(parent, field) {
                let name = text(node, src);
                out.push(Ref(
                    (rules.split)(name).unwrap_or_else(|| vec![name.to_string()])
                ));
            }
            continue;
        }
        let mut children = Vec::new();
        for i in 0..node.child_count() {
            let Some(child) = node.child(i) else { continue };
            if child.is_named() && !left_out.contains(&child.id()) {
                children.push((child, node.field_name_for_child(i as u32)));
            }
        }
        stack.extend(children.into_iter().rev());
    }
    out
}

/// Builds a [`FileSyntax`] for the extractors of Go, Java, Kotlin, C# and PHP: symbols with the
/// node spanning each, names, and the nodes left out of module-level references.
struct Builder<'t, 's> {
    src: &'s str,
    syn: FileSyntax,
    /// The node spanning each symbol, by symbol index.
    outer: Vec<Node<'t>>,
    /// Package, import and namespace declarations: not module-level code.
    not_module_code: Vec<Node<'t>>,
}

impl<'t, 's> Builder<'t, 's> {
    fn new(lang: Lang, src: &'s str) -> Self {
        Self {
            src,
            syn: FileSyntax::new(lang),
            outer: Vec::new(),
            not_module_code: Vec::new(),
        }
    }

    fn text(&self, node: Node) -> &'s str {
        text(node, self.src)
    }

    /// Adds a symbol spanning `outer`; `leading` are the kinds of directly preceding siblings
    /// (comments) that belong to it.
    fn symbol(
        &mut self,
        qualified: String,
        kind: SymbolKind,
        outer: Node<'t>,
        parent: Option<usize>,
        self_class: Option<String>,
        leading: &[&str],
    ) -> usize {
        self.syn.symbols.push(SymbolDef {
            qualified,
            kind,
            start: start_line(outer),
            attr_start: leading_start(outer, leading),
            end: end_line(outer),
            depth: parent.map_or(0, |p| self.syn.symbols[p].depth + 1),
            parent,
            self_class,
            refs: Vec::new(),
            bases: Vec::new(),
        });
        self.outer.push(outer);
        self.syn.symbols.len() - 1
    }

    /// Adds a name that isn't a symbol; a module-level one (no dot in it) that isn't a field or
    /// a namespace is also a top-level name.
    fn name(&mut self, qualified: String, kind: NameKind, at: Node) {
        if !qualified.contains('.') && !matches!(kind, NameKind::Field | NameKind::Namespace) {
            self.syn.top_level_names.insert(qualified.clone());
        }
        self.syn.names.push(NameDef {
            qualified,
            kind,
            start: start_line(at),
            end: end_line(at),
        });
    }

    /// Collects each symbol's references (nested symbols left out) and the module-level ones.
    fn finish(mut self, root: Node, rules: &RefRules) -> FileSyntax {
        let outer_ids: Vec<usize> = self.outer.iter().map(|n| n.id()).collect();
        for (i, node) in self.outer.iter().enumerate() {
            let skip: HashSet<usize> = outer_ids
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, id)| *id)
                .collect();
            self.syn.symbols[i].refs = collect_refs(*node, self.src, rules, &skip);
        }
        let skip: HashSet<usize> = outer_ids
            .iter()
            .copied()
            .chain(self.not_module_code.iter().map(|n| n.id()))
            .collect();
        self.syn.module_refs = collect_refs(root, self.src, rules, &skip);
        self.syn
    }
}
