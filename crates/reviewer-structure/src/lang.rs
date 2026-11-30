//! Which files the engine parses, and with which tree-sitter grammar.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Lang {
    Python,
    TypeScript,
    /// TSX; also used for plain JavaScript (`.js`, `.jsx`, `.mjs`, `.cjs`).
    Tsx,
    Go,
    Java,
    /// Kotlin, scripts (`.kts`) too.
    Kotlin,
}

impl Lang {
    pub(crate) fn for_path(path: &str) -> Option<Lang> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map(|(_, ext)| ext)?;
        match ext {
            "py" | "pyi" => Some(Lang::Python),
            "ts" | "mts" | "cts" => Some(Lang::TypeScript),
            "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(Lang::Tsx),
            "go" => Some(Lang::Go),
            "java" => Some(Lang::Java),
            "kt" | "kts" => Some(Lang::Kotlin),
            _ => None,
        }
    }

    pub(crate) fn is_python(self) -> bool {
        self == Lang::Python
    }

    /// Whether a bare name in a class's code can be one of its members (an implicit `this`).
    pub(crate) fn implicit_this(self) -> bool {
        matches!(self, Lang::Java | Lang::Kotlin)
    }

    /// Java and Kotlin: packages shared across both.
    pub(crate) fn is_jvm(self) -> bool {
        matches!(self, Lang::Java | Lang::Kotlin)
    }

    pub(crate) fn grammar(self) -> tree_sitter::Language {
        match self {
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        }
    }
}
