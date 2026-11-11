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

/// Resolves references across files, parsing unchanged files on demand.
pub(crate) struct Resolver<'a, S: SourceProvider + ?Sized> {
    index: &'a PathIndex,
    source: &'a S,
    cache: RefCell<HashMap<String, Option<Rc<FileSyntax>>>>,
    /// Workspace packages (name, directory), longest name first; loaded on first use.
    packages: RefCell<Option<Vec<(String, String)>>>,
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
        }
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
            let (Some(class), Some((member, rest))) = (self_class, rest.split_first()) else {
                return Ok(None);
            };
            let qualified = format!("{class}.{member}");
            return Ok(syn
                .has_symbol(&qualified)
                .then(|| refine(path, syn, qualified, rest)));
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
