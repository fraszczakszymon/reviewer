//! Best-effort name resolution: from a reference in a file to the symbol (or module-level
//! code) of the file that defines it.
//!
//! - **Python:** absolute imports are matched against the repository by path suffix (so any
//!   source root works; ties go to the candidate sharing the longest prefix with the
//!   importer, then the shortest), relative imports by directory. `__init__.py` re-exports and
//!   `from x import *` are followed.
//! - **TS:** relative specifiers, `@/…` and `~/…` (the importer's `src` root), and workspace
//!   packages named in `package.json` files; with extension and `index` probing. Named,
//!   namespace and `export *` re-exports are followed.
//! - **Go:** a package is a directory. Import paths map to directories through the `module`
//!   of the repository's `go.mod` files (the longest that prefixes the path), and `pkg.Name`
//!   resolves into that directory's files (test files left out); dot imports likewise. Names of
//!   the same package resolve across its files without an import, and so does a method of the
//!   receiver's type in another file. Calls through interfaces and other values aren't seen.
//! - **Java and Kotlin** (one another's too): a package is the directories whose path ends
//!   with it (`com/acme/billing` under any source root, `src/main/java` and `src/test/kotlin`
//!   alike; for Kotlin, which may leave a common root package out of its directories, else
//!   those ending with its last segments), files checked against their `package`. Imports name
//!   a type, a member or a Kotlin top-level declaration by its fully qualified name, resolved
//!   by trying the longest package first (`com.acme.Invoice.Line` is the nested
//!   `Invoice.Line`); Kotlin aliases bind it to another name. `.*` imports (static too) and
//!   fully qualified names in code resolve the same way. Names of the same package need no
//!   import, and a bare name in a class can be a member of it or of a class around it (an
//!   implicit `this`). Inherited members called without `this`, extension functions called on
//!   a value, and calls through instances aren't seen.
//! - **C#:** types are visible by namespace wherever their files are: the files declaring a
//!   namespace come from a scan of every `.cs` file's text (`bin/` and `obj/` left out), checked
//!   against their parse. A name resolves in the file's namespace and those around it (also
//!   qualified relative to them, or fully), then through `using A.B;` and `using static A.B.C;`;
//!   `using X = A.B.C;` aliases. A partial class's members resolve in its other files too.
//!   Global usings of other files, extension methods and calls through instances aren't seen.
//! - **PHP:** namespaces work as C#'s (the scan reads `.php` files, `vendor/` left out). A name
//!   resolves through `use` (aliases, `use function`, group `use`), in the file's namespace (or
//!   qualified relative to it), then, for functions and constants, the global one;
//!   `\A\B\C` is fully qualified. `$this->`, `self::` and `static::` name the class.
//!   Dynamic calls (`$obj->$name()`, `new $class`), `parent::`, traits' members called on
//!   `$this`, and calls through instances aren't seen.
//!
//! A Go, Java or Kotlin package and a C# or PHP namespace are each a [`Scope`]: their files,
//! and what those define at the top.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use crate::error::StructureError;
use crate::input::SourceProvider;
use crate::lang::Lang;
use crate::syntax::{self, ExportDef, FileSyntax, ImportBinding};

/// How deep re-export and import chains are followed.
const MAX_REEXPORT_DEPTH: usize = 8;

const TS_EXTENSIONS: &[&str] = &[".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs"];

/// What a reference resolves to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Target {
    Symbol {
        path: String,
        qualified: String,
    },
    /// Module-level code of a file (a constant, a type, or a name we can't see).
    Module {
        path: String,
    },
}

/// The repository's files at the revision.
pub(crate) struct PathIndex {
    files: BTreeSet<String>,
    dirs: BTreeSet<String>,
    /// Python module bases (path without `.py`, or a package directory) by last segment.
    py_bases: HashMap<String, Vec<String>>,
}

impl PathIndex {
    pub(crate) fn new(paths: impl IntoIterator<Item = String>) -> Self {
        let files: BTreeSet<String> = paths.into_iter().collect();
        let mut dirs = BTreeSet::new();
        let mut py_bases: HashMap<String, BTreeSet<String>> = HashMap::new();
        for file in &files {
            let mut dir = parent_dir(file);
            while let Some(d) = dir {
                if d.is_empty() || !dirs.insert(d.to_string()) {
                    break;
                }
                dir = parent_dir(d);
            }
            let base = file
                .strip_suffix(".py")
                .or_else(|| file.strip_suffix(".pyi"));
            let Some(base) = base else { continue };
            // The module itself, and every directory above it: directories holding Python
            // files are packages, with or without `__init__.py`.
            let mut module = Some(base.strip_suffix("/__init__").unwrap_or(base));
            while let Some(m) = module.filter(|m| !m.is_empty()) {
                let last = m.rsplit('/').next().unwrap_or(m).to_string();
                if !py_bases.entry(last).or_default().insert(m.to_string()) {
                    break;
                }
                module = parent_dir(m);
            }
        }
        let py_bases = py_bases
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect();
        Self {
            files,
            dirs,
            py_bases,
        }
    }

    pub(crate) fn files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(String::as_str)
    }

    pub(crate) fn contains(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    /// The files directly in `dir` (`""`: the root).
    fn files_in(&self, dir: &str) -> Vec<String> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        self.files
            .range(prefix.clone()..)
            .take_while(|f| f.starts_with(&prefix))
            .filter(|f| !f[prefix.len()..].contains('/'))
            .cloned()
            .collect()
    }

    fn is_dir(&self, dir: &str) -> bool {
        dir.is_empty() || self.dirs.contains(dir)
    }

    /// The directories whose path is `suffix` or ends with `/suffix`.
    fn dirs_ending_with(&self, suffix: &str) -> Vec<String> {
        let nested = format!("/{suffix}");
        self.dirs
            .iter()
            .filter(|d| *d == suffix || d.ends_with(&nested))
            .cloned()
            .collect()
    }

    // --- Python ---

    fn py_module_exists(&self, base: &str) -> bool {
        base.is_empty() || self.py_module_file(base).is_some() || self.dirs.contains(base)
    }

    fn py_module_file(&self, base: &str) -> Option<String> {
        [
            format!("{base}.py"),
            format!("{base}.pyi"),
            join(base, "__init__.py"),
        ]
        .into_iter()
        .find(|f| self.files.contains(f))
    }

    /// The module base a Python import specifier names, relative to `importer`.
    fn py_resolve_spec(&self, importer: &str, spec: &str) -> Option<String> {
        let level = spec.chars().take_while(|c| *c == '.').count();
        let rest = spec[level..].replace('.', "/");
        if level == 0 {
            return self.py_resolve_absolute(importer, &rest);
        }
        let mut dir = parent_dir(importer)?;
        for _ in 1..level {
            dir = parent_dir(dir)?;
        }
        let base = join(dir, &rest);
        self.py_module_exists(&base).then_some(base)
    }

    fn py_resolve_absolute(&self, importer: &str, rel: &str) -> Option<String> {
        let last = rel.rsplit('/').next()?;
        let suffix = format!("/{rel}");
        self.py_bases
            .get(last)?
            .iter()
            .filter(|b| *b == rel || b.ends_with(&suffix))
            .min_by_key(|b| {
                (
                    std::cmp::Reverse(common_prefix_segments(b, importer)),
                    b.len(),
                    b.as_str(),
                )
            })
            .cloned()
    }

    // --- TS ---

    fn ts_probe(&self, base: &str) -> Option<String> {
        if self.files.contains(base) {
            return Some(base.to_string());
        }
        let stripped = [".js", ".jsx", ".mjs", ".cjs"]
            .iter()
            .find_map(|e| base.strip_suffix(e));
        let stems = std::iter::once(base).chain(stripped);
        for stem in stems {
            for ext in TS_EXTENSIONS {
                let file = format!("{stem}{ext}");
                if self.files.contains(&file) {
                    return Some(file);
                }
            }
            for ext in TS_EXTENSIONS {
                let file = join(stem, &format!("index{ext}"));
                if self.files.contains(&file) {
                    return Some(file);
                }
            }
        }
        None
    }

    /// Candidate bases for `@/rest` / `~/rest`: the importer's `src` directory, else its
    /// package root's `src`, else the repository's.
    fn ts_alias_bases(&self, importer: &str, rest: &str) -> Vec<String> {
        let segments: Vec<&str> = importer.split('/').collect();
        let dirs = &segments[..segments.len().saturating_sub(1)];
        if let Some(i) = dirs.iter().rposition(|s| *s == "src") {
            return vec![join(&dirs[..=i].join("/"), rest)];
        }
        let mut bases = Vec::new();
        let mut dir = parent_dir(importer);
        while let Some(d) = dir {
            if ["package.json", "tsconfig.json"]
                .iter()
                .any(|f| self.files.contains(&join(d, f)))
            {
                bases.push(join(&join(d, "src"), rest));
                bases.push(join(d, rest));
                return bases;
            }
            dir = if d.is_empty() { None } else { parent_dir(d) };
        }
        vec![join("src", rest), rest.to_string()]
    }
}

/// Which files make up a [`Scope`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ScopeKey {
    /// A Go package: the files of `dir` declaring `package` (`None`: those that aren't tests).
    Go {
        dir: String,
        package: Option<String>,
    },
    /// A Java and Kotlin package (dotted).
    Jvm(String),
    /// A C# namespace (dotted; `""`: the global one).
    CSharp(String),
    /// A PHP namespace (dotted; `""`: the global one).
    Php(String),
}

/// The key of a package's or namespace's [`Scope`], from its dotted name.
type ScopeOf = fn(String) -> ScopeKey;

/// Files by the namespaces they seem to declare.
type NamespaceFiles = HashMap<String, Vec<String>>;

/// The files of a package or namespace, and what they define at the top.
#[derive(Default)]
struct Scope {
    /// Every symbol (qualified) → the file defining it: the one named after it if several do
    /// (a C# partial class), else the first by path.
    symbols: HashMap<String, String>,
    /// Top-level names that aren't symbols → the first file defining them.
    names: HashMap<String, String>,
}

impl Scope {
    /// What `name.rest…` means in the scope: the deepest symbol along it (a type's member may
    /// sit in another file: a Go method, a C# partial class), else a name's module.
    fn lookup(&self, name: &str, rest: &[String]) -> Option<Target> {
        let mut found = self.symbols.get(name).map(|p| (p, name.to_string()));
        let mut qualified = name.to_string();
        for member in rest {
            qualified = format!("{qualified}.{member}");
            match self.symbols.get(&qualified) {
                Some(path) => found = Some((path, qualified.clone())),
                None => break,
            }
        }
        match found {
            Some((path, qualified)) => Some(Target::Symbol {
                path: path.clone(),
                qualified,
            }),
            None => self
                .names
                .get(name)
                .map(|path| Target::Module { path: path.clone() }),
        }
    }
}

/// Resolves references across files, parsing unchanged files on demand.
pub(crate) struct Resolver<'a, S: SourceProvider + ?Sized> {
    index: &'a PathIndex,
    source: &'a S,
    cache: RefCell<HashMap<String, Option<Rc<FileSyntax>>>>,
    /// Workspace packages (name, directory), longest name first; loaded on first use.
    packages: RefCell<Option<Vec<(String, String)>>>,
    scopes: RefCell<HashMap<ScopeKey, Rc<Scope>>>,
    /// Go modules (module path, directory), longest path first; loaded on first use.
    go_modules: RefCell<Option<Vec<(String, String)>>>,
    /// The files of a language by the namespaces they seem to declare; read on first use.
    namespaces: RefCell<HashMap<Lang, Rc<NamespaceFiles>>>,
}

impl<'a, S: SourceProvider + ?Sized> Resolver<'a, S> {
    /// `known` pre-seeds the cache with the changed files' new-side syntax (`None` for files
    /// that are deleted, noise or failed to parse).
    pub(crate) fn new(
        index: &'a PathIndex,
        source: &'a S,
        known: HashMap<String, Option<Rc<FileSyntax>>>,
    ) -> Self {
        Self {
            index,
            source,
            cache: RefCell::new(known),
            packages: RefCell::new(None),
            scopes: RefCell::new(HashMap::new()),
            go_modules: RefCell::new(None),
            namespaces: RefCell::new(HashMap::new()),
        }
    }

    fn read(&self, path: &str) -> Result<Option<String>, StructureError> {
        self.source
            .read_file(path)
            .map_err(|source| StructureError::ReadFile {
                path: path.to_string(),
                source,
            })
    }

    /// The syntax of a file at the revision, if it exists and parses.
    pub(crate) fn syntax(&self, path: &str) -> Result<Option<Rc<FileSyntax>>, StructureError> {
        if let Some(cached) = self.cache.borrow().get(path) {
            return Ok(cached.clone());
        }
        let parsed = match Lang::for_path(path) {
            Some(lang) if self.index.contains(path) => self
                .source
                .read_file(path)
                .map_err(|source| StructureError::ReadFile {
                    path: path.to_string(),
                    source,
                })?
                .and_then(|text| syntax::parse(lang, &text))
                .map(Rc::new),
            _ => None,
        };
        self.cache
            .borrow_mut()
            .insert(path.to_string(), parsed.clone());
        Ok(parsed)
    }

    /// Resolves a reference written in `path` (whose syntax is `syn`). `self_class` is the
    /// class `self`/`this` refers to at that point.
    pub(crate) fn resolve(
        &self,
        path: &str,
        syn: &FileSyntax,
        chain: &[String],
        self_class: Option<&str>,
    ) -> Result<Option<Target>, StructureError> {
        self.resolve_local(path, syn, chain, self_class, 0)
    }

    fn resolve_local(
        &self,
        path: &str,
        syn: &FileSyntax,
        chain: &[String],
        self_class: Option<&str>,
        depth: usize,
    ) -> Result<Option<Target>, StructureError> {
        let Some((head, rest)) = chain.split_first() else {
            return Ok(None);
        };
        let is_self = if syn.lang.is_python() {
            head == "self" || head == "cls"
        } else {
            head == "this"
        };
        if is_self {
            let (Some(class), Some((member, members))) = (self_class, rest.split_first()) else {
                return Ok(None);
            };
            let qualified = format!("{class}.{member}");
            if syn.has_symbol(&qualified) {
                return Ok(Some(refine(path, syn, qualified, members)));
            }
            return self.member_elsewhere(path, syn, class, member, members);
        }
        if syn.lang.implicit_this()
            && let Some(class) = self_class
        {
            // A member of the class (or of a class around it), or a nested class.
            let mut around = Some(class);
            while let Some(c) = around {
                let qualified = format!("{c}.{head}");
                if syn.has_symbol(&qualified) {
                    return Ok(Some(refine(path, syn, qualified, rest)));
                }
                around = c.rsplit_once('.').map(|(outer, _)| outer);
            }
            if let Some(found) = self.member_elsewhere(path, syn, class, head, rest)? {
                return Ok(Some(found));
            }
        }
        if syn.top_level_symbol(head).is_some() {
            return Ok(Some(refine(path, syn, head.clone(), rest)));
        }
        if let Some(binding) = syn.binding(head) {
            return self.follow_binding(path, syn.lang, binding, chain, depth);
        }
        if syn.top_level_names.contains(head) {
            return Ok(Some(Target::Module {
                path: path.to_string(),
            }));
        }
        if !syn.lang.is_python() {
            return self.resolve_unimported(path, syn, head, rest);
        }
        for spec in &syn.wildcard_imports {
            let Some(file) = self
                .index
                .py_resolve_spec(path, spec)
                .and_then(|b| self.index.py_module_file(&b))
            else {
                continue;
            };
            if let Some(target) = self.resolve_export(&file, head, rest, depth + 1)? {
                return Ok(Some(target));
            }
        }
        Ok(None)
    }

    fn follow_binding(
        &self,
        importer: &str,
        lang: Lang,
        binding: &ImportBinding,
        chain: &[String],
        depth: usize,
    ) -> Result<Option<Target>, StructureError> {
        let rest = &chain[1..];
        if lang == Lang::Go {
            let (Some(dir), Some((name, rest))) =
                (self.go_package_dir(&binding.spec)?, rest.split_first())
            else {
                return Ok(None);
            };
            let package = ScopeKey::Go { dir, package: None };
            return Ok(self.scope(package)?.lookup(name, rest));
        }
        if let Some((min, key)) = namespaced(lang) {
            // The binding names the spec's last segment.
            let head = binding.spec.split('.').count() - 1;
            let qualified: Vec<String> = binding
                .spec
                .split('.')
                .map(str::to_string)
                .chain(rest.iter().cloned())
                .collect();
            return self.resolve_qualified(&qualified, min, head, key);
        }
        if lang.is_python() {
            if binding.implicit_package {
                // `import a.b.c` then `a.b.c.f`: the longest prefix of the chain that is a module.
                for k in (1..=chain.len()).rev() {
                    if let Some(base) = self
                        .index
                        .py_resolve_absolute(importer, &chain[..k].join("/"))
                    {
                        return self.walk_python_module(base, &chain[k..], depth);
                    }
                }
                return Ok(None);
            }
            let Some(base) = self.index.py_resolve_spec(importer, &binding.spec) else {
                return Ok(None);
            };
            let Some(name) = &binding.name else {
                return self.walk_python_module(base, rest, depth);
            };
            let submodule = join(&base, name);
            if self.index.py_module_exists(&submodule) {
                return self.walk_python_module(submodule, rest, depth);
            }
            let Some(file) = self.index.py_module_file(&base) else {
                return Ok(None);
            };
            let found = self.resolve_export(&file, name, rest, depth + 1)?;
            return Ok(found.or(Some(Target::Module { path: file })));
        }
        let Some(file) = self.ts_resolve(importer, &binding.spec)? else {
            return Ok(None);
        };
        let (name, rest) = match &binding.name {
            Some(name) => (name.as_str(), rest),
            None => match rest.split_first() {
                Some((name, rest)) => (name.as_str(), rest),
                None => return Ok(Some(Target::Module { path: file })),
            },
        };
        let found = self.resolve_export(&file, name, rest, depth + 1)?;
        Ok(found.or(Some(Target::Module { path: file })))
    }

    /// `base` is a Python module; descends into submodules along `rest`, then resolves the
    /// first non-module segment as a name in the deepest module file.
    fn walk_python_module(
        &self,
        base: String,
        rest: &[String],
        depth: usize,
    ) -> Result<Option<Target>, StructureError> {
        let mut base = base;
        for (i, segment) in rest.iter().enumerate() {
            let sub = join(&base, segment);
            if self.index.py_module_exists(&sub) {
                base = sub;
                continue;
            }
            let Some(file) = self.index.py_module_file(&base) else {
                return Ok(None);
            };
            let found = self.resolve_export(&file, segment, &rest[i + 1..], depth + 1)?;
            return Ok(found.or(Some(Target::Module { path: file })));
        }
        Ok(self
            .index
            .py_module_file(&base)
            .map(|path| Target::Module { path }))
    }

    /// What `name` means when imported from `file`; `None` when the file doesn't provide it.
    fn resolve_export(
        &self,
        file: &str,
        name: &str,
        rest: &[String],
        depth: usize,
    ) -> Result<Option<Target>, StructureError> {
        if depth > MAX_REEXPORT_DEPTH {
            return Ok(None);
        }
        let Some(syn) = self.syntax(file)? else {
            return Ok(None);
        };
        let chain: Vec<String> = std::iter::once(name.to_string())
            .chain(rest.iter().cloned())
            .collect();
        if syn.lang.is_python() {
            return self.resolve_local(file, &syn, &chain, None, depth);
        }
        for export in &syn.exports {
            match export {
                ExportDef::Named {
                    exported,
                    spec,
                    name: local,
                } if exported == name => {
                    let Some(spec) = spec else {
                        let chain: Vec<String> = std::iter::once(local.clone())
                            .chain(rest.iter().cloned())
                            .collect();
                        return self.resolve_local(file, &syn, &chain, None, depth + 1);
                    };
                    let Some(target_file) = self.ts_resolve(file, spec)? else {
                        return Ok(None);
                    };
                    let found = self.resolve_export(&target_file, local, rest, depth + 1)?;
                    return Ok(found.or(Some(Target::Module { path: target_file })));
                }
                ExportDef::Namespace { exported, spec } if exported == name => {
                    let Some(target_file) = self.ts_resolve(file, spec)? else {
                        return Ok(None);
                    };
                    let Some((member, rest)) = rest.split_first() else {
                        return Ok(Some(Target::Module { path: target_file }));
                    };
                    let found = self.resolve_export(&target_file, member, rest, depth + 1)?;
                    return Ok(found.or(Some(Target::Module { path: target_file })));
                }
                _ => {}
            }
        }
        if syn.top_level_symbol(name).is_some() {
            return Ok(Some(refine(file, &syn, name.to_string(), rest)));
        }
        if syn.top_level_names.contains(name) {
            return Ok(Some(Target::Module {
                path: file.to_string(),
            }));
        }
        for spec in &syn.star_exports {
            let Some(target_file) = self.ts_resolve(file, spec)? else {
                continue;
            };
            if let Some(found) = self.resolve_export(&target_file, name, rest, depth + 1)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The file a TS module specifier refers to.
    fn ts_resolve(&self, importer: &str, spec: &str) -> Result<Option<String>, StructureError> {
        let bases =
            if spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../") {
                let dir = parent_dir(importer).unwrap_or("");
                normalize(&join(dir, spec)).into_iter().collect()
            } else if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
                self.index.ts_alias_bases(importer, rest)
            } else {
                self.package_bases(spec)?
            };
        Ok(bases.iter().find_map(|base| self.index.ts_probe(base)))
    }

    /// Candidate bases for a bare specifier naming a workspace package.
    fn package_bases(&self, spec: &str) -> Result<Vec<String>, StructureError> {
        if self.packages.borrow().is_none() {
            let loaded = self.load_packages()?;
            *self.packages.borrow_mut() = Some(loaded);
        }
        let packages = self.packages.borrow();
        let found = packages.iter().flatten().find(|(name, _)| {
            spec == name
                || spec
                    .strip_prefix(name.as_str())
                    .is_some_and(|r| r.starts_with('/'))
        });
        let Some((name, dir)) = found else {
            return Ok(Vec::new());
        };
        let rest = spec[name.len()..].trim_start_matches('/');
        let rest = if rest.is_empty() { "index" } else { rest };
        Ok(vec![join(&join(dir, "src"), rest), join(dir, rest)])
    }

    fn load_packages(&self) -> Result<Vec<(String, String)>, StructureError> {
        let mut packages = BTreeMap::new();
        let manifests: Vec<&str> = self
            .index
            .files()
            .filter(|p| p.rsplit('/').next() == Some("package.json"))
            .filter(|p| !p.split('/').any(|s| s == "node_modules"))
            .collect();
        for manifest in manifests {
            let text =
                self.source
                    .read_file(manifest)
                    .map_err(|source| StructureError::ReadFile {
                        path: manifest.to_string(),
                        source,
                    })?;
            let name = text
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_string));
            if let Some(name) = name {
                let dir = parent_dir(manifest).unwrap_or("").to_string();
                packages.entry(name).or_insert(dir);
            }
        }
        let mut packages: Vec<(String, String)> = packages.into_iter().collect();
        packages.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Ok(packages)
    }

    /// A name `path` uses without defining or importing it: from its own package's other
    /// files, a wildcard import, or (written fully qualified) anywhere.
    fn resolve_unimported(
        &self,
        path: &str,
        syn: &FileSyntax,
        head: &str,
        rest: &[String],
    ) -> Result<Option<Target>, StructureError> {
        match syn.lang {
            Lang::Python | Lang::TypeScript | Lang::Tsx => Ok(None),
            Lang::Go => {
                if let Some(found) = self.scope(go_own_package(path, syn))?.lookup(head, rest) {
                    return Ok(Some(found));
                }
                for spec in &syn.wildcard_imports {
                    let Some(dir) = self.go_package_dir(spec)? else {
                        continue;
                    };
                    let package = ScopeKey::Go { dir, package: None };
                    if let Some(found) = self.scope(package)?.lookup(head, rest) {
                        return Ok(Some(found));
                    }
                }
                Ok(None)
            }
            Lang::Java | Lang::Kotlin => {
                let own = ScopeKey::Jvm(syn.package.clone().unwrap_or_default());
                if let Some(found) = self.scope(own)?.lookup(head, rest) {
                    return Ok(Some(found));
                }
                let chain = chain_of(head, rest);
                if let Some(found) = self.through_wildcards(syn, &chain, 1, ScopeKey::Jvm)? {
                    return Ok(Some(found));
                }
                if rest.is_empty() {
                    return Ok(None);
                }
                self.resolve_qualified(&chain, 1, 0, ScopeKey::Jvm)
            }
            Lang::CSharp => {
                let chain = chain_of(head, rest);
                // The file's namespace and those around it (a name in one, or one qualified
                // relative to it), down to the global one (fully qualified).
                let own = syn.package.clone().unwrap_or_default();
                let mut namespace = Some(own.as_str());
                while let Some(ns) = namespace {
                    if let Some(found) = self.in_namespace(ns, &chain, ScopeKey::CSharp)? {
                        return Ok(Some(found));
                    }
                    namespace = match ns.rsplit_once('.') {
                        Some((outer, _)) => Some(outer),
                        None if !ns.is_empty() => Some(""),
                        None => None,
                    };
                }
                self.through_wildcards(syn, &chain, 0, ScopeKey::CSharp)
            }
            Lang::Php => {
                if head == "\\" {
                    // Fully qualified: `\App\Models\Invoice`.
                    return self.resolve_qualified(rest, 0, 0, ScopeKey::Php);
                }
                // In the file's namespace (or qualified relative to it); a function or a
                // constant falls back to the global one.
                let chain = chain_of(head, rest);
                let own = syn.package.clone().unwrap_or_default();
                if let Some(found) = self.in_namespace(&own, &chain, ScopeKey::Php)? {
                    return Ok(Some(found));
                }
                if own.is_empty() {
                    return Ok(None);
                }
                self.in_namespace("", &chain, ScopeKey::Php)
            }
        }
    }

    /// `chain` written in `namespace`: a name in it, or a name qualified relative to it.
    fn in_namespace(
        &self,
        namespace: &str,
        chain: &[String],
        key: ScopeOf,
    ) -> Result<Option<Target>, StructureError> {
        let prefix: Vec<String> = namespace
            .split('.')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let at = prefix.len();
        let qualified: Vec<String> = prefix.into_iter().chain(chain.iter().cloned()).collect();
        self.resolve_qualified(&qualified, at, at, key)
    }

    /// `chain` through the file's wildcard imports: a type in an imported package or namespace
    /// (`import a.b.*`, `using A.B;`), or a member of an imported type (`import static a.B.*`,
    /// `using static A.B;`).
    fn through_wildcards(
        &self,
        syn: &FileSyntax,
        chain: &[String],
        min: usize,
        key: ScopeOf,
    ) -> Result<Option<Target>, StructureError> {
        for wildcard in &syn.wildcard_imports {
            let at = wildcard.split('.').count();
            let qualified: Vec<String> = wildcard
                .split('.')
                .map(str::to_string)
                .chain(chain.iter().cloned())
                .collect();
            let found = self.resolve_qualified(&qualified, (at - 1).max(min), at, key)?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// `class.member…` in another file of the class's package or namespace: a method of a Go
    /// type, a member of a C# partial class.
    fn member_elsewhere(
        &self,
        path: &str,
        syn: &FileSyntax,
        class: &str,
        member: &str,
        rest: &[String],
    ) -> Result<Option<Target>, StructureError> {
        let key = match syn.lang {
            Lang::Go => go_own_package(path, syn),
            Lang::CSharp => ScopeKey::CSharp(syn.package.clone().unwrap_or_default()),
            _ => return Ok(None),
        };
        let mut segments = class.split('.').map(str::to_string);
        let Some(outermost) = segments.next() else {
            return Ok(None);
        };
        let members: Vec<String> = segments
            .chain(std::iter::once(member.to_string()))
            .chain(rest.iter().cloned())
            .collect();
        let qualified = format!("{class}.{member}");
        let found = self.scope(key)?.lookup(&outermost, &members);
        Ok(found.filter(|t| match t {
            Target::Symbol { qualified: q, .. } => {
                q == &qualified || q.starts_with(&format!("{qualified}."))
            }
            Target::Module { .. } => false,
        }))
    }

    /// A fully qualified name (`com.acme.Invoice.total`): a package or namespace of at least
    /// `min` segments, a name in it and members of that, the longest package first. What it
    /// finds must reach the segment at `head`, the name as written in the code: through an
    /// import of a type (`import static a.B.*`, `using static A.B;`), a member of the type, not
    /// the type itself.
    fn resolve_qualified(
        &self,
        segments: &[String],
        min: usize,
        head: usize,
        key: ScopeOf,
    ) -> Result<Option<Target>, StructureError> {
        for k in (min..segments.len()).rev() {
            let scope = self.scope(key(segments[..k].join(".")))?;
            let reaches_head = |found: &Target| match found {
                Target::Symbol { qualified, .. } => k + qualified.split('.').count() > head,
                Target::Module { .. } => k >= head,
            };
            let found = scope.lookup(&segments[k], &segments[k + 1..]);
            if let Some(found) = found.filter(reaches_head) {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The [`Scope`] of a package or namespace, built on first use.
    fn scope(&self, key: ScopeKey) -> Result<Rc<Scope>, StructureError> {
        if let Some(scope) = self.scopes.borrow().get(&key) {
            return Ok(Rc::clone(scope));
        }
        let candidates: Vec<String> = match &key {
            ScopeKey::Go { dir, .. } => self
                .index
                .files_in(dir)
                .into_iter()
                .filter(|f| f.ends_with(".go"))
                .collect(),
            ScopeKey::Jvm(package) if package.is_empty() => Vec::new(),
            ScopeKey::Jvm(package) => self.jvm_package_files(package),
            ScopeKey::CSharp(namespace) => self.namespace_files(Lang::CSharp, namespace)?,
            ScopeKey::Php(namespace) => self.namespace_files(Lang::Php, namespace)?,
        };
        let mut scope = Scope::default();
        for file in candidates {
            let Some(syn) = self.syntax(&file)? else {
                continue;
            };
            let admitted = match &key {
                ScopeKey::Go {
                    package: Some(package),
                    ..
                } => syn.package.as_ref() == Some(package),
                ScopeKey::Go { package: None, .. } => {
                    !file.ends_with("_test.go")
                        && !syn.package.as_deref().unwrap_or("").ends_with("_test")
                }
                ScopeKey::Jvm(package) => syn.package.as_ref() == Some(package),
                ScopeKey::CSharp(namespace) | ScopeKey::Php(namespace) => {
                    syn.package.as_deref().unwrap_or("") == namespace
                }
            };
            if !admitted {
                continue;
            }
            for symbol in &syn.symbols {
                // Defined in several files (a C# partial class): the one named after it.
                let kept = scope
                    .symbols
                    .entry(symbol.qualified.clone())
                    .or_insert_with(|| file.clone());
                if named_after(&file, &symbol.qualified) && !named_after(kept, &symbol.qualified) {
                    *kept = file.clone();
                }
            }
            for name in &syn.top_level_names {
                (scope.names)
                    .entry(name.clone())
                    .or_insert_with(|| file.clone());
            }
        }
        let scope = Rc::new(scope);
        self.scopes.borrow_mut().insert(key, Rc::clone(&scope));
        Ok(scope)
    }

    /// The Java and Kotlin files that may declare `package`: those in the directories whose path
    /// ends with it. Without such a directory, Kotlin files in the directories ending with its
    /// last segments (Kotlin leaves a common root package out of its directories).
    fn jvm_package_files(&self, package: &str) -> Vec<String> {
        let path = package.replace('.', "/");
        let in_dirs = |dirs: Vec<String>, extensions: &[&str]| -> Vec<String> {
            dirs.iter()
                .flat_map(|dir| self.index.files_in(dir))
                .filter(|f| extensions.iter().any(|e| f.ends_with(e)))
                .collect()
        };
        let dirs = self.index.dirs_ending_with(&path);
        if !dirs.is_empty() {
            return in_dirs(dirs, &[".java", ".kt", ".kts"]);
        }
        let mut suffix = path.as_str();
        while let Some((_, shorter)) = suffix.split_once('/') {
            let dirs = self.index.dirs_ending_with(shorter);
            if !dirs.is_empty() {
                return in_dirs(dirs, &[".kt"]);
            }
            suffix = shorter;
        }
        Vec::new()
    }

    /// The C# or PHP files that may declare `namespace` (or, for C#, a namespace nested in
    /// another and named by its last segments): a scan of the language's files' text, without
    /// parsing them, made on first use. The parsed files have the last word.
    fn namespace_files(&self, lang: Lang, namespace: &str) -> Result<Vec<String>, StructureError> {
        let cached = self.namespaces.borrow().get(&lang).cloned();
        let index = match cached {
            Some(index) => index,
            None => {
                let index = Rc::new(self.scan_namespaces(lang)?);
                self.namespaces.borrow_mut().insert(lang, Rc::clone(&index));
                index
            }
        };
        let mut suffixes = vec![namespace];
        let mut rest = namespace;
        while let Some((_, shorter)) = rest.split_once('.') {
            suffixes.push(shorter);
            rest = shorter;
        }
        let mut files: Vec<String> = suffixes
            .into_iter()
            .flat_map(|ns| index.get(ns).into_iter().flatten().cloned())
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    fn scan_namespaces(&self, lang: Lang) -> Result<NamespaceFiles, StructureError> {
        let (extension, skipped): (&str, &[&str]) = match lang {
            Lang::CSharp => (".cs", &["bin", "obj"]),
            Lang::Php => (".php", &["vendor", "node_modules"]),
            _ => return Ok(HashMap::new()),
        };
        let files: Vec<&str> = self
            .index
            .files()
            .filter(|f| f.ends_with(extension))
            .filter(|f| !f.split('/').any(|s| skipped.contains(&s)))
            .collect();
        let mut index: HashMap<String, Vec<String>> = HashMap::new();
        for file in files {
            let Some(text) = self.read(file)? else {
                continue;
            };
            for namespace in declared_namespaces(&text) {
                index.entry(namespace).or_default().push(file.to_string());
            }
        }
        Ok(index)
    }

    /// The directory of the Go package imported as `import`, through the `go.mod` whose module
    /// path prefixes it (the longest).
    fn go_package_dir(&self, import: &str) -> Result<Option<String>, StructureError> {
        if self.go_modules.borrow().is_none() {
            let loaded = self.load_go_modules()?;
            *self.go_modules.borrow_mut() = Some(loaded);
        }
        let modules = self.go_modules.borrow();
        for (module, dir) in modules.iter().flatten() {
            let rest = if import == module {
                ""
            } else {
                match import
                    .strip_prefix(module.as_str())
                    .and_then(|r| r.strip_prefix('/'))
                {
                    Some(rest) => rest,
                    None => continue,
                }
            };
            let dir = join(dir, rest);
            if self.index.is_dir(&dir) {
                return Ok(Some(dir));
            }
        }
        Ok(None)
    }

    fn load_go_modules(&self) -> Result<Vec<(String, String)>, StructureError> {
        let manifests: Vec<&str> = self
            .index
            .files()
            .filter(|p| p.rsplit('/').next() == Some("go.mod"))
            .collect();
        let mut modules = Vec::new();
        for manifest in manifests {
            let Some(text) = self.read(manifest)? else {
                continue;
            };
            let module = text.lines().find_map(|line| {
                let rest = line.trim().strip_prefix("module")?;
                let rest = rest.split("//").next().unwrap_or(rest);
                let module = rest.trim().trim_matches('"');
                (rest.starts_with(char::is_whitespace) && !module.is_empty()).then_some(module)
            });
            if let Some(module) = module {
                let dir = parent_dir(manifest).unwrap_or("").to_string();
                modules.push((module.to_string(), dir));
            }
        }
        modules.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        Ok(modules)
    }
}

/// Whether the file's name (without its extension) is the symbol's outermost name.
fn named_after(path: &str, qualified: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    Some(stem) == qualified.split('.').next()
}

fn chain_of(head: &str, rest: &[String]) -> Vec<String> {
    std::iter::once(head.to_string())
        .chain(rest.iter().cloned())
        .collect()
}

/// For the languages whose imports name things fully qualified: the fewest segments of a
/// package or namespace in them, and its [`Scope`].
fn namespaced(lang: Lang) -> Option<(usize, ScopeOf)> {
    match lang {
        Lang::Java | Lang::Kotlin => Some((1, ScopeKey::Jvm)),
        Lang::CSharp => Some((0, ScopeKey::CSharp)),
        Lang::Php => Some((0, ScopeKey::Php)),
        Lang::Python | Lang::TypeScript | Lang::Tsx | Lang::Go => None,
    }
}

/// The namespaces C# or PHP text declares (`namespace A.B`, `namespace A\B;`), dotted, found
/// without parsing it: candidates, which may come from a comment; `""` when it declares none.
fn declared_namespaces(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, keyword) in text.match_indices("namespace") {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '\\' | '.')) {
            continue;
        }
        let after = &text[at + keyword.len()..];
        if !after.starts_with(char::is_whitespace) {
            continue;
        }
        let name: String = after
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\'))
            .collect();
        let name = name.trim_matches(['.', '\\']).replace('\\', ".");
        if !name.is_empty() && !found.contains(&name) {
            found.push(name);
        }
    }
    if found.is_empty() {
        found.push(String::new());
    }
    found
}

/// A Go file's own package: the files of its directory with its package clause.
fn go_own_package(path: &str, syn: &FileSyntax) -> ScopeKey {
    ScopeKey::Go {
        dir: parent_dir(path).unwrap_or("").to_string(),
        package: syn.package.clone(),
    }
}

/// Narrows `Symbol(qualified)` along `rest` while the file defines `qualified.member`
/// (e.g. `ShiftCalculator.compute`).
fn refine(path: &str, syn: &FileSyntax, mut qualified: String, rest: &[String]) -> Target {
    for member in rest {
        let deeper = format!("{qualified}.{member}");
        if !syn.has_symbol(&deeper) {
            break;
        }
        qualified = deeper;
    }
    Target::Symbol {
        path: path.to_string(),
        qualified,
    }
}

/// The directory of `path` (`""` for the root); `None` for the root itself.
pub(crate) fn parent_dir(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or(""))
}

fn join(dir: &str, rest: &str) -> String {
    match (dir.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_string(),
        (_, true) => dir.to_string(),
        _ => format!("{dir}/{rest}"),
    }
}

/// Resolves `.` and `..` segments; `None` when the path escapes the repository.
fn normalize(path: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s),
        }
    }
    Some(out.join("/"))
}

fn common_prefix_segments(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(x, y)| x == y)
        .count()
}
