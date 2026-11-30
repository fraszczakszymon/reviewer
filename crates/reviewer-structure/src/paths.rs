//! What a path says on its own: the module a file is grouped under, whether it is a doc, and
//! whether it is a test (built-in globs for the common ecosystems plus the repository's own).

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use crate::error::StructureError;

/// Test files and test support (fakes, fixtures, mocks) in the common ecosystems. A repository
/// adds its own conventions (a `seed/` folder of factories, say) in settings.
pub const BUILT_IN_TEST_GLOBS: &[&str] = &[
    "**/tests/**",
    "**/test/**",
    "**/__tests__/**",
    "**/spec/**",
    "**/__mocks__/**",
    "**/fixtures/**",
    // .NET test projects (`Billing.Tests/`, `UnitTests/`) and Go test data.
    "**/*Tests/**",
    "**/testdata/**",
    "**/test_*.py",
    "**/*_test.py",
    "**/conftest.py",
    "**/*_test.go",
    "**/*.test.*",
    "**/*.spec.*",
];

/// Extensions of docs, read first.
const DOC_EXTENSIONS: &[&str] = &["md", "mdx", "rst", "adoc"];

/// Whether `path` is a doc (Markdown, reStructuredText, AsciiDoc).
pub fn is_doc(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| DOC_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Recognises test files: the built-in globs plus extra ones.
pub struct TestMatcher {
    set: GlobSet,
}

impl TestMatcher {
    /// Fails on an invalid extra glob.
    pub fn new(extra: &[String]) -> Result<Self, StructureError> {
        let mut builder = GlobSetBuilder::new();
        let globs = BUILT_IN_TEST_GLOBS
            .iter()
            .map(|g| g.to_string())
            .chain(extra.iter().cloned());
        for glob in globs {
            let compiled = GlobBuilder::new(&glob)
                .literal_separator(true)
                .build()
                .map_err(|e| StructureError::InvalidGlob {
                    glob: glob.clone(),
                    message: e.kind().to_string(),
                })?;
            builder.add(compiled);
        }
        let set = builder.build().map_err(|e| StructureError::InvalidGlob {
            glob: String::new(),
            message: e.to_string(),
        })?;
        Ok(Self { set })
    }

    pub fn is_test(&self, path: &str) -> bool {
        self.set.is_match(path)
    }
}

/// The module a file is grouped under within a section: the segment after the first
/// `modules/`, `packages/`, `apps/` or `libs/` directory (the Python module, or the TS package
/// or app); otherwise the top-level directory, or `(root)` for files at the root.
pub fn module_of(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    let dirs = &segments[..segments.len().saturating_sub(1)];
    for (i, seg) in dirs.iter().enumerate() {
        if matches!(*seg, "modules" | "packages" | "apps" | "libs")
            && let Some(name) = dirs.get(i + 1)
        {
            return (*name).to_string();
        }
    }
    dirs.first()
        .map(|d| (*d).to_string())
        .unwrap_or_else(|| "(root)".to_string())
}
