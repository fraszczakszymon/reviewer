//! Kotlin: top-level functions, classes, interfaces, enum classes and objects (nested ones and
//! named companion objects too) with their functions and secondary constructors; supertypes
//! after `:` are bases. An unnamed companion object's members are its class's. Properties,
//! enum entries and `val`/`var` constructor parameters are names; top-level properties and type
//! aliases are module-level code. Annotations and KDoc belong to what they annotate, and code in
//! a function (lambdas, local functions, object expressions) to the function.

use tree_sitter::Node;

use super::{
    Builder, FileSyntax, ImportBinding, ImportStmt, Member, NameKind, Ref, RefRules, SymbolKind,
    end_line, named_children, start_line,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("navigation_expression", Member::Last),
        ("user_type", Member::Nowhere),
    ],
    members: &[],
    names: &["identifier"],
    is_binding: |parent, field| match field {
        Some("name") => matches!(
            parent,
            "class_declaration"
                | "object_declaration"
                | "companion_object"
                | "function_declaration"
        ),
        Some("type") => parent == "type_alias",
        _ => matches!(
            parent,
            "variable_declaration"
                | "parameter"
                | "class_parameter"
                | "enum_entry"
                | "catch_block"
                | "type_parameter"
        ),
    },
    split: super::dotted,
};

/// KDoc and other comments directly above belong to what they document.
const LEADING: &[&str] = &["block_comment", "line_comment"];

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut b = Builder::new(Lang::Kotlin, src);
    for node in declarations(root) {
        match node.kind() {
            "package_header" => {
                b.syn.package = node.named_child(0).map(|n| compact(b.text(n)));
                b.not_module_code.push(node);
            }
            "import" => {
                import(&mut b, node);
                b.not_module_code.push(node);
            }
            "class_declaration" | "object_declaration" => class(&mut b, node, None),
            "function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let name = b.text(name).to_string();
                    b.symbol(name, SymbolKind::Function, node, None, None, LEADING);
                }
            }
            "property_declaration" => {
                for name in property_names(node) {
                    let name = b.text(name).to_string();
                    b.name(name, NameKind::Variable, node);
                }
            }
            "type_alias" => {
                if let Some(name) = node.child_by_field_name("type") {
                    b.name(b.text(name).to_string(), NameKind::Type, node);
                }
            }
            _ => {}
        }
    }
    b.finish(root, &RULES)
}

/// `import a.b.C`, `import a.b.C as D` (bindings), `import a.b.*` (a wildcard).
fn import<'t>(b: &mut Builder<'t, '_>, node: Node<'t>) {
    let mut bindings = Vec::new();
    let parts = named_children(node);
    if let Some(name) = parts
        .iter()
        .find(|p| p.kind() == "qualified_identifier")
        .map(|p| compact(b.text(*p)))
    {
        let alias = parts.iter().find(|p| p.kind() == "identifier");
        if b.text(node).trim_end().ends_with('*') {
            b.syn.wildcard_imports.push(name);
        } else {
            let local = match alias {
                Some(alias) => b.text(*alias).to_string(),
                None => name.rsplit('.').next().unwrap_or(&name).to_string(),
            };
            bindings.push(ImportBinding {
                local,
                spec: name,
                name: None,
                implicit_package: false,
            });
        }
    }
    b.syn.imports.push(ImportStmt {
        start: start_line(node),
        end: end_line(node),
        bindings,
    });
}

/// A class, interface, enum class or object, nested in `parent` if given.
fn class<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>, parent: Option<usize>) {
    let Some(name) = decl.child_by_field_name("name") else {
        return;
    };
    let name = b.text(name);
    let qualified = match parent {
        Some(p) => format!("{}.{name}", b.syn.symbols[p].qualified),
        None => name.to_string(),
    };
    let kind = if has_keyword(decl, "interface") {
        SymbolKind::Interface
    } else if named_children(decl)
        .into_iter()
        .any(|m| m.kind() == "modifiers" && named_children(m).iter().any(|c| b.text(*c) == "enum"))
    {
        SymbolKind::Enum
    } else {
        SymbolKind::Class
    };
    let self_class = Some(qualified.clone());
    let idx = b.symbol(qualified.clone(), kind, decl, parent, self_class, LEADING);
    b.syn.symbols[idx].bases = bases(decl, b.src);
    for part in named_children(decl) {
        match part.kind() {
            "primary_constructor" => {
                let parameters = named_children(part)
                    .into_iter()
                    .filter(|p| p.kind() == "class_parameters")
                    .flat_map(named_children)
                    .filter(|p| has_keyword(*p, "val") || has_keyword(*p, "var"));
                for parameter in parameters {
                    let name = named_children(parameter)
                        .into_iter()
                        .find(|n| n.kind() == "identifier");
                    if let Some(name) = name {
                        let field = format!("{qualified}.{}", b.text(name));
                        b.name(field, NameKind::Field, parameter);
                    }
                }
            }
            "class_body" | "enum_class_body" => members(b, part, idx, &qualified),
            _ => {}
        }
    }
}

fn members<'t>(b: &mut Builder<'t, '_>, body: Node<'t>, class_idx: usize, qualified: &str) {
    for member in declarations(body) {
        let self_class = Some(qualified.to_string());
        match member.kind() {
            "function_declaration" => {
                if let Some(name) = member.child_by_field_name("name") {
                    let method = format!("{qualified}.{}", b.text(name));
                    let kind = SymbolKind::Method;
                    b.symbol(method, kind, member, Some(class_idx), self_class, LEADING);
                }
            }
            "secondary_constructor" => {
                let method = format!("{qualified}.constructor");
                let kind = SymbolKind::Method;
                b.symbol(method, kind, member, Some(class_idx), self_class, LEADING);
            }
            "class_declaration" | "object_declaration" => class(b, member, Some(class_idx)),
            // A named companion object is a class of its own; an unnamed one's members are
            // its class's.
            "companion_object" if member.child_by_field_name("name").is_some() => {
                class(b, member, Some(class_idx))
            }
            "companion_object" => {
                for body in named_children(member)
                    .into_iter()
                    .filter(|c| c.kind() == "class_body")
                {
                    members(b, body, class_idx, qualified);
                }
            }
            "property_declaration" => {
                for name in property_names(member) {
                    let field = format!("{qualified}.{}", b.text(name));
                    b.name(field, NameKind::Field, member);
                }
            }
            "enum_entry" => {
                let name = named_children(member)
                    .into_iter()
                    .find(|n| n.kind() == "identifier");
                if let Some(name) = name {
                    let field = format!("{qualified}.{}", b.text(name));
                    b.name(field, NameKind::Field, member);
                }
            }
            _ => {}
        }
    }
}

/// The names a property declares: `val a`, `val (a, b)`.
fn property_names(decl: Node) -> Vec<Node> {
    named_children(decl)
        .into_iter()
        .flat_map(|c| match c.kind() {
            "variable_declaration" => vec![c],
            "multi_variable_declaration" => named_children(c),
            _ => Vec::new(),
        })
        .filter_map(|v| {
            named_children(v)
                .into_iter()
                .find(|n| n.kind() == "identifier")
        })
        .collect()
}

/// `: Base(x), Iface, a.b.Other<T>, Other by impl`: the supertypes' names and chains.
fn bases(decl: Node, src: &str) -> Vec<Ref> {
    named_children(decl)
        .into_iter()
        .filter(|c| c.kind() == "delegation_specifiers")
        .flat_map(named_children)
        .filter_map(|specifier| {
            let mut ty = specifier.named_child(0)?;
            while ty.kind() != "user_type" {
                ty = ty.named_child(0)?;
            }
            let name: Vec<&str> = named_children(ty)
                .into_iter()
                .filter(|n| n.kind() == "identifier")
                .map(|n| super::text(n, src))
                .collect();
            super::dotted(&name.join(".")).map(Ref)
        })
        .collect()
}

/// The declarations in a file or a class body. kotlin-ng (1.1) wraps a one-line class body's
/// member in an error (`interface Clock { fun now() }`): its declarations are read through it.
fn declarations(node: Node) -> Vec<Node> {
    named_children(node)
        .into_iter()
        .flat_map(|c| {
            if c.is_error() {
                declarations(c)
            } else {
                vec![c]
            }
        })
        .collect()
}

/// Whether `node` has the keyword `keyword` among its own tokens.
fn has_keyword(node: Node, keyword: &str) -> bool {
    (0..node.child_count())
        .filter_map(|i| node.child(i))
        .any(|c| !c.is_named() && c.kind() == keyword)
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
