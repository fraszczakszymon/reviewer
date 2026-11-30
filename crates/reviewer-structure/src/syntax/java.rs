//! Java: classes, interfaces, enums, records and annotation types (nested ones too) with their
//! methods and constructors; `extends` and `implements` are bases, fields and enum constants
//! names. Annotations are part of what they annotate, and so are Javadoc comments. Code in a
//! method (lambdas, local and anonymous classes) belongs to the method.

use tree_sitter::Node;

use super::{
    Builder, FileSyntax, ImportBinding, ImportStmt, Member, NameKind, Ref, RefRules, SymbolKind,
    end_line, named_children, start_line,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("field_access", Member::Field("field")),
        ("scoped_type_identifier", Member::Last),
        ("scoped_identifier", Member::Field("name")),
    ],
    members: &[("method_invocation", "object", "name")],
    names: &["identifier", "type_identifier"],
    is_binding: |parent, field| match field {
        Some("name") => matches!(
            parent,
            "class_declaration"
                | "interface_declaration"
                | "enum_declaration"
                | "record_declaration"
                | "annotation_type_declaration"
                | "method_declaration"
                | "constructor_declaration"
                | "compact_constructor_declaration"
                | "annotation_type_element_declaration"
                | "variable_declarator"
                | "formal_parameter"
                | "catch_formal_parameter"
                | "enhanced_for_statement"
                | "enum_constant"
                | "resource"
        ),
        Some("key") => parent == "element_value_pair",
        Some("parameters") => parent == "lambda_expression",
        _ => matches!(parent, "inferred_parameters" | "type_parameter"),
    },
    split: super::dotted,
};

/// Javadoc and other comments directly above belong to what they document.
const LEADING: &[&str] = &["block_comment", "line_comment"];

const TYPES: &[&str] = &[
    "class_declaration",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
    "annotation_type_declaration",
];

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut b = Builder::new(Lang::Java, src);
    for node in named_children(root) {
        match node.kind() {
            "package_declaration" => {
                b.syn.package = named_children(node)
                    .into_iter()
                    .find(|n| matches!(n.kind(), "scoped_identifier" | "identifier"))
                    .map(|n| compact(b.text(n)));
                b.not_module_code.push(node);
            }
            "import_declaration" => {
                import(&mut b, node);
                b.not_module_code.push(node);
            }
            kind if TYPES.contains(&kind) => type_declaration(&mut b, node, None),
            _ => {}
        }
    }
    b.finish(root, &RULES)
}

/// `import a.b.C;`, `import static a.b.C.m;` (a binding), `import a.b.*;` (a wildcard).
fn import<'t>(b: &mut Builder<'t, '_>, node: Node<'t>) {
    let mut bindings = Vec::new();
    let parts = named_children(node);
    let name = parts
        .iter()
        .find(|n| matches!(n.kind(), "scoped_identifier" | "identifier"))
        .map(|n| compact(b.text(*n)));
    if let Some(name) = name {
        if parts.iter().any(|n| n.kind() == "asterisk") {
            b.syn.wildcard_imports.push(name);
        } else {
            bindings.push(ImportBinding {
                local: name.rsplit('.').next().unwrap_or(&name).to_string(),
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
        "interface_declaration" | "annotation_type_declaration" => SymbolKind::Interface,
        "enum_declaration" => SymbolKind::Enum,
        _ => SymbolKind::Class,
    };
    let self_class = Some(qualified.clone());
    let idx = b.symbol(qualified.clone(), kind, decl, parent, self_class, LEADING);
    b.syn.symbols[idx].bases = bases(decl, b.src);
    if let Some(body) = decl.child_by_field_name("body") {
        members(b, body, idx, &qualified);
    }
}

fn members<'t>(b: &mut Builder<'t, '_>, body: Node<'t>, class: usize, qualified: &str) {
    for member in named_children(body) {
        match member.kind() {
            "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "annotation_type_element_declaration" => {
                if let Some(name) = member.child_by_field_name("name") {
                    let method = format!("{qualified}.{}", b.text(name));
                    let self_class = Some(qualified.to_string());
                    let kind = SymbolKind::Method;
                    b.symbol(method, kind, member, Some(class), self_class, LEADING);
                }
            }
            "field_declaration" | "constant_declaration" => {
                let mut cursor = member.walk();
                let declarators: Vec<Node> = member
                    .children_by_field_name("declarator", &mut cursor)
                    .collect();
                for declarator in declarators {
                    if let Some(name) = declarator.child_by_field_name("name") {
                        let field = format!("{qualified}.{}", b.text(name));
                        b.name(field, NameKind::Field, member);
                    }
                }
            }
            "enum_constant" => {
                if let Some(name) = member.child_by_field_name("name") {
                    b.name(
                        format!("{qualified}.{}", b.text(name)),
                        NameKind::Field,
                        member,
                    );
                }
            }
            "enum_body_declarations" => members(b, member, class, qualified),
            kind if TYPES.contains(&kind) => type_declaration(b, member, Some(class)),
            _ => {}
        }
    }
}

/// `extends A<T>`, `implements B, c.D`: the types' names and chains.
fn bases(decl: Node, src: &str) -> Vec<Ref> {
    let mut types = Vec::new();
    for clause in named_children(decl) {
        match clause.kind() {
            "superclass" => types.extend(named_children(clause)),
            "super_interfaces" | "extends_interfaces" => {
                types.extend(named_children(clause).into_iter().flat_map(named_children))
            }
            _ => {}
        }
    }
    types
        .into_iter()
        .filter_map(|t| match t.kind() {
            "generic_type" => t.named_child(0),
            _ => Some(t),
        })
        .filter(|t| matches!(t.kind(), "type_identifier" | "scoped_type_identifier"))
        .filter_map(|t| super::base_ref(t, src))
        .collect()
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
