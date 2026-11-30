//! Python: functions, classes and methods (at module level and inside classes, including
//! definitions under module-level `if`/`try`/`with`). Functions nested in functions belong to
//! their enclosing function.

use std::collections::HashSet;

use tree_sitter::Node;

use super::{
    FileSyntax, ImportBinding, ImportStmt, Member, NameDef, NameKind, RefRules, SymbolDef,
    SymbolKind, collect_refs, end_line, leading_start, start_line, text,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[("attribute", Member::Field("attribute"))],
    members: &[],
    names: &["identifier"],
    is_binding: |parent, field| {
        matches!(
            parent,
            "parameters" | "lambda_parameters" | "typed_parameter"
        ) || (field == Some("name")
            && matches!(
                parent,
                "keyword_argument"
                    | "default_parameter"
                    | "typed_default_parameter"
                    | "function_definition"
                    | "class_definition"
            ))
    },
    split: super::dotted,
};

const IMPORT_KINDS: &[&str] = &[
    "import_statement",
    "import_from_statement",
    "future_import_statement",
];

/// Compound statements whose bodies can hold definitions at the same scope.
const TRANSPARENT: &[&str] = &[
    "if_statement",
    "elif_clause",
    "else_clause",
    "try_statement",
    "except_clause",
    "except_group_clause",
    "finally_clause",
    "with_statement",
    "block",
];

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut x = Extractor {
        src,
        syn: FileSyntax::new(Lang::Python),
        outer: Vec::new(),
    };
    x.scope(root, None, 0);
    // Imports anywhere in the file bind names file-wide; function-local imports are common in
    // Python and precision here is best-effort anyway.
    let import_nodes = find_kinds(root, IMPORT_KINDS);
    for stmt in &import_nodes {
        x.import(*stmt);
    }

    let outer_ids: Vec<usize> = x.outer.iter().map(|n| n.id()).collect();
    for (i, node) in x.outer.iter().enumerate() {
        let skip: HashSet<usize> = outer_ids
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, id)| *id)
            .collect();
        x.syn.symbols[i].refs = collect_refs(*node, src, &RULES, &skip);
    }
    let skip: HashSet<usize> = outer_ids
        .iter()
        .copied()
        .chain(import_nodes.iter().map(|n| n.id()))
        .collect();
    x.syn.module_refs = collect_refs(root, src, &RULES, &skip);
    x.syn
}

struct Extractor<'t, 's> {
    src: &'s str,
    syn: FileSyntax,
    /// The node spanning each symbol (the decorated definition when decorated), by symbol index.
    outer: Vec<Node<'t>>,
}

impl<'t> Extractor<'t, '_> {
    fn scope(&mut self, container: Node<'t>, parent: Option<usize>, depth: u32) {
        let mut cursor = container.walk();
        let children: Vec<Node<'t>> = container.named_children(&mut cursor).collect();
        for child in children {
            match child.kind() {
                "decorated_definition" => {
                    if let Some(def) = child.child_by_field_name("definition") {
                        self.definition(def, child, parent, depth);
                    }
                }
                "function_definition" | "class_definition" => {
                    self.definition(child, child, parent, depth)
                }
                "expression_statement" if parent.is_none() => self.module_assignment(child),
                "expression_statement" => {
                    if let Some(class) =
                        parent.filter(|&p| self.syn.symbols[p].kind == SymbolKind::Class)
                    {
                        self.class_attribute(child, class);
                    }
                }
                kind if TRANSPARENT.contains(&kind) => self.scope(child, parent, depth),
                _ => {}
            }
        }
    }

    fn definition(&mut self, def: Node<'t>, outer: Node<'t>, parent: Option<usize>, depth: u32) {
        let Some(name) = def
            .child_by_field_name("name")
            .map(|n| text(n, self.src).to_string())
        else {
            return;
        };
        let is_class = def.kind() == "class_definition";
        let parent_name = parent.map(|p| self.syn.symbols[p].qualified.clone());
        let qualified = match &parent_name {
            Some(p) => format!("{p}.{name}"),
            None => name,
        };
        let kind = match (is_class, parent.is_some()) {
            (true, _) => SymbolKind::Class,
            (false, true) => SymbolKind::Method,
            (false, false) => SymbolKind::Function,
        };
        let self_class = if is_class {
            Some(qualified.clone())
        } else {
            parent_name
        };
        // `class X(Base, mod.Other, Generic[T], metaclass=M)`: the plain names and chains,
        // and the subscripted class of a generic base.
        let bases = def
            .child_by_field_name("superclasses")
            .map(|args| {
                let mut cursor = args.walk();
                args.named_children(&mut cursor)
                    .filter_map(|arg| match arg.kind() {
                        "identifier" | "attribute" => super::base_ref(arg, self.src),
                        "subscript" => arg
                            .child_by_field_name("value")
                            .and_then(|v| super::base_ref(v, self.src)),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let idx = self.syn.symbols.len();
        self.syn.symbols.push(SymbolDef {
            qualified,
            kind,
            start: start_line(outer),
            attr_start: leading_start(outer, &["comment"]),
            end: end_line(outer),
            depth,
            parent,
            self_class,
            refs: Vec::new(),
            bases,
        });
        self.outer.push(outer);
        if is_class && let Some(body) = def.child_by_field_name("body") {
            self.scope(body, Some(idx), depth + 1);
        }
    }

    fn import(&mut self, stmt: Node<'t>) {
        let mut bindings = Vec::new();
        match stmt.kind() {
            "import_statement" => {
                for name in field_children(stmt, "name") {
                    match name.kind() {
                        "dotted_name" => {
                            let full = compact(text(name, self.src));
                            let head = full.split('.').next().unwrap_or_default().to_string();
                            bindings.push(ImportBinding {
                                local: head,
                                implicit_package: full.contains('.'),
                                spec: full,
                                name: None,
                            });
                        }
                        "aliased_import" => {
                            let (Some(module), Some(alias)) = (
                                name.child_by_field_name("name"),
                                name.child_by_field_name("alias"),
                            ) else {
                                continue;
                            };
                            bindings.push(ImportBinding {
                                local: text(alias, self.src).to_string(),
                                spec: compact(text(module, self.src)),
                                name: None,
                                implicit_package: false,
                            });
                        }
                        _ => {}
                    }
                }
            }
            "import_from_statement" => {
                let Some(module) = stmt.child_by_field_name("module_name") else {
                    return;
                };
                let spec = compact(text(module, self.src));
                for name in field_children(stmt, "name") {
                    let (imported, local) = match name.kind() {
                        "aliased_import" => {
                            let (Some(n), Some(a)) = (
                                name.child_by_field_name("name"),
                                name.child_by_field_name("alias"),
                            ) else {
                                continue;
                            };
                            (compact(text(n, self.src)), text(a, self.src).to_string())
                        }
                        _ => {
                            let n = compact(text(name, self.src));
                            (n.clone(), n)
                        }
                    };
                    bindings.push(ImportBinding {
                        local,
                        spec: spec.clone(),
                        name: Some(imported),
                        implicit_package: false,
                    });
                }
                let mut cursor = stmt.walk();
                if stmt
                    .named_children(&mut cursor)
                    .any(|c| c.kind() == "wildcard_import")
                {
                    self.syn.wildcard_imports.push(spec);
                }
            }
            _ => {}
        }
        self.syn.imports.push(ImportStmt {
            start: start_line(stmt),
            end: end_line(stmt),
            bindings,
        });
    }

    /// Records `NAME = …` / `NAME: T = …` at module level.
    fn module_assignment(&mut self, stmt: Node<'t>) {
        for name in assigned_names(stmt, self.src) {
            self.syn.top_level_names.insert(name.clone());
            self.syn.names.push(NameDef {
                qualified: name,
                kind: NameKind::Variable,
                start: start_line(stmt),
                end: end_line(stmt),
            });
        }
    }

    /// Records `name = …` / `name: T` in a class body (a model's columns, a dataclass's fields).
    fn class_attribute(&mut self, stmt: Node<'t>, class: usize) {
        for name in assigned_names(stmt, self.src) {
            self.syn.names.push(NameDef {
                qualified: format!("{}.{name}", self.syn.symbols[class].qualified),
                kind: NameKind::Field,
                start: start_line(stmt),
                end: end_line(stmt),
            });
        }
    }
}

/// The plain names an assignment statement (`a = …`, `a, b = …`, `a: T = …`, `a: T`) binds.
fn assigned_names(stmt: Node, src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor = stmt.walk();
    for child in stmt.named_children(&mut cursor) {
        if child.kind() != "assignment" {
            continue;
        }
        let Some(left) = child.child_by_field_name("left") else {
            continue;
        };
        let mut names = vec![left];
        if matches!(left.kind(), "pattern_list" | "tuple_pattern") {
            let mut c = left.walk();
            names = left.named_children(&mut c).collect();
        }
        out.extend(
            names
                .into_iter()
                .filter(|n| n.kind() == "identifier")
                .map(|n| text(n, src).to_string()),
        );
    }
    out
}

/// All nodes of the given kinds, in document order.
fn find_kinds<'t>(root: Node<'t>, kinds: &[&str]) -> Vec<Node<'t>> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if kinds.contains(&node.kind()) {
            found.push(node);
            continue;
        }
        let mut cursor = node.walk();
        let children: Vec<Node<'t>> = node.named_children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    found
}

fn field_children<'t>(node: Node<'t>, field: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
