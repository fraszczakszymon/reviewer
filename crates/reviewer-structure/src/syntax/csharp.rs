//! C#: classes, structs, interfaces, enums and records (nested ones too) with their methods and
//! constructors, in block or file-scoped namespaces; the types after `:` are bases. Fields,
//! properties, events and enum members are names, delegates types, namespaces namespaces (for
//! the symbol index). Attributes and `///` comments belong to what they annotate; code in a
//! method (lambdas, local functions) to the method, and in a property to its type.

use tree_sitter::Node;

use super::{
    Builder, FileSyntax, ImportBinding, ImportStmt, Member, NameKind, Ref, RefRules, SymbolKind,
    compact, end_line, named_children, start_line,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("member_access_expression", Member::Field("name")),
        ("qualified_name", Member::Field("name")),
    ],
    members: &[],
    names: &["identifier"],
    is_binding: |parent, field| match field {
        Some("name") => matches!(
            parent,
            "class_declaration"
                | "struct_declaration"
                | "interface_declaration"
                | "enum_declaration"
                | "record_declaration"
                | "delegate_declaration"
                | "method_declaration"
                | "constructor_declaration"
                | "destructor_declaration"
                | "local_function_statement"
                | "property_declaration"
                | "event_declaration"
                | "variable_declarator"
                | "parameter"
                | "enum_member_declaration"
                | "namespace_declaration"
                | "file_scoped_namespace_declaration"
                | "using_directive"
                | "type_parameter"
                | "declaration_expression"
                | "argument"
                | "member_binding_expression"
                | "catch_declaration"
                | "tuple_element"
        ),
        Some("left") => parent == "foreach_statement",
        _ => false,
    },
    split: super::dotted,
};

/// `///` documentation and other comments directly above belong to what they document.
const LEADING: &[&str] = &["comment"];

const TYPES: &[&str] = &[
    "class_declaration",
    "struct_declaration",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
];

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut b = Builder::new(Lang::CSharp, src);
    let mut first_namespace = None;
    declarations(&mut b, root, "", &mut first_namespace);
    if b.syn.package.is_none() {
        b.syn.package = first_namespace;
    }
    b.finish(root, &RULES)
}

/// The declarations in a file or a namespace's body; `namespace` is the one they're in.
fn declarations<'t>(
    b: &mut Builder<'t, '_>,
    container: Node<'t>,
    namespace: &str,
    first_namespace: &mut Option<String>,
) {
    let mut namespace = namespace.to_string();
    for node in named_children(container) {
        match node.kind() {
            "using_directive" => {
                using(b, node);
                b.not_module_code.push(node);
            }
            "namespace_declaration" | "file_scoped_namespace_declaration" => {
                let Some(name) = node.child_by_field_name("name") else {
                    continue;
                };
                b.not_module_code.push(name);
                let inner = join(&namespace, &compact(b.text(name)));
                first_namespace.get_or_insert_with(|| inner.clone());
                b.name(inner.clone(), NameKind::Namespace, node);
                match node.child_by_field_name("body") {
                    Some(body) => declarations(b, body, &inner, first_namespace),
                    // File-scoped: what follows is in it.
                    None => namespace = inner,
                }
            }
            kind if TYPES.contains(&kind) => {
                if b.syn.package.is_none() && !namespace.is_empty() {
                    b.syn.package = Some(namespace.clone());
                }
                type_declaration(b, node, None);
            }
            "delegate_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    b.name(b.text(name).to_string(), NameKind::Type, node);
                }
            }
            _ => {}
        }
    }
}

/// `using A.B;` and `using static A.B.C;` (wildcards), `using C = A.B.C;` (a binding).
fn using<'t>(b: &mut Builder<'t, '_>, node: Node<'t>) {
    let mut bindings = Vec::new();
    let alias = node.child_by_field_name("name");
    let target = named_children(node).into_iter().find(|n| {
        Some(n.id()) != alias.map(|a| a.id()) && matches!(n.kind(), "identifier" | "qualified_name")
    });
    if let Some(target) = target.and_then(|t| super::dotted(b.text(t))) {
        let target = target.join(".");
        match alias {
            Some(alias) => bindings.push(ImportBinding {
                local: b.text(alias).to_string(),
                spec: target,
                name: None,
                implicit_package: false,
            }),
            None => b.syn.wildcard_imports.push(target),
        }
    }
    b.syn.imports.push(ImportStmt {
        start: start_line(node),
        end: end_line(node),
        bindings,
    });
}

fn type_declaration<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>, parent: Option<usize>) {
    let Some(name) = decl.child_by_field_name("name") else {
        return;
    };
    let name = b.text(name);
    let qualified = match parent {
        Some(p) => format!("{}.{name}", b.syn.symbols[p].qualified),
        None => name.to_string(),
    };
    let kind = match decl.kind() {
        "interface_declaration" => SymbolKind::Interface,
        "enum_declaration" => SymbolKind::Enum,
        _ => SymbolKind::Class,
    };
    let self_class = Some(qualified.clone());
    let idx = b.symbol(qualified.clone(), kind, decl, parent, self_class, LEADING);
    b.syn.symbols[idx].bases = bases(decl, b.src);
    let Some(body) = decl.child_by_field_name("body") else {
        return;
    };
    for member in named_children(body) {
        let self_class = Some(qualified.clone());
        match member.kind() {
            "method_declaration" | "constructor_declaration" => {
                if let Some(name) = member.child_by_field_name("name") {
                    let method = format!("{qualified}.{}", b.text(name));
                    let kind = SymbolKind::Method;
                    b.symbol(method, kind, member, Some(idx), self_class, LEADING);
                }
            }
            "property_declaration" | "event_declaration" | "enum_member_declaration" => {
                if let Some(name) = member.child_by_field_name("name") {
                    let field = format!("{qualified}.{}", b.text(name));
                    b.name(field, NameKind::Field, member);
                }
            }
            "field_declaration" | "event_field_declaration" => {
                let declarators = named_children(member)
                    .into_iter()
                    .filter(|c| c.kind() == "variable_declaration")
                    .flat_map(named_children)
                    .filter(|d| d.kind() == "variable_declarator");
                for declarator in declarators {
                    if let Some(name) = declarator.child_by_field_name("name") {
                        let field = format!("{qualified}.{}", b.text(name));
                        b.name(field, NameKind::Field, member);
                    }
                }
            }
            "delegate_declaration" => {
                if let Some(name) = member.child_by_field_name("name") {
                    let delegate = format!("{qualified}.{}", b.text(name));
                    b.name(delegate, NameKind::Type, member);
                }
            }
            kind if TYPES.contains(&kind) => type_declaration(b, member, Some(idx)),
            _ => {}
        }
    }
}

/// `: Base<T>, IPayable, Acme.IAuditable, Base(x)`: the types' names and chains.
fn bases(decl: Node, src: &str) -> Vec<Ref> {
    named_children(decl)
        .into_iter()
        .filter(|c| c.kind() == "base_list")
        .flat_map(named_children)
        .filter_map(|t| {
            let t = match t.kind() {
                "primary_constructor_base_type" => t.child_by_field_name("type")?,
                _ => t,
            };
            let t = match t.kind() {
                "generic_name" => t.named_child(0)?,
                _ => t,
            };
            super::base_ref(t, src)
        })
        .collect()
}

fn join(outer: &str, inner: &str) -> String {
    match outer {
        "" => inner.to_string(),
        _ => format!("{outer}.{inner}"),
    }
}
