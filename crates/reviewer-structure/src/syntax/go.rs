//! Go: functions, methods (named after their receiver's type, `Invoice.Pay`), and struct and
//! interface types, whose embedded types are their bases (an interface's methods are its
//! members). Other named types, constants and variables are package-level code. In a method,
//! the receiver reads as `this`: `i.Total` in `func (i *Invoice) …` is `this.Total`.

use tree_sitter::Node;

use super::{
    Builder, FileSyntax, ImportBinding, ImportStmt, Member, NameKind, Ref, RefRules, SymbolKind,
    end_line, named_children, start_line,
};
use crate::lang::Lang;

const RULES: RefRules = RefRules {
    chains: &[
        ("selector_expression", Member::Field("field")),
        ("qualified_type", Member::Field("name")),
    ],
    members: &[],
    names: &["identifier", "type_identifier"],
    is_binding: |parent, field| {
        field == Some("name")
            && matches!(
                parent,
                "function_declaration"
                    | "type_spec"
                    | "type_alias"
                    | "const_spec"
                    | "var_spec"
                    | "parameter_declaration"
                    | "variadic_parameter_declaration"
                    | "type_parameter_declaration"
            )
    },
    split: super::dotted,
};

/// Doc comments belong to what they document.
const LEADING: &[&str] = &["comment"];

pub(super) fn extract(root: Node, src: &str) -> FileSyntax {
    let mut b = Builder::new(Lang::Go, src);
    // Methods with a named receiver: (symbol, receiver name).
    let mut receivers: Vec<(usize, String)> = Vec::new();
    for decl in named_children(root) {
        match decl.kind() {
            "package_clause" => {
                b.syn.package = decl.named_child(0).map(|n| b.text(n).to_string());
                b.not_module_code.push(decl);
            }
            "import_declaration" => {
                import(&mut b, decl);
                b.not_module_code.push(decl);
            }
            "function_declaration" => {
                if let Some(name) = decl.child_by_field_name("name") {
                    let name = b.text(name).to_string();
                    b.symbol(name, SymbolKind::Function, decl, None, None, LEADING);
                }
            }
            "method_declaration" => {
                if let Some(receiver) = method(&mut b, decl) {
                    receivers.push(receiver);
                }
            }
            "type_declaration" => types(&mut b, decl),
            "const_declaration" | "var_declaration" => values(&mut b, decl),
            _ => {}
        }
    }
    let mut syn = b.finish(root, &RULES);
    for (i, receiver) in receivers {
        for Ref(chain) in &mut syn.symbols[i].refs {
            if let Some(head) = chain.first_mut().filter(|h| **h == receiver) {
                *head = "this".into();
            }
        }
    }
    syn
}

fn import<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>) {
    let mut specs = Vec::new();
    for child in named_children(decl) {
        match child.kind() {
            "import_spec" => specs.push(child),
            "import_spec_list" => specs.extend(
                named_children(child)
                    .into_iter()
                    .filter(|s| s.kind() == "import_spec"),
            ),
            _ => {}
        }
    }
    let mut bindings = Vec::new();
    for spec in specs {
        let Some(path) = spec.child_by_field_name("path") else {
            continue;
        };
        let path = b.text(path).trim_matches(['"', '`']).to_string();
        let local = match spec.child_by_field_name("name") {
            Some(name) if name.kind() == "dot" => {
                b.syn.wildcard_imports.push(path);
                continue;
            }
            Some(name) if name.kind() == "blank_identifier" => continue,
            Some(name) => b.text(name).to_string(),
            None => package_name(&path),
        };
        bindings.push(ImportBinding {
            local,
            spec: path,
            name: None,
            implicit_package: false,
        });
    }
    b.syn.imports.push(ImportStmt {
        start: start_line(decl),
        end: end_line(decl),
        bindings,
    });
}

/// The name a package is imported under by default: its path's last segment, past a major
/// version (`…/bar/v2` is `bar`, `gopkg.in/yaml.v3` is `yaml`).
fn package_name(path: &str) -> String {
    let mut segments = path.rsplit('/');
    let last = segments.next().unwrap_or(path);
    let is_version =
        |s: &str| s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit());
    let name = if is_version(last) {
        segments.next().unwrap_or(last)
    } else {
        last
    };
    name.split('.').next().unwrap_or(name).to_string()
}

/// Adds a method as `Type.name`; returns it with its receiver's name, if it has one.
fn method<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>) -> Option<(usize, String)> {
    let name = decl.child_by_field_name("name")?;
    let receiver = named_children(decl.child_by_field_name("receiver")?)
        .into_iter()
        .find(|c| c.kind() == "parameter_declaration")?;
    let ty = b
        .text(type_node(receiver.child_by_field_name("type")?)?)
        .to_string();
    let qualified = format!("{ty}.{}", b.text(name));
    let idx = b.symbol(qualified, SymbolKind::Method, decl, None, Some(ty), LEADING);
    let var = receiver.child_by_field_name("name")?;
    Some((idx, b.text(var).to_string()))
}

/// The named type in `T`, `*T`, `T[K]` or `pkg.T`.
fn type_node(node: Node) -> Option<Node> {
    match node.kind() {
        "pointer_type" => node.named_child(0).and_then(type_node),
        "generic_type" => node.child_by_field_name("type").and_then(type_node),
        "type_identifier" | "qualified_type" => Some(node),
        _ => None,
    }
}

fn types<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>) {
    let specs: Vec<Node<'t>> = named_children(decl)
        .into_iter()
        .filter(|s| matches!(s.kind(), "type_spec" | "type_alias"))
        .collect();
    let single = specs.len() == 1;
    for spec in specs {
        let outer = if single { decl } else { spec };
        let Some(name) = spec.child_by_field_name("name") else {
            continue;
        };
        let name = b.text(name).to_string();
        let body = spec
            .child_by_field_name("type")
            .filter(|_| spec.kind() == "type_spec");
        match body {
            Some(body) if body.kind() == "struct_type" => struct_type(b, name, outer, body),
            Some(body) if body.kind() == "interface_type" => interface_type(b, name, outer, body),
            _ => b.name(name, NameKind::Type, outer),
        }
    }
}

/// A struct: its fields are names, its embedded types its bases.
fn struct_type<'t>(b: &mut Builder<'t, '_>, name: String, outer: Node<'t>, body: Node<'t>) {
    let idx = b.symbol(
        name.clone(),
        SymbolKind::Class,
        outer,
        None,
        Some(name.clone()),
        LEADING,
    );
    let fields = named_children(body)
        .into_iter()
        .filter(|c| c.kind() == "field_declaration_list")
        .flat_map(named_children)
        .filter(|f| f.kind() == "field_declaration");
    let mut bases = Vec::new();
    for field in fields {
        let mut cursor = field.walk();
        let names: Vec<Node> = field.children_by_field_name("name", &mut cursor).collect();
        if names.is_empty() {
            let base = field.child_by_field_name("type").and_then(type_node);
            bases.extend(base.and_then(|t| super::base_ref(t, b.src)));
        }
        for field_name in names {
            let qualified = format!("{name}.{}", b.text(field_name));
            b.name(qualified, NameKind::Field, field);
        }
    }
    b.syn.symbols[idx].bases = bases;
}

/// An interface: its methods are its members, its embedded interfaces its bases.
fn interface_type<'t>(b: &mut Builder<'t, '_>, name: String, outer: Node<'t>, body: Node<'t>) {
    let idx = b.symbol(
        name.clone(),
        SymbolKind::Interface,
        outer,
        None,
        Some(name.clone()),
        LEADING,
    );
    let mut bases = Vec::new();
    for elem in named_children(body) {
        match elem.kind() {
            "method_elem" => {
                if let Some(method) = elem.child_by_field_name("name") {
                    let qualified = format!("{name}.{}", b.text(method));
                    let kind = SymbolKind::Method;
                    b.symbol(
                        qualified,
                        kind,
                        elem,
                        Some(idx),
                        Some(name.clone()),
                        LEADING,
                    );
                }
            }
            "type_elem" => {
                let types = named_children(elem);
                if let [single] = types.as_slice() {
                    let base = type_node(*single).and_then(|t| super::base_ref(t, b.src));
                    bases.extend(base);
                }
            }
            _ => {}
        }
    }
    b.syn.symbols[idx].bases = bases;
}

/// Package-level constants and variables.
fn values<'t>(b: &mut Builder<'t, '_>, decl: Node<'t>) {
    let specs: Vec<Node<'t>> = named_children(decl)
        .into_iter()
        .flat_map(|c| match c.kind() {
            "var_spec_list" => named_children(c),
            _ => vec![c],
        })
        .filter(|s| matches!(s.kind(), "const_spec" | "var_spec"))
        .collect();
    let single = specs.len() == 1;
    for spec in specs {
        let at = if single { decl } else { spec };
        let mut cursor = spec.walk();
        let names: Vec<Node> = spec.children_by_field_name("name", &mut cursor).collect();
        for name in names {
            let name = b.text(name).to_string();
            if name != "_" {
                b.name(name, NameKind::Variable, at);
            }
        }
    }
}
