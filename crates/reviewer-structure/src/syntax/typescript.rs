//! TypeScript / TSX (and plain JS through the TSX grammar): module-level functions, function
//! values bound to `const`/`let`/`var` (arrows, function expressions, and wrappers such as
//! `memo(() => …)`), classes and their methods. Hooks are functions named `use*`; components
//! are capitalized functions whose body contains JSX. Interfaces, type aliases, enums and
//! other constants are module-level code.

use std::collections::HashSet;

use tree_sitter::Node;

use super::{
    ExportDef, FileSyntax, ImportBinding, ImportStmt, Member, NameDef, NameKind, RefRules,
    SymbolDef, SymbolKind, collect_refs, contains_kind, end_line, leading_start, start_line, text,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("member_expression", Member::Field("property")),
        ("nested_type_identifier", Member::Field("name")),
        ("nested_identifier", Member::Field("name")),
    ],
    members: &[],
    names: &[
        "identifier",
        "type_identifier",
        "shorthand_property_identifier",
    ],
    is_binding: |parent, field| match field {
        Some("name") => matches!(
            parent,
            "variable_declarator"
                | "function_declaration"
                | "generator_function_declaration"
                | "function_expression"
                | "class_declaration"
                | "abstract_class_declaration"
                | "interface_declaration"
                | "type_alias_declaration"
                | "enum_declaration"
                | "function_signature"
                | "internal_module"
                | "type_parameter"
                | "import_specifier"
        ),
        Some("pattern") => matches!(parent, "required_parameter" | "optional_parameter"),
        Some("parameter") => parent == "arrow_function",
        Some("alias") => true,
        _ => false,
    },
    split: super::dotted,
};

const FUNCTION_LIKE: &[&str] = &[
    "arrow_function",
    "function_expression",
    "function",
    "generator_function",
];
const JSX: &[&str] = &["jsx_element", "jsx_self_closing_element"];

pub(super) fn extract(root: Node, src: &str, lang: Lang) -> FileSyntax {
    let mut x = Extractor {
        src,
        syn: FileSyntax::new(lang),
        outer: Vec::new(),
        not_module_code: Vec::new(),
    };
    let mut cursor = root.walk();
    let statements: Vec<Node> = root.named_children(&mut cursor).collect();
    for statement in statements {
        x.statement(statement);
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
        .chain(x.not_module_code.iter().map(|n| n.id()))
        .collect();
    x.syn.module_refs = collect_refs(root, src, &RULES, &skip);
    x.syn
}

struct Extractor<'t, 's> {
    src: &'s str,
    syn: FileSyntax,
    /// The node spanning each symbol, by symbol index.
    outer: Vec<Node<'t>>,
    /// Import and re-export statements, left out of module-level references.
    not_module_code: Vec<Node<'t>>,
}

impl<'t> Extractor<'t, '_> {
    fn statement(&mut self, node: Node<'t>) {
        match node.kind() {
            "import_statement" => {
                self.not_module_code.push(node);
                self.import(node);
            }
            "export_statement" => self.export(node),
            "expression_statement" | "ambient_declaration" => {
                if let Some(inner) = node.named_child(0) {
                    self.declaration(inner, node, false);
                }
            }
            _ => self.declaration(node, node, false),
        }
    }

    fn import(&mut self, node: Node<'t>) {
        let mut bindings = Vec::new();
        if let Some(spec) = node
            .child_by_field_name("source")
            .map(|s| string_value(s, self.src))
        {
            for clause in named_children(node)
                .into_iter()
                .filter(|c| c.kind() == "import_clause")
            {
                for part in named_children(clause) {
                    match part.kind() {
                        "identifier" => {
                            bindings.push(binding(text(part, self.src), &spec, Some("default")))
                        }
                        "named_imports" => {
                            for specifier in named_children(part) {
                                let Some(name) = specifier.child_by_field_name("name") else {
                                    continue;
                                };
                                let name = text(name, self.src);
                                let local = specifier
                                    .child_by_field_name("alias")
                                    .map(|a| text(a, self.src))
                                    .unwrap_or(name);
                                bindings.push(binding(local, &spec, Some(name)));
                            }
                        }
                        "namespace_import" => {
                            if let Some(id) = part.named_child(0) {
                                bindings.push(binding(text(id, self.src), &spec, None));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.syn.imports.push(ImportStmt {
            start: start_line(node),
            end: end_line(node),
            bindings,
        });
    }

    fn export(&mut self, node: Node<'t>) {
        let is_default = (0..node.child_count())
            .filter_map(|i| node.child(i))
            .any(|c| c.kind() == "default");
        if let Some(decl) = node.child_by_field_name("declaration") {
            self.declaration(decl, node, is_default);
            return;
        }
        if let Some(spec) = node
            .child_by_field_name("source")
            .map(|s| string_value(s, self.src))
        {
            self.not_module_code.push(node);
            let mut named = false;
            for child in named_children(node) {
                match child.kind() {
                    "export_clause" => {
                        named = true;
                        for (exported, name) in self.export_specifiers(child) {
                            self.syn.exports.push(ExportDef::Named {
                                exported,
                                spec: Some(spec.clone()),
                                name,
                            });
                        }
                    }
                    "namespace_export" => {
                        named = true;
                        if let Some(id) = child.named_child(0) {
                            let exported = text(id, self.src).to_string();
                            self.syn.exports.push(ExportDef::Namespace {
                                exported,
                                spec: spec.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if !named {
                self.syn.star_exports.push(spec);
            }
            return;
        }
        for clause in named_children(node)
            .into_iter()
            .filter(|c| c.kind() == "export_clause")
        {
            for (exported, name) in self.export_specifiers(clause) {
                self.syn.exports.push(ExportDef::Named {
                    exported,
                    spec: None,
                    name,
                });
            }
        }
        if let Some(value) = node.child_by_field_name("value") {
            match value.kind() {
                "identifier" => self.export_default(text(value, self.src)),
                kind if FUNCTION_LIKE.contains(&kind) => {
                    let kind = classify("default", value);
                    self.push("default".into(), kind, node, None, None, &["comment"]);
                }
                "class" => self.class(value, node, false),
                "call_expression" => {
                    if let Some(name) = wrapped_identifier(value, self.src) {
                        self.export_default(&name);
                    }
                }
                _ => {}
            }
        }
    }

    fn export_specifiers(&self, clause: Node<'t>) -> Vec<(String, String)> {
        named_children(clause)
            .into_iter()
            .filter_map(|s| {
                let name = text(s.child_by_field_name("name")?, self.src).to_string();
                let exported = s
                    .child_by_field_name("alias")
                    .map(|a| text(a, self.src).to_string());
                Some((exported.unwrap_or_else(|| name.clone()), name))
            })
            .collect()
    }

    fn export_default(&mut self, name: &str) {
        self.syn.exports.push(ExportDef::Named {
            exported: "default".into(),
            spec: None,
            name: name.into(),
        });
    }

    fn declaration(&mut self, decl: Node<'t>, outer: Node<'t>, is_default: bool) {
        match decl.kind() {
            "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function" => {
                let name = decl
                    .child_by_field_name("name")
                    .map(|n| text(n, self.src))
                    .unwrap_or("default");
                let kind = classify(name, decl);
                self.push(name.to_string(), kind, outer, None, None, &["comment"]);
                if is_default && name != "default" {
                    self.export_default(name);
                }
            }
            "class_declaration" | "abstract_class_declaration" | "class" => {
                self.class(decl, outer, is_default)
            }
            "lexical_declaration" | "variable_declaration" => {
                let declarators: Vec<Node<'t>> = named_children(decl)
                    .into_iter()
                    .filter(|d| d.kind() == "variable_declarator")
                    .collect();
                let single = declarators.len() == 1;
                for d in declarators {
                    let Some(name) = d
                        .child_by_field_name("name")
                        .filter(|n| n.kind() == "identifier")
                    else {
                        continue;
                    };
                    let name = text(name, self.src).to_string();
                    match d.child_by_field_name("value").and_then(function_like) {
                        Some(f) => {
                            let kind = classify(&name, f);
                            self.push(
                                name,
                                kind,
                                if single { outer } else { d },
                                None,
                                None,
                                &["comment"],
                            );
                        }
                        None => {
                            let at = if single { outer } else { d };
                            self.syn.names.push(NameDef {
                                qualified: name.clone(),
                                kind: NameKind::Variable,
                                start: start_line(at),
                                end: end_line(at),
                            });
                            self.syn.top_level_names.insert(name);
                        }
                    }
                }
            }
            "interface_declaration"
            | "type_alias_declaration"
            | "enum_declaration"
            | "internal_module"
            | "module"
            | "function_signature" => {
                if let Some(name) = decl.child_by_field_name("name") {
                    let name = text(name, self.src).to_string();
                    let kind = match decl.kind() {
                        "interface_declaration" => Some(NameKind::Interface),
                        "type_alias_declaration" => Some(NameKind::Type),
                        "enum_declaration" => Some(NameKind::Enum),
                        "internal_module" | "module" => Some(NameKind::Namespace),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        self.syn.names.push(NameDef {
                            qualified: name.clone(),
                            kind,
                            start: start_line(outer),
                            end: end_line(outer),
                        });
                    }
                    self.syn.top_level_names.insert(name);
                }
            }
            _ => {}
        }
    }

    fn class(&mut self, decl: Node<'t>, outer: Node<'t>, is_default: bool) {
        let name = decl
            .child_by_field_name("name")
            .map(|n| text(n, self.src))
            .unwrap_or("default")
            .to_string();
        if is_default && name != "default" {
            self.export_default(&name);
        }
        let idx = self.push(
            name.clone(),
            SymbolKind::Class,
            outer,
            None,
            Some(name.clone()),
            &["comment"],
        );
        self.syn.symbols[idx].bases = class_bases(decl, self.src);
        let Some(body) = decl.child_by_field_name("body") else {
            return;
        };
        for member in named_children(body) {
            let is_method = match member.kind() {
                "method_definition" => true,
                "public_field_definition" | "field_definition" => member
                    .child_by_field_name("value")
                    .and_then(function_like)
                    .is_some(),
                _ => false,
            };
            let Some(member_name) = member.child_by_field_name("name").filter(|_| is_method) else {
                continue;
            };
            let qualified = format!("{name}.{}", text(member_name, self.src));
            self.push(
                qualified,
                SymbolKind::Method,
                member,
                Some(idx),
                Some(name.clone()),
                &["comment", "decorator"],
            );
        }
    }

    fn push(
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
            depth: u32::from(parent.is_some()),
            parent,
            self_class,
            refs: Vec::new(),
            bases: Vec::new(),
        });
        self.outer.push(outer);
        self.syn.symbols.len() - 1
    }
}

fn binding(local: &str, spec: &str, name: Option<&str>) -> ImportBinding {
    ImportBinding {
        local: local.to_string(),
        spec: spec.to_string(),
        name: name.map(str::to_string),
        implicit_package: false,
    }
}

/// `extends A` and `implements B, ns.C<T>`: the names and chains, without type arguments
/// (mixin calls such as `extends Mixin(Base)` are skipped).
fn class_bases(decl: Node, src: &str) -> Vec<super::Ref> {
    let Some(heritage) = named_children(decl)
        .into_iter()
        .find(|c| c.kind() == "class_heritage")
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for clause in named_children(heritage) {
        for item in named_children(clause) {
            let target = match item.kind() {
                "generic_type" => item.child_by_field_name("name"),
                "identifier"
                | "type_identifier"
                | "member_expression"
                | "nested_type_identifier"
                | "nested_identifier" => Some(item),
                _ => None,
            };
            if let Some(r) = target.and_then(|t| super::base_ref(t, src)) {
                out.push(r);
            }
        }
    }
    out
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn string_value(node: Node, src: &str) -> String {
    let raw = text(node, src);
    raw.trim_matches(|c| c == '\'' || c == '"' || c == '`')
        .to_string()
}

fn is_hook_name(name: &str) -> bool {
    name.strip_prefix("use")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
}

fn classify(name: &str, function: Node) -> SymbolKind {
    if is_hook_name(name) {
        SymbolKind::Hook
    } else if name.chars().next().is_some_and(char::is_uppercase) && contains_kind(function, JSX) {
        SymbolKind::Component
    } else {
        SymbolKind::Function
    }
}

/// The function a declarator's value defines: the value itself, or a function passed to a
/// wrapper call such as `memo(…)`, `forwardRef(…)` or `create(…)`.
fn function_like(value: Node) -> Option<Node> {
    if FUNCTION_LIKE.contains(&value.kind()) {
        return Some(value);
    }
    if value.kind() == "call_expression" {
        let args = value.child_by_field_name("arguments")?;
        return named_children(args).into_iter().find_map(function_like);
    }
    None
}

/// The identifier wrapped by `export default memo(Foo)` / `connect(…)(Foo)`.
fn wrapped_identifier(call: Node, src: &str) -> Option<String> {
    if let Some(args) = call.child_by_field_name("arguments") {
        for arg in named_children(args) {
            match arg.kind() {
                "identifier" => return Some(text(arg, src).to_string()),
                "call_expression" => {
                    if let Some(name) = wrapped_identifier(arg, src) {
                        return Some(name);
                    }
                }
                _ => {}
            }
        }
    }
    let function = call
        .child_by_field_name("function")
        .filter(|f| f.kind() == "call_expression")?;
    wrapped_identifier(function, src)
}
