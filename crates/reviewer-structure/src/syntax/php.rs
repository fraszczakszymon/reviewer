//! PHP: functions (also those defined under a top-level `if`, as helpers files do), classes,
//! interfaces, traits and enums with their methods, in a namespace (`namespace A\B;` or
//! blocks); `extends`, `implements` and used traits are bases. Properties, class constants and
//! enum cases are names, and so are top-level constants. Attributes and doc comments belong to
//! what they annotate. Names are dotted (`App\Models\Invoice` is `App.Models.Invoice`), and
//! `$this`, `self` and `static` read as `this`.

use tree_sitter::Node;

use super::{
    Builder, FileSyntax, ImportBinding, ImportStmt, Member, NameKind, Ref, RefRules, SymbolKind,
    end_line, is_identifier, named_children, start_line,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("qualified_name", Member::Nowhere),
        ("class_constant_access_expression", Member::Last),
    ],
    members: &[
        ("member_call_expression", "object", "name"),
        ("nullsafe_member_call_expression", "object", "name"),
        ("member_access_expression", "object", "name"),
        ("nullsafe_member_access_expression", "object", "name"),
        ("scoped_call_expression", "scope", "name"),
        ("scoped_property_access_expression", "scope", "name"),
    ],
    names: &["name"],
    is_binding: |parent, field| {
        matches!(parent, "variable_name" | "namespace_name" | "const_element")
            || field == Some("alias")
            || (field == Some("name")
                && matches!(
                    parent,
                    "class_declaration"
                        | "interface_declaration"
                        | "trait_declaration"
                        | "enum_declaration"
                        | "function_definition"
                        | "method_declaration"
                        | "enum_case"
                        | "argument"
                ))
    },
    split,
};

/// Doc comments directly above belong to what they document.
const LEADING: &[&str] = &["comment"];

/// A reference's text as a chain: `\A\B::c` is `\`, `A`, `B`, `c`; `$this->a` is `this`, `a`.
fn split(text: &str) -> Option<Vec<String>> {
    let compact = super::compact(text);
    let (absolute, path) = match compact.strip_prefix('\\') {
        Some(path) => (true, path),
        None => (false, compact.as_str()),
    };
    let path = path
        .replace("?->", "\\")
        .replace("->", "\\")
        .replace("::", "\\");
    let mut chain: Vec<String> = absolute.then(|| "\\".to_string()).into_iter().collect();
    for (i, part) in path.split('\\').enumerate() {
        let part = match part {
            "$this" | "self" | "static" if i == 0 => "this",
            p if p.starts_with('$') && i == 0 => return None,
            p => p.strip_prefix('$').unwrap_or(p),
        };
        if !is_identifier(part) {
            return None;
        }
        chain.push(part.to_string());
    }
    Some(chain)
}

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut b = Builder::new(Lang::Php, src);
    statements(&mut b, root, "");
    b.finish(root, &RULES)
}

/// The statements of a file, a namespace's body or a top-level `if`; `namespace` is the one
/// they're in.
fn statements<'t>(b: &mut Builder<'t, '_>, container: Node<'t>, namespace: &str) {
    let mut namespace = namespace.to_string();
    for node in named_children(container) {
        match node.kind() {
            "namespace_definition" => {
                let name = node.child_by_field_name("name");
                let inner = name.map(|n| dotted_name(b.text(n))).unwrap_or_default();
                if let Some(name) = name {
                    b.not_module_code.push(name);
                    b.name(inner.clone(), NameKind::Namespace, node);
                    b.syn.package.get_or_insert_with(|| inner.clone());
                }
                match node.child_by_field_name("body") {
                    Some(body) => statements(b, body, &inner),
                    None => namespace = inner,
                }
            }
            "namespace_use_declaration" => {
                use_declaration(b, node);
                b.not_module_code.push(node);
            }
            "class_declaration"
            | "interface_declaration"
            | "trait_declaration"
            | "enum_declaration" => class(b, node),
            "function_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let name = b.text(name).to_string();
                    b.symbol(name, SymbolKind::Function, node, None, None, LEADING);
                }
            }
            "const_declaration" => {
                for name in const_names(node) {
                    let name = b.text(name).to_string();
                    b.name(name, NameKind::Variable, node);
                }
            }
            "if_statement" | "compound_statement" | "else_clause" | "else_if_clause" => {
                statements(b, node, &namespace)
            }
            _ => {}
        }
    }
}

/// `use A\B;`, `use A\B as C;`, `use function A\f;`, `use A\{B, C as D};`: bindings.
fn use_declaration<'t>(b: &mut Builder<'t, '_>, node: Node<'t>) {
    let parts = named_children(node);
    let group = node.child_by_field_name("body");
    let prefix = parts
        .iter()
        .find(|p| p.kind() == "namespace_name")
        .filter(|_| group.is_some())
        .map(|p| dotted_name(b.text(*p)));
    let clauses = match group {
        Some(group) => named_children(group),
        None => parts,
    };
    let mut bindings = Vec::new();
    for clause in clauses
        .into_iter()
        .filter(|c| c.kind() == "namespace_use_clause")
    {
        let alias = clause.child_by_field_name("alias");
        let Some(target) = named_children(clause)
            .into_iter()
            .find(|n| Some(n.id()) != alias.map(|a| a.id()))
        else {
            continue;
        };
        let target = dotted_name(b.text(target));
        let spec = match &prefix {
            Some(prefix) => format!("{prefix}.{target}"),
            None => target,
        };
        let local = match alias {
            Some(alias) => b.text(alias).to_string(),
            None => spec.rsplit('.').next().unwrap_or(&spec).to_string(),
        };
        bindings.push(ImportBinding {
            local,
            spec,
            name: None,
            implicit_package: false,
        });
    }
    b.syn.imports.push(ImportStmt {
        start: start_line(node),
        end: end_line(node),
        bindings,
    });
}

fn class<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>) {
    let Some(name) = decl.child_by_field_name("name") else {
        return;
    };
    let name = b.text(name).to_string();
    let kind = match decl.kind() {
        "interface_declaration" | "trait_declaration" => SymbolKind::Interface,
        "enum_declaration" => SymbolKind::Enum,
        _ => SymbolKind::Class,
    };
    let idx = b.symbol(name.clone(), kind, decl, None, Some(name.clone()), LEADING);
    let mut bases: Vec<Ref> = named_children(decl)
        .into_iter()
        .filter(|c| matches!(c.kind(), "base_clause" | "class_interface_clause"))
        .flat_map(named_children)
        .filter_map(|t| split(b.text(t)).map(Ref))
        .collect();
    let Some(body) = decl.child_by_field_name("body") else {
        b.syn.symbols[idx].bases = bases;
        return;
    };
    for member in named_children(body) {
        match member.kind() {
            "method_declaration" => {
                if let Some(method) = member.child_by_field_name("name") {
                    let qualified = format!("{name}.{}", b.text(method));
                    let self_class = Some(name.clone());
                    let kind = SymbolKind::Method;
                    b.symbol(qualified, kind, member, Some(idx), self_class, LEADING);
                }
            }
            "property_declaration" => {
                let properties = named_children(member)
                    .into_iter()
                    .filter(|p| p.kind() == "property_element")
                    .filter_map(|p| p.child_by_field_name("name"));
                for property in properties {
                    let property = b.text(property).trim_start_matches('$');
                    b.name(format!("{name}.{property}"), NameKind::Field, member);
                }
            }
            "const_declaration" => {
                for constant in const_names(member) {
                    let field = format!("{name}.{}", b.text(constant));
                    b.name(field, NameKind::Field, member);
                }
            }
            "enum_case" => {
                if let Some(case) = member.child_by_field_name("name") {
                    b.name(format!("{name}.{}", b.text(case)), NameKind::Field, member);
                }
            }
            // `use HasLines;`: the trait is a base.
            "use_declaration" => bases.extend(
                named_children(member)
                    .into_iter()
                    .filter_map(|t| split(b.text(t)).map(Ref)),
            ),
            _ => {}
        }
    }
    b.syn.symbols[idx].bases = bases;
}

/// The names a `const` declaration declares.
fn const_names(decl: Node) -> Vec<Node> {
    named_children(decl)
        .into_iter()
        .filter(|c| c.kind() == "const_element")
        .filter_map(|c| named_children(c).into_iter().find(|n| n.kind() == "name"))
        .collect()
}

/// `App\Models\Invoice` (with or without a leading `\`) as `App.Models.Invoice`.
fn dotted_name(text: &str) -> String {
    super::compact(text)
        .trim_start_matches('\\')
        .replace('\\', ".")
}
