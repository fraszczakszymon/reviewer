//! Definitions in the languages the flow doesn't parse (story 198): Java, Kotlin, Go, Rust, C,
//! C++, C#, Swift, Ruby, PHP, Scala, Dart, Elixir, Lua, shell scripts and HCL (Terraform), for the
//! symbol index only. Python and TypeScript keep their full extractors (`syntax`).
//!
//! Each language runs a tree-sitter **tags query**, the one its grammar ships (GitHub's code
//! navigation uses the same), plus a few patterns of ours for what it leaves out (Java and C#
//! enums, records and properties, Go's package-level constants and variables), or one of ours
//! where the grammar ships none (Kotlin, Scala, shell). A definition inside a class-like one (or a
//! module or namespace) is named after it (`Invoice.total`); a function in a class is a method; a
//! Rust `impl` names its functions after its type, a Go method after its receiver. HCL has no query: its blocks are
//! named as Terraform addresses (`aws_s3_bucket.logs`, `module.vpc`, `var.region`).

use std::sync::OnceLock;

use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

use crate::definitions::{Definition, DefinitionKind};

/// The languages read with a tags query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagLang {
    Java,
    Kotlin,
    Go,
    Rust,
    C,
    Cpp,
    CSharp,
    Swift,
    Ruby,
    Php,
    Scala,
    Dart,
    Elixir,
    Lua,
    Bash,
    Hcl,
}

const ALL: [TagLang; 16] = [
    TagLang::Java,
    TagLang::Kotlin,
    TagLang::Go,
    TagLang::Rust,
    TagLang::C,
    TagLang::Cpp,
    TagLang::CSharp,
    TagLang::Swift,
    TagLang::Ruby,
    TagLang::Php,
    TagLang::Scala,
    TagLang::Dart,
    TagLang::Elixir,
    TagLang::Lua,
    TagLang::Bash,
    TagLang::Hcl,
];

const JAVA_EXTRA: &str = r#"
(enum_declaration name: (identifier) @name) @definition.enum
(record_declaration name: (identifier) @name) @definition.class
(annotation_type_declaration name: (identifier) @name) @definition.interface
(field_declaration declarator: (variable_declarator name: (identifier) @name)) @definition.field
"#;

const CSHARP_EXTRA: &str = r#"
(enum_declaration name: (identifier) @name) @definition.enum
(struct_declaration name: (identifier) @name) @definition.class
(record_declaration name: (identifier) @name) @definition.class
(property_declaration name: (identifier) @name) @definition.property
(delegate_declaration name: (identifier) @name) @definition.type
"#;

const GO_EXTRA: &str = r#"
(source_file (const_declaration (const_spec name: (identifier) @name) @definition.constant))
(source_file (var_declaration (var_spec name: (identifier) @name) @definition.variable))
"#;

const KOTLIN: &str = r#"
(class_declaration name: (identifier) @name) @definition.class
(object_declaration name: (identifier) @name) @definition.object
(companion_object name: (identifier) @name) @definition.object
(function_declaration name: (identifier) @name) @definition.function
(property_declaration (variable_declaration (identifier) @name)) @definition.property
(type_alias type: (identifier) @name) @definition.type
"#;

/// The definitions of the grammar's own `queries/tags.scm` (its crate doesn't export it).
const SCALA: &str = r#"
(package_clause name: (package_identifier) @name) @definition.module
(trait_definition name: (identifier) @name) @definition.interface
(enum_definition name: (identifier) @name) @definition.enum
(simple_enum_case name: (identifier) @name) @definition.class
(full_enum_case name: (identifier) @name) @definition.class
(class_definition name: (identifier) @name) @definition.class
(object_definition name: (identifier) @name) @definition.object
(function_definition name: (identifier) @name) @definition.function
(val_definition pattern: (identifier) @name) @definition.variable
(given_definition name: (identifier) @name) @definition.variable
(var_definition pattern: (identifier) @name) @definition.variable
(val_declaration name: (identifier) @name) @definition.variable
(var_declaration name: (identifier) @name) @definition.variable
(type_definition name: (type_identifier) @name) @definition.type
"#;

const BASH: &str = r#"
(function_definition name: (word) @name) @definition.function
"#;

impl TagLang {
    pub(crate) fn for_path(path: &str) -> Option<TagLang> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())?;
        Some(match ext.as_str() {
            "java" => TagLang::Java,
            "kt" | "kts" => TagLang::Kotlin,
            "go" => TagLang::Go,
            "rs" => TagLang::Rust,
            "c" => TagLang::C,
            // Headers: C++ reads C's too.
            "h" | "hh" | "hpp" | "hxx" | "cc" | "cpp" | "cxx" | "c++" | "ipp" => TagLang::Cpp,
            "cs" => TagLang::CSharp,
            "swift" => TagLang::Swift,
            "rb" | "rake" => TagLang::Ruby,
            "php" => TagLang::Php,
            "scala" | "sc" => TagLang::Scala,
            "dart" => TagLang::Dart,
            "ex" | "exs" => TagLang::Elixir,
            "lua" => TagLang::Lua,
            "sh" | "bash" => TagLang::Bash,
            "tf" | "hcl" => TagLang::Hcl,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        ALL.iter().position(|lang| *lang == self).unwrap_or(0)
    }

    fn grammar(self) -> Language {
        match self {
            TagLang::Java => tree_sitter_java::LANGUAGE.into(),
            TagLang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
            TagLang::Go => tree_sitter_go::LANGUAGE.into(),
            TagLang::Rust => tree_sitter_rust::LANGUAGE.into(),
            TagLang::C => tree_sitter_c::LANGUAGE.into(),
            TagLang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            TagLang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            TagLang::Swift => tree_sitter_swift::LANGUAGE.into(),
            TagLang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            TagLang::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            TagLang::Scala => tree_sitter_scala::LANGUAGE.into(),
            TagLang::Dart => tree_sitter_dart::LANGUAGE.into(),
            TagLang::Elixir => tree_sitter_elixir::LANGUAGE.into(),
            TagLang::Lua => tree_sitter_lua::LANGUAGE.into(),
            TagLang::Bash => tree_sitter_bash::LANGUAGE.into(),
            TagLang::Hcl => tree_sitter_hcl::LANGUAGE.into(),
        }
    }

    /// The grammar's tags query and ours; `None` for HCL (read without a query).
    fn queries(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            TagLang::Java => (tree_sitter_java::TAGS_QUERY, JAVA_EXTRA),
            TagLang::Kotlin => (KOTLIN, ""),
            TagLang::Go => (tree_sitter_go::TAGS_QUERY, GO_EXTRA),
            TagLang::Rust => (tree_sitter_rust::TAGS_QUERY, ""),
            TagLang::C => (tree_sitter_c::TAGS_QUERY, ""),
            TagLang::Cpp => (tree_sitter_cpp::TAGS_QUERY, ""),
            TagLang::CSharp => (tree_sitter_c_sharp::TAGS_QUERY, CSHARP_EXTRA),
            TagLang::Swift => (tree_sitter_swift::TAGS_QUERY, ""),
            TagLang::Ruby => (tree_sitter_ruby::TAGS_QUERY, ""),
            TagLang::Php => (tree_sitter_php::TAGS_QUERY, ""),
            TagLang::Scala => (SCALA, ""),
            TagLang::Dart => (tree_sitter_dart::TAGS_QUERY, ""),
            TagLang::Elixir => (tree_sitter_elixir::TAGS_QUERY, ""),
            TagLang::Lua => (tree_sitter_lua::TAGS_QUERY, ""),
            TagLang::Bash => (BASH, ""),
            TagLang::Hcl => return None,
        })
    }

    /// The compiled query, once per language: the grammar's with ours, or the grammar's alone
    /// if ours doesn't compile against this grammar version.
    fn query(self) -> Option<&'static Query> {
        static QUERIES: [OnceLock<Option<Query>>; ALL.len()] = [const { OnceLock::new() }; 16];
        QUERIES[self.index()]
            .get_or_init(|| {
                let (shipped, ours) = self.queries()?;
                let language = self.grammar();
                Query::new(&language, &format!("{shipped}\n{ours}"))
                    .or_else(|_| Query::new(&language, shipped))
                    .ok()
            })
            .as_ref()
    }
}

/// The definitions in `text`, in a language read with a tags query; `None` when its grammar
/// can't be loaded.
pub(crate) fn definitions(lang: TagLang, text: &str) -> Option<Vec<Definition>> {
    let mut parser = Parser::new();
    parser.set_language(&lang.grammar()).ok()?;
    let tree = parser.parse(text, None)?;
    let root = tree.root_node();
    let found = if lang == TagLang::Hcl {
        hcl(root, text)
    } else {
        tagged(lang, lang.query()?, root, text)
    };
    Some(found)
}

/// One definition found by the query, before it's named after what holds it.
struct Found<'t> {
    node: Node<'t>,
    name: String,
    kind: DefinitionKind,
}

fn tagged(lang: TagLang, query: &Query, root: Node, text: &str) -> Vec<Definition> {
    let names = query.capture_names();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, root, text.as_bytes());
    let mut found: Vec<Found> = Vec::new();
    while let Some(matched) = matches.next() {
        let mut name = None;
        let mut definition = None;
        for capture in matched.captures {
            let capture_name = names[capture.index as usize];
            if capture_name == "name" {
                name = Some(capture.node);
            } else if let Some(kind) = capture_name.strip_prefix("definition.") {
                definition = Some((capture.node, kind));
            }
        }
        let (Some(name), Some((node, kind))) = (name, definition) else {
            continue;
        };
        let Some(kind) = kind_of(kind) else {
            continue;
        };
        let name = node_text(name, text).trim().to_owned();
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        // One node matched by two patterns (a Rust function in an `impl`): the method wins.
        if let Some(same) = found
            .iter_mut()
            .find(|other| other.node.id() == node.id() && other.name == name)
        {
            if kind == DefinitionKind::Method {
                same.kind = kind;
            }
            continue;
        }
        found.push(Found { node, name, kind });
    }
    found.sort_by_key(|found| {
        (
            found.node.start_byte(),
            std::cmp::Reverse(found.node.end_byte()),
        )
    });

    // Name each one after the innermost class-like definition holding it.
    let mut out = Vec::with_capacity(found.len());
    // The containers holding the definition at hand: (end byte, qualified name, kind).
    let mut open: Vec<(usize, String, DefinitionKind)> = Vec::new();
    for item in &found {
        while open
            .last()
            .is_some_and(|(end, ..)| *end <= item.node.start_byte())
        {
            open.pop();
        }
        let (outer, in_type) = match open.last() {
            Some((_, qualified, kind)) => {
                (Some(qualified.clone()), *kind != DefinitionKind::Namespace)
            }
            None => match implicit_container(lang, item.node, text) {
                Some(outer) => (Some(outer), true),
                None => (None, false),
            },
        };
        let mut kind = item.kind;
        // A function in a class is a method; in a module or namespace, still a function.
        if in_type && kind == DefinitionKind::Function {
            kind = DefinitionKind::Method;
        }
        if outer.is_none() && kind == DefinitionKind::Field {
            kind = DefinitionKind::Variable;
        }
        let qualified = match &outer {
            Some(outer) => format!("{outer}.{}", item.name),
            None => item.name.clone(),
        };
        if is_container(item.kind) {
            open.push((item.node.end_byte(), qualified.clone(), item.kind));
        }
        out.push(Definition {
            name: item.name.clone(),
            qualified,
            kind,
            start_line: start_line(item.node),
            end_line: end_line(item.node),
        });
    }
    out
}

fn kind_of(capture: &str) -> Option<DefinitionKind> {
    Some(match capture {
        "class" | "struct" | "union" | "object" => DefinitionKind::Class,
        "interface" | "trait" | "protocol" => DefinitionKind::Interface,
        "module" | "namespace" | "package" => DefinitionKind::Namespace,
        "function" | "macro" => DefinitionKind::Function,
        "method" | "constructor" => DefinitionKind::Method,
        "type" => DefinitionKind::Type,
        "enum" => DefinitionKind::Enum,
        "constant" | "variable" => DefinitionKind::Variable,
        "field" | "property" => DefinitionKind::Field,
        _ => return None,
    })
}

/// Whether definitions inside one of this kind are named after it.
fn is_container(kind: DefinitionKind) -> bool {
    matches!(
        kind,
        DefinitionKind::Class
            | DefinitionKind::Interface
            | DefinitionKind::Namespace
            | DefinitionKind::Enum
            | DefinitionKind::Type
    )
}

/// What holds a definition the query doesn't nest it in: a Rust `impl`'s type, a Go method's
/// receiver type.
fn implicit_container(lang: TagLang, node: Node, text: &str) -> Option<String> {
    match lang {
        TagLang::Rust => {
            let mut parent = node.parent();
            while let Some(current) = parent {
                if current.kind() == "impl_item" {
                    let ty = current.child_by_field_name("type")?;
                    return Some(base_type(node_text(ty, text)));
                }
                if current.kind() == "function_item" {
                    return None;
                }
                parent = current.parent();
            }
            None
        }
        TagLang::Go if node.kind() == "method_declaration" => {
            let receiver = node.child_by_field_name("receiver")?;
            let mut cursor = receiver.walk();
            let parameter = receiver
                .named_children(&mut cursor)
                .find(|child| child.kind() == "parameter_declaration")?;
            let ty = parameter.child_by_field_name("type")?;
            Some(base_type(node_text(ty, text)))
        }
        _ => None,
    }
}

/// `*Shift`, `Shift[T]`, `Shift<T>`, `&mut Shift` → `Shift`.
fn base_type(written: &str) -> String {
    let trimmed = written
        .trim()
        .trim_start_matches(['*', '&'])
        .trim_start_matches("mut ")
        .trim();
    trimmed
        .split(['<', '['])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_owned()
}

/// Terraform's top-level blocks, named as it addresses them, and `locals` attributes.
fn hcl(root: Node, text: &str) -> Vec<Definition> {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    let bodies: Vec<Node> = root
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "body")
        .collect();
    for body in bodies {
        let mut cursor = body.walk();
        for block in body.named_children(&mut cursor) {
            if block.kind() != "block" {
                continue;
            }
            let mut parts = block.walk();
            let mut kind_name = None;
            let mut labels = Vec::new();
            let mut inner = None;
            for part in block.named_children(&mut parts) {
                match part.kind() {
                    "identifier" if kind_name.is_none() => {
                        kind_name = Some(node_text(part, text).to_owned())
                    }
                    "string_lit" => labels.push(node_text(part, text).trim_matches('"').to_owned()),
                    "body" => inner = Some(part),
                    _ => {}
                }
            }
            let Some(kind_name) = kind_name else { continue };
            let push = |out: &mut Vec<Definition>, name: &str, qualified: String, kind, node| {
                out.push(Definition {
                    name: name.to_owned(),
                    qualified,
                    kind,
                    start_line: start_line(node),
                    end_line: end_line(node),
                });
            };
            match (kind_name.as_str(), labels.as_slice()) {
                ("resource", [ty, name]) => push(
                    &mut out,
                    name,
                    format!("{ty}.{name}"),
                    DefinitionKind::Class,
                    block,
                ),
                ("data", [ty, name]) => push(
                    &mut out,
                    name,
                    format!("data.{ty}.{name}"),
                    DefinitionKind::Class,
                    block,
                ),
                ("module", [name]) => push(
                    &mut out,
                    name,
                    format!("module.{name}"),
                    DefinitionKind::Namespace,
                    block,
                ),
                ("variable", [name]) => push(
                    &mut out,
                    name,
                    format!("var.{name}"),
                    DefinitionKind::Variable,
                    block,
                ),
                ("output", [name]) => push(
                    &mut out,
                    name,
                    format!("output.{name}"),
                    DefinitionKind::Field,
                    block,
                ),
                ("provider", [name]) => push(
                    &mut out,
                    name,
                    format!("provider.{name}"),
                    DefinitionKind::Namespace,
                    block,
                ),
                ("locals", []) => {
                    let Some(inner) = inner else { continue };
                    let mut attributes = inner.walk();
                    for attribute in inner.named_children(&mut attributes) {
                        if attribute.kind() != "attribute" {
                            continue;
                        }
                        let mut names = attribute.walk();
                        let Some(name) = attribute
                            .named_children(&mut names)
                            .find(|child| child.kind() == "identifier")
                        else {
                            continue;
                        };
                        let name = node_text(name, text);
                        push(
                            &mut out,
                            name,
                            format!("local.{name}"),
                            DefinitionKind::Variable,
                            attribute,
                        );
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn node_text<'a>(node: Node, text: &'a str) -> &'a str {
    node.utf8_text(text.as_bytes()).unwrap_or("")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_compiles_with_our_patterns() {
        for lang in ALL {
            let Some((shipped, ours)) = lang.queries() else {
                continue;
            };
            let language = lang.grammar();
            Query::new(&language, &format!("{shipped}\n{ours}"))
                .unwrap_or_else(|error| panic!("{lang:?}: {error}"));
        }
    }

    #[test]
    fn base_types_lose_pointers_and_generics() {
        assert_eq!(base_type("*Shift"), "Shift");
        assert_eq!(base_type("Shift[T]"), "Shift");
        assert_eq!(base_type("Planner<'a, T>"), "Planner");
    }
}
