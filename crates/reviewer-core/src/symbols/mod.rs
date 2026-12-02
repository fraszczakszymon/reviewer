//! The symbol index and ⌘O's search (story 197).
//!
//! **Where.** A followed PR's pinned head, the commit checked out in the repository's main
//! clone, to read the code without following a PR (story 201), or one commit of a PR, from its
//! commit view: see [`CodeAt`].
//!
//! **Index.** Every source file at that commit in a language
//! `reviewer_structure::definitions` knows (Python, TypeScript, JavaScript, Go, Java, Kotlin, C#
//! and PHP through the flow's parsers; Rust, C, C++, Swift, Ruby, Scala, Dart, Elixir, Lua, shell
//! and Terraform through their grammar's tags query), minus noise files and files over
//! [`MAX_FILE_BYTES`], is read for its definitions: classes, functions, methods, React components
//! and hooks, module-level variables and constants, class fields, interfaces, types, enums and
//! modules. What is found is stored by blob (`symbol_blobs`,
//! `symbol_definitions`), so a file is parsed once whatever revision or PR shows it: the first
//! index of a repository reads every file (in parallel), a new revision only the files it
//! changed. A commit's index is kept in memory for searching ([`SymbolIndexCache`]). It reads the
//! clone only, so it works offline.
//!
//! **Search.** [`Core::search_symbols`] ranks definitions by how their name matches the query:
//! the whole name, its start, a word in it (`snake_case` and `camelCase` words), anywhere in it,
//! then its letters in order starting at a word (`kdr` → `KYCDocumentRequirement`); a query with
//! a dot matches the dotted name (`Shift.len`). Classes and other types come before functions,
//! functions before methods and fields, and tests last. [`Core::search_text`] is `git grep` over
//! the whole tree at the commit, for what isn't a definition; [`Core::symbol_file`] reads a
//! file there, for the viewer. [`Core::search_files`] (⌘⇧O) ranks the commit's files by path.

mod files;
mod store;

pub use files::{FileMatch, FileSearch, MAX_FILE_RESULTS};

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use reviewer_git as git;
use reviewer_structure::{self as engine, DEFINITIONS_VERSION, Definition, DefinitionKind};
use serde::Serialize;

use crate::Core;
use crate::diff::git_error;
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;

/// Larger files (generated code, bundles) aren't indexed.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Symbols a search returns at most.
pub const MAX_SYMBOL_RESULTS: u32 = 500;
/// A text search needs a query at least this long (in characters).
pub const MIN_TEXT_QUERY: usize = 3;
/// Lines a text search returns at most, and per file.
pub const MAX_TEXT_RESULTS: usize = 300;
const MAX_TEXT_RESULTS_PER_FILE: usize = 20;
/// Heads whose index is kept in memory.
const CACHED_INDEXES: usize = 4;

/// Where ⌘O and ⌘⇧O read a repository's code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeAt {
    /// A followed PR's pinned head.
    PullRequest(u64),
    /// The commit checked out in the main clone (story 201): the code, with no PR followed. Read
    /// when asked, so checking out another branch there is seen at the next search.
    MainClone,
    /// One commit, as a PR's commit view shows it: the code as that commit left it.
    Commit(git::Oid),
}

impl CodeAt {
    /// A PR's number, or `None` for the main clone (how the app's commands name it).
    pub fn from_number(number: Option<u64>) -> Self {
        number.map_or(Self::MainClone, Self::PullRequest)
    }

    /// How the app's commands name it: a commit when one is given, else as
    /// [`CodeAt::from_number`]. Fails on a commit that isn't a full object id.
    pub fn from_args(number: Option<u64>, commit: Option<&str>) -> Result<Self> {
        match commit {
            Some(commit) => Ok(Self::Commit(crate::diff::parse_oid(commit)?)),
            None => Ok(Self::from_number(number)),
        }
    }
}

/// What [`Core::index_symbols`] indexed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolIndexStatus {
    /// The commit indexed (the PR's pinned head, or the main clone's checked-out commit).
    pub head: String,
    /// Source files indexed.
    pub files: u32,
    pub symbols: u32,
    /// Files read this time; the others' definitions were stored already.
    pub parsed: u32,
}

/// A definition that matches a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolMatch {
    pub name: String,
    /// The dotted name within its file (`Shift.length`).
    pub qualified: String,
    pub kind: DefinitionKind,
    pub path: String,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    /// Which characters of `name` (by index) matched, for highlighting.
    pub matched: Vec<u32>,
}

/// What [`Core::search_symbols`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolSearch {
    /// Best first.
    pub symbols: Vec<SymbolMatch>,
    /// How many definitions matched (more than `symbols` holds when the limit cut it).
    pub total: u32,
    pub index: SymbolIndexStatus,
}

/// A line that holds the text searched for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextMatch {
    pub path: String,
    /// 1-based.
    pub line: u32,
    pub text: String,
}

/// What [`Core::search_text`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextSearch {
    /// By path, then line.
    pub matches: Vec<TextMatch>,
    /// More lines match than were returned.
    pub truncated: bool,
    /// Matching ignored case (the query has no capital letter).
    pub ignore_case: bool,
}

/// A file at the commit searched, for the symbol viewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolFile {
    pub path: String,
    pub head: String,
    /// Without their newlines; empty for a binary file.
    pub lines: Vec<String>,
    pub binary: bool,
}

impl Core {
    /// Indexes the definitions of the code `at` (see the module docs), reading only the files
    /// not read before. Works offline.
    pub fn index_symbols(
        &self,
        repository_id: RepositoryId,
        at: CodeAt,
    ) -> Result<SymbolIndexStatus> {
        let head = self.code_head(repository_id, at)?;
        Ok(self.symbol_index(repository_id, &head)?.1)
    }

    /// The definitions of the code `at` whose name matches `query`, best first, at most `limit`
    /// (up to [`MAX_SYMBOL_RESULTS`]). Indexes the commit first if needed. An empty query finds
    /// nothing. Works offline.
    pub fn search_symbols(
        &self,
        repository_id: RepositoryId,
        at: CodeAt,
        query: &str,
        limit: u32,
    ) -> Result<SymbolSearch> {
        let head = self.code_head(repository_id, at)?;
        let (index, status) = self.symbol_index(repository_id, &head)?;
        let query = Query::new(query);
        let mut found: Vec<(i64, &Indexed, Vec<u32>)> = match &query {
            Some(query) => index
                .symbols
                .iter()
                .filter_map(|symbol| {
                    let (score, matched) = query.rank(symbol)?;
                    Some((score, symbol, matched))
                })
                .collect(),
            None => Vec::new(),
        };
        let total = found.len() as u32;
        found.sort_by(|(a_score, a, _), (b_score, b, _)| {
            b_score
                .cmp(a_score)
                .then_with(|| a.definition.name.len().cmp(&b.definition.name.len()))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.definition.start_line.cmp(&b.definition.start_line))
        });
        found.truncate(limit.clamp(1, MAX_SYMBOL_RESULTS) as usize);
        Ok(SymbolSearch {
            symbols: found
                .into_iter()
                .map(|(_, symbol, matched)| SymbolMatch {
                    name: symbol.definition.name.clone(),
                    qualified: symbol.definition.qualified.clone(),
                    kind: symbol.definition.kind,
                    path: symbol.path.to_string(),
                    start_line: symbol.definition.start_line,
                    end_line: symbol.definition.end_line,
                    matched,
                })
                .collect(),
            total,
            index: SymbolIndexStatus {
                parsed: 0,
                ..status
            },
        })
    }

    /// The lines of every file of the code `at` that hold `query` (a plain substring, ignoring
    /// case unless it has a capital letter), noise files left out, at most
    /// [`MAX_TEXT_RESULTS`]. A query shorter than [`MIN_TEXT_QUERY`] finds nothing. Works
    /// offline.
    pub fn search_text(
        &self,
        repository_id: RepositoryId,
        at: CodeAt,
        query: &str,
    ) -> Result<TextSearch> {
        let query = query.trim();
        let ignore_case = !query.chars().any(char::is_uppercase);
        if query.chars().count() < MIN_TEXT_QUERY {
            return Ok(TextSearch {
                ignore_case,
                ..TextSearch::default()
            });
        }
        let head = self.code_head(repository_id, at)?;
        let noise = self.noise_rules(repository_id)?;
        let repo = self.open_git_repo(repository_id)?;
        let found = repo
            .grep_tree(
                &head,
                query,
                &git::TreeGrepOptions {
                    ignore_case,
                    max_lines_per_file: MAX_TEXT_RESULTS_PER_FILE,
                    // Noise files' lines are left out below.
                    max_lines: MAX_TEXT_RESULTS * 2,
                },
            )
            .map_err(git_error)?;
        let mut matches: Vec<TextMatch> = found
            .lines
            .into_iter()
            .filter(|line| noise.matching_pattern(&line.path).is_none())
            .map(|line| TextMatch {
                path: line.path,
                line: line.number,
                text: line.text,
            })
            .collect();
        let truncated = found.truncated || matches.len() > MAX_TEXT_RESULTS;
        matches.truncate(MAX_TEXT_RESULTS);
        Ok(TextSearch {
            matches,
            truncated,
            ignore_case,
        })
    }

    /// A file of the code `at`, for the symbol viewer. Works offline.
    pub fn symbol_file(
        &self,
        repository_id: RepositoryId,
        at: CodeAt,
        path: &str,
    ) -> Result<SymbolFile> {
        let head = self.code_head(repository_id, at)?;
        let repo = self.open_git_repo(repository_id)?;
        let missing = || CoreError::FileNotInRevision {
            path: path.to_owned(),
        };
        let bytes = match repo.read_file(&head, path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) | Err(git::Error::NotAFile { .. } | git::Error::Invalid { .. }) => {
                return Err(missing());
            }
            Err(error) => return Err(git_error(error)),
        };
        let binary = git::looks_binary(&bytes);
        Ok(SymbolFile {
            path: path.to_owned(),
            head: head.to_string(),
            lines: if binary {
                Vec::new()
            } else {
                git::split_lines(&bytes)
            },
            binary,
        })
    }

    /// The commit `at` names: the PR's pinned head, or what the main clone has checked out now.
    pub(crate) fn code_head(&self, repository_id: RepositoryId, at: CodeAt) -> Result<git::Oid> {
        match at {
            CodeAt::PullRequest(number) => Ok(self.pinned_revision(repository_id, number)?.head),
            CodeAt::Commit(commit) => {
                let repo = self.open_git_repo(repository_id)?;
                if !repo.has_commit(&commit).map_err(git_error)? {
                    return Err(crate::diff::missing_commit(commit.as_str()));
                }
                Ok(commit)
            }
            CodeAt::MainClone => self
                .open_git_repo(repository_id)?
                .resolve_commit("HEAD")
                .map_err(git_error)?
                .ok_or_else(|| CoreError::GitStore {
                    message: "The main clone has no commit checked out yet.".to_owned(),
                }),
        }
    }

    /// The index of `head`, from memory or built (reading only the blobs not read before), and
    /// what it holds.
    fn symbol_index(
        &self,
        repository_id: RepositoryId,
        head: &git::Oid,
    ) -> Result<(Arc<SymbolIndex>, SymbolIndexStatus)> {
        let noise = self.noise_rules(repository_id)?;
        let key = IndexKey {
            repository: repository_id,
            head: head.clone(),
            noise: noise.fingerprint(),
        };
        if let Some(index) = self.symbols.get(&key) {
            let status = index.status(0);
            return Ok((index, status));
        }
        // One build at a time: a second caller waits, then finds it in memory.
        let _building = lock(&self.symbols.building);
        if let Some(index) = self.symbols.get(&key) {
            let status = index.status(0);
            return Ok((index, status));
        }

        let repo = self.open_git_repo(repository_id)?;
        let files: Vec<git::TreeBlob> = repo
            .list_blobs(head)
            .map_err(git_error)?
            .into_iter()
            .filter(|blob| {
                engine::indexes_definitions(&blob.path)
                    && blob.size <= MAX_FILE_BYTES
                    && noise.matching_pattern(&blob.path).is_none()
            })
            .collect();
        let known = self
            .store
            .with(|conn| store::known(conn, repository_id, DEFINITIONS_VERSION))?;
        let mut queued = HashSet::new();
        let missing: Vec<&git::TreeBlob> = files
            .iter()
            .filter(|blob| !known.contains(blob.oid.as_str()) && queued.insert(&blob.oid))
            .collect();
        let parsed = parse_blobs(&repo, &missing);
        let used: HashSet<&str> = files.iter().map(|blob| blob.oid.as_str()).collect();
        self.store
            .with(|conn| store::save(conn, repository_id, DEFINITIONS_VERSION, &parsed, &used))?;
        let by_blob = self
            .store
            .with(|conn| store::definitions(conn, repository_id, &used))?;

        let tests = engine::TestMatcher::new(&self.test_globs(repository_id)?).ok();
        let mut symbols = Vec::new();
        for blob in &files {
            let path: Arc<str> = Arc::from(blob.path.as_str());
            let test = tests
                .as_ref()
                .is_some_and(|tests| tests.is_test(&blob.path));
            for definition in by_blob.get(blob.oid.as_str()).into_iter().flatten() {
                symbols.push(Indexed {
                    lower: definition.name.to_lowercase(),
                    qualified_lower: definition.qualified.to_lowercase(),
                    definition: definition.clone(),
                    path: Arc::clone(&path),
                    test,
                });
            }
        }
        let index = Arc::new(SymbolIndex {
            head: head.to_string(),
            files: files.len() as u32,
            symbols,
        });
        self.symbols.insert(key, Arc::clone(&index));
        let status = index.status(parsed.len() as u32);
        Ok((index, status))
    }
}

/// Reads and parses `blobs`, in parallel; a blob that can't be read is left out (and read again
/// next time).
fn parse_blobs(repo: &git::Repo, blobs: &[&git::TreeBlob]) -> Vec<(String, Vec<Definition>)> {
    if blobs.is_empty() {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 8);
    let per_worker = blobs.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = blobs
            .chunks(per_worker)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .filter_map(|blob| {
                            let bytes = repo.read_blob(&blob.oid).ok()?;
                            let definitions = if git::looks_binary(&bytes) {
                                Vec::new()
                            } else {
                                let text = String::from_utf8_lossy(&bytes);
                                engine::definitions(&blob.path, &text).unwrap_or_default()
                            };
                            Some((blob.oid.to_string(), definitions))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    })
}

/// A definition of an indexed head.
struct Indexed {
    definition: Definition,
    path: Arc<str>,
    lower: String,
    qualified_lower: String,
    /// In a test file (the repository's test globs).
    test: bool,
}

pub(crate) struct SymbolIndex {
    head: String,
    files: u32,
    symbols: Vec<Indexed>,
}

impl SymbolIndex {
    fn status(&self, parsed: u32) -> SymbolIndexStatus {
        SymbolIndexStatus {
            head: self.head.clone(),
            files: self.files,
            symbols: self.symbols.len() as u32,
            parsed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexKey {
    repository: RepositoryId,
    head: git::Oid,
    noise: String,
}

/// Recently used indexes, most recently used last (and, for the file search, recently used
/// heads' file lists).
#[derive(Default)]
pub(crate) struct SymbolIndexCache {
    entries: Mutex<VecDeque<(IndexKey, Arc<SymbolIndex>)>>,
    building: Mutex<()>,
    files: Mutex<VecDeque<FileList>>,
}

type FileList = ((RepositoryId, git::Oid), Arc<Vec<String>>);

impl SymbolIndexCache {
    fn get(&self, key: &IndexKey) -> Option<Arc<SymbolIndex>> {
        let mut entries = lock(&self.entries);
        let at = entries.iter().position(|(k, _)| k == key)?;
        let entry = entries.remove(at)?;
        let index = Arc::clone(&entry.1);
        entries.push_back(entry);
        Some(index)
    }

    fn insert(&self, key: IndexKey, index: Arc<SymbolIndex>) {
        let mut entries = lock(&self.entries);
        entries.retain(|(k, _)| *k != key);
        entries.push_back((key, index));
        while entries.len() > CACHED_INDEXES {
            entries.pop_front();
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // What a lock guards is only ever whole, so a poisoned one is safe to keep using.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A search query, lowercased, as characters.
struct Query {
    text: String,
    lower: Vec<char>,
    dotted: bool,
}

impl Query {
    fn new(query: &str) -> Option<Self> {
        let text = query.trim();
        if text.is_empty() {
            return None;
        }
        Some(Self {
            text: text.to_owned(),
            lower: text.to_lowercase().chars().collect(),
            dotted: text.contains('.'),
        })
    }

    /// How well `symbol` matches (higher is better) and which characters of its name matched;
    /// `None` when it doesn't.
    fn rank(&self, symbol: &Indexed) -> Option<(i64, Vec<u32>)> {
        let definition = &symbol.definition;
        let (target, lower) = if self.dotted {
            (&definition.qualified, &symbol.qualified_lower)
        } else {
            (&definition.name, &symbol.lower)
        };
        let (mut score, mut matched) = match_score(&self.lower, target, lower)?;
        if self.dotted {
            // Highlight within the name, the last part of the dotted name.
            let offset = (target.chars().count() - definition.name.chars().count()) as u32;
            matched = matched
                .into_iter()
                .filter_map(|at| at.checked_sub(offset))
                .collect();
        }
        if *target == self.text {
            score += 50;
        }
        score += match definition.kind {
            DefinitionKind::Class => 40,
            DefinitionKind::Interface | DefinitionKind::Type | DefinitionKind::Enum => 35,
            DefinitionKind::Function | DefinitionKind::Component | DefinitionKind::Hook => 30,
            DefinitionKind::Method => 20,
            DefinitionKind::Namespace | DefinitionKind::Variable => 10,
            DefinitionKind::Field => 0,
        };
        if symbol.test {
            score -= 60;
        }
        Some((score, matched))
    }
}

/// How `query` (lowercased characters) matches `target` (`lower` is it lowercased), and which
/// characters matched: the whole of it, its start, a word in it, anywhere in it, then its
/// letters in order from the start of a word.
fn match_score(query: &[char], target: &str, lower: &str) -> Option<(i64, Vec<u32>)> {
    let original: Vec<char> = target.chars().collect();
    let chars: Vec<char> = lower.chars().collect();
    // Lowercasing changed the length (rare letters): compare as is, without word boundaries.
    let boundaries = original.len() == chars.len();
    let n = query.len();
    let range = |from: usize| (from as u32..(from + n) as u32).collect::<Vec<u32>>();
    if chars.len() < n {
        return None;
    }
    if chars == query {
        return Some((1000, range(0)));
    }
    if chars.starts_with(query) {
        return Some((800 - (chars.len() - n).min(100) as i64, range(0)));
    }
    let is_word = |at: usize| boundaries && is_boundary(&original, at);
    let found: Vec<usize> = (1..=chars.len() - n)
        .filter(|&at| chars[at..at + n] == *query)
        .collect();
    if let Some(&at) = found.iter().find(|&&at| is_word(at)) {
        return Some((650 - at.min(50) as i64, range(at)));
    }
    if let Some(&at) = found.first() {
        return Some((500 - at.min(50) as i64, range(at)));
    }
    // Letters in order: the first at the start of a word, each next at the next word that
    // starts with it, else at the next place it occurs.
    if n < 2 || !boundaries {
        return None;
    }
    let mut matched = Vec::with_capacity(n);
    let mut at = 0;
    for (index, &wanted) in query.iter().enumerate() {
        let next_word = (at..chars.len()).find(|&i| chars[i] == wanted && is_word(i));
        let next = if index == 0 {
            next_word
        } else {
            next_word.or_else(|| (at..chars.len()).find(|&i| chars[i] == wanted))
        };
        let next = next?;
        matched.push(next);
        at = next + 1;
    }
    let words = matched.iter().filter(|&&i| is_word(i)).count() as i64;
    let span = (matched[n - 1] - matched[0]) as i64;
    let score = 300 + 20 * words - span.min(100);
    Some((score, matched.into_iter().map(|i| i as u32).collect()))
}

/// Whether a word starts at `at`: the first character, after `_`, `-`, `.`, `$` or a digit, or
/// a capital after a lowercase letter (`camelCase`), or the last capital of a run followed by a
/// lowercase letter (`HTTPServer` → `Server`).
fn is_boundary(chars: &[char], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let (prev, current) = (chars[at - 1], chars[at]);
    if matches!(prev, '_' | '-' | '.' | '$') || (prev.is_ascii_digit() && !current.is_ascii_digit())
    {
        return current.is_alphanumeric();
    }
    if current.is_uppercase() && prev.is_lowercase() {
        return true;
    }
    current.is_uppercase()
        && prev.is_uppercase()
        && chars.get(at + 1).is_some_and(|next| next.is_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(query: &str, name: &str) -> Option<i64> {
        let query: Vec<char> = query.to_lowercase().chars().collect();
        match_score(&query, name, &name.to_lowercase()).map(|(score, _)| score)
    }

    #[test]
    fn whole_names_beat_starts_beat_words_beat_anywhere_beat_letters() {
        let exact = rank("shift", "Shift").unwrap();
        let start = rank("shift", "ShiftPlanner").unwrap();
        let word = rank("shift", "night_shift_plan").unwrap();
        let anywhere = rank("hift", "Shift").unwrap();
        let letters = rank("snp", "shift_night_plan").unwrap();
        assert!(exact > start && start > word && word > anywhere && anywhere > letters);
        assert_eq!(rank("xyz", "Shift"), None);
        // Letters in order must start at a word.
        assert_eq!(rank("hp", "shift_plan"), None);
    }

    #[test]
    fn letters_in_order_follow_camel_case_and_acronyms() {
        let (_, matched) = match_score(
            &"kdr".chars().collect::<Vec<_>>(),
            "KYCDocumentRequirement",
            "kycdocumentrequirement",
        )
        .unwrap();
        assert_eq!(matched, [0, 3, 11]);
        let chars: Vec<char> = "HTTPServer".chars().collect();
        assert!(is_boundary(&chars, 4), "Server starts a word");
        assert!(!is_boundary(&chars, 2));
    }
}
