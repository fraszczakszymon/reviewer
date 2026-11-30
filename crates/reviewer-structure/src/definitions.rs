//! The definitions of one file, for the symbol index (stories 197, 198): what a reviewer can look
//! up by name. Python, TS/TSX, JavaScript, Go and Java go through the flow's own parsing,
//! tolerant here: a file with a part that doesn't parse still gives the definitions around it.
//! Kotlin, Rust, C, C++, C#, Swift, Ruby, PHP, Scala, Dart, Elixir, Lua, shell and HCL go through
//! their grammar's tags query (`tags.rs`).

use serde::{Deserialize, Serialize};

use crate::lang::Lang;
use crate::syntax::{self, NameKind, SymbolKind};
use crate::tags::{self, TagLang};

/// What a [`Definition`] defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DefinitionKind {
    Class,
    Function,
    Method,
    /// A React component (a function or class returning JSX).
    Component,
    /// A React hook (`useSomething`).
    Hook,
    /// A module-level variable or constant.
    Variable,
    /// A class-level attribute (a model's column, a dataclass field).
    Field,
    Interface,
    Type,
    Enum,
    Namespace,
}

impl DefinitionKind {
    /// Every kind, for parsing stored names.
    pub const ALL: [DefinitionKind; 11] = [
        DefinitionKind::Class,
        DefinitionKind::Function,
        DefinitionKind::Method,
        DefinitionKind::Component,
        DefinitionKind::Hook,
        DefinitionKind::Variable,
        DefinitionKind::Field,
        DefinitionKind::Interface,
        DefinitionKind::Type,
        DefinitionKind::Enum,
        DefinitionKind::Namespace,
    ];

    /// A stable name, for storage.
    pub fn as_str(self) -> &'static str {
        match self {
            DefinitionKind::Class => "class",
            DefinitionKind::Function => "function",
            DefinitionKind::Method => "method",
            DefinitionKind::Component => "component",
            DefinitionKind::Hook => "hook",
            DefinitionKind::Variable => "variable",
            DefinitionKind::Field => "field",
            DefinitionKind::Interface => "interface",
            DefinitionKind::Type => "type",
            DefinitionKind::Enum => "enum",
            DefinitionKind::Namespace => "namespace",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// A named definition in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    /// The name itself (`compute`).
    pub name: String,
    /// The dotted name within the file (`ShiftCalculator.compute`).
    pub qualified: String,
    pub kind: DefinitionKind,
    /// 1-based, inclusive; decorators and an `export` keyword included.
    pub start_line: u32,
    pub end_line: u32,
}

/// Bump when [`definitions`] finds more or other definitions: indexes built with an older
/// version read their files again. 2: the languages the flow parses beyond Python and TS.
pub const DEFINITIONS_VERSION: u32 = 2;

/// Whether [`definitions`] reads files at `path` (a language it knows).
pub fn indexes(path: &str) -> bool {
    Lang::for_path(path).is_some() || TagLang::for_path(path).is_some()
}

/// The definitions in `text`, the file at `path`, in file order; `None` when its language isn't
/// one it knows.
pub fn definitions(path: &str, text: &str) -> Option<Vec<Definition>> {
    let mut out = match Lang::for_path(path) {
        Some(lang) => engine_definitions(lang, text)?,
        None => tags::definitions(TagLang::for_path(path)?, text)?,
    };
    // Stable: names on one line keep their order.
    out.sort_by_key(|definition| (definition.start_line, definition.end_line));
    out.dedup_by(|a, b| a.qualified == b.qualified && a.start_line == b.start_line);
    Some(out)
}

fn engine_definitions(lang: Lang, text: &str) -> Option<Vec<Definition>> {
    let syntax = syntax::parse_tolerant(lang, text)?;
    let out: Vec<Definition> = syntax
        .symbols
        .iter()
        .map(|symbol| Definition {
            name: last_segment(&symbol.qualified),
            qualified: symbol.qualified.clone(),
            kind: match symbol.kind {
                SymbolKind::Class => DefinitionKind::Class,
                SymbolKind::Interface => DefinitionKind::Interface,
                SymbolKind::Enum => DefinitionKind::Enum,
                SymbolKind::Function => DefinitionKind::Function,
                SymbolKind::Method => DefinitionKind::Method,
                SymbolKind::Component => DefinitionKind::Component,
                SymbolKind::Hook => DefinitionKind::Hook,
            },
            start_line: symbol.start,
            end_line: symbol.end,
        })
        .chain(syntax.names.iter().map(|name| Definition {
            name: last_segment(&name.qualified),
            qualified: name.qualified.clone(),
            kind: match name.kind {
                NameKind::Variable => DefinitionKind::Variable,
                NameKind::Field => DefinitionKind::Field,
                NameKind::Interface => DefinitionKind::Interface,
                NameKind::Type => DefinitionKind::Type,
                NameKind::Enum => DefinitionKind::Enum,
                NameKind::Namespace => DefinitionKind::Namespace,
            },
            start_line: name.start,
            end_line: name.end,
        }))
        .filter(|definition| !definition.name.is_empty())
        .collect();
    Some(out)
}

fn last_segment(qualified: &str) -> String {
    qualified.rsplit('.').next().unwrap_or(qualified).to_owned()
}
