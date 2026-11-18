//! ⌘⇧O's file search (story 199): every file at a followed PR's pinned head (or the main clone's
//! checked-out commit, story 201), ranked by how its path matches the query, the way an IDE's
//! "go to file" does.
//!
//! The last part of the query (after the last `/`) matches the file's name, as a symbol's name
//! is matched (the whole name, its start, a word in it, anywhere, then its letters in order from
//! word starts); each part before it must match one of the file's directories, in order
//! (`emp/handlers` → `modules/employment/application/event_handlers.py`). A query ending in `/`
//! lists the files of matching directories. A `:line` (or `:line:column`) at the end, as stack
//! traces and review comments write it, is kept for the viewer to scroll to. Noise files are
//! found, but after the others. The file list of a commit is kept in memory.

use std::sync::Arc;

use reviewer_git as git;
use serde::Serialize;

use super::{CodeAt, lock, match_score};
use crate::Core;
use crate::diff::git_error;
use crate::error::Result;
use crate::registry::RepositoryId;

/// Files a search returns at most.
pub const MAX_FILE_RESULTS: u32 = 500;
/// Heads whose file list is kept in memory.
const CACHED_FILE_LISTS: usize = 4;
/// Noise files (generated, lockfiles) come after the others that match as well.
const NOISE_PENALTY: i64 = 100;

/// A file whose path matches a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMatch {
    pub path: String,
    /// Which characters of `path` (by index) matched, for highlighting.
    pub matched: Vec<u32>,
    /// A noise file (the repository's noise rules).
    pub noise: bool,
}

/// What [`Core::search_files`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSearch {
    /// Best first.
    pub files: Vec<FileMatch>,
    /// How many files matched (more than `files` holds when the limit cut it).
    pub total: u32,
    /// Files at the commit.
    pub searched: u32,
    /// The commit searched.
    pub head: String,
    /// The line the query ends with (`views.py:120`), 1-based.
    pub line: Option<u32>,
}

impl Core {
    /// The files of the code `at` whose path matches `query` (see the module docs), best first,
    /// at most `limit` (up to [`MAX_FILE_RESULTS`]). An empty query finds nothing. Works
    /// offline.
    pub fn search_files(
        &self,
        repository_id: RepositoryId,
        at: CodeAt,
        query: &str,
        limit: u32,
    ) -> Result<FileSearch> {
        let head = self.code_head(repository_id, at)?;
        let paths = self.file_list(repository_id, &head)?;
        let query = PathQuery::new(query);
        let line = query.as_ref().and_then(|query| query.line);
        let noise = self.noise_rules(repository_id)?;
        let mut found: Vec<(i64, &str, Vec<u32>, bool)> = match &query {
            Some(query) => paths
                .iter()
                .filter_map(|path| {
                    let (mut score, matched) = query.rank(path)?;
                    let is_noise = noise.matching_pattern(path).is_some();
                    if is_noise {
                        score -= NOISE_PENALTY;
                    }
                    Some((score, path.as_str(), matched, is_noise))
                })
                .collect(),
            None => Vec::new(),
        };
        let total = found.len() as u32;
        found.sort_by(|(a_score, a, ..), (b_score, b, ..)| {
            b_score
                .cmp(a_score)
                .then_with(|| a.len().cmp(&b.len()))
                .then_with(|| a.cmp(b))
        });
        found.truncate(limit.clamp(1, MAX_FILE_RESULTS) as usize);
        Ok(FileSearch {
            files: found
                .into_iter()
                .map(|(_, path, matched, noise)| FileMatch {
                    path: path.to_owned(),
                    matched,
                    noise,
                })
                .collect(),
            total,
            searched: paths.len() as u32,
            head: head.to_string(),
            line,
        })
    }

    /// Every file at `head`, from memory or listed.
    fn file_list(&self, repository_id: RepositoryId, head: &git::Oid) -> Result<Arc<Vec<String>>> {
        let key = (repository_id, head.clone());
        {
            let mut lists = lock(&self.symbols.files);
            if let Some(at) = lists.iter().position(|(k, _)| *k == key)
                && let Some(entry) = lists.remove(at)
            {
                let paths = Arc::clone(&entry.1);
                lists.push_back(entry);
                return Ok(paths);
            }
        }
        let repo = self.open_git_repo(repository_id)?;
        let paths = Arc::new(repo.list_files(head).map_err(git_error)?);
        let mut lists = lock(&self.symbols.files);
        lists.retain(|(k, _)| *k != key);
        lists.push_back((key, Arc::clone(&paths)));
        while lists.len() > CACHED_FILE_LISTS {
            lists.pop_front();
        }
        Ok(paths)
    }
}

/// A file search query: the directory parts and the name part, lowercased, as characters.
struct PathQuery {
    directories: Vec<Vec<char>>,
    name: Vec<char>,
    /// The name as typed, for the bonus of an exact match.
    name_text: String,
    line: Option<u32>,
}

impl PathQuery {
    fn new(query: &str) -> Option<Self> {
        let mut text = query.trim().replace('\\', "/");
        // `path:line` or `path:line:column`.
        let mut numbers = Vec::new();
        while numbers.len() < 2
            && let Some((rest, last)) = text.rsplit_once(':')
            && !last.is_empty()
            && last.chars().all(|c| c.is_ascii_digit())
        {
            numbers.push(last.parse::<u32>().ok());
            text = rest.to_owned();
        }
        let line = numbers.last().copied().flatten().filter(|&line| line > 0);
        let text = text
            .trim_end_matches(':')
            .trim_start_matches("./")
            .trim_start_matches('/');
        let (directories, name) = match text.rsplit_once('/') {
            Some((directories, name)) => (directories, name),
            None => ("", text),
        };
        let directories: Vec<Vec<char>> = directories
            .split('/')
            .filter(|part| !part.is_empty())
            .map(|part| part.to_lowercase().chars().collect())
            .collect();
        if directories.is_empty() && name.is_empty() {
            return None;
        }
        Some(Self {
            directories,
            name: name.to_lowercase().chars().collect(),
            name_text: name.to_owned(),
            line,
        })
    }

    /// How well `path` matches (higher is better) and which of its characters matched; `None`
    /// when it doesn't.
    fn rank(&self, path: &str) -> Option<(i64, Vec<u32>)> {
        let (directory, name) = match path.rsplit_once('/') {
            Some((directory, name)) => (directory, name),
            None => ("", path),
        };
        let name_from = (path.chars().count() - name.chars().count()) as u32;
        let (mut score, mut matched) = if self.name.is_empty() {
            (0, Vec::new())
        } else {
            let (score, matched) = match_score(&self.name, name, &name.to_lowercase())?;
            (
                score,
                matched.into_iter().map(|at| at + name_from).collect(),
            )
        };
        if name == self.name_text {
            score += 50;
        }
        if !self.directories.is_empty() {
            // Each part matches a directory after the one the part before matched.
            let mut parts = directory.split('/').scan(0u32, |from, part| {
                let at = *from;
                *from += part.chars().count() as u32 + 1;
                Some((at, part))
            });
            for wanted in &self.directories {
                let (at, (part_score, part_matched)) = parts.find_map(|(at, part)| {
                    match_score(wanted, part, &part.to_lowercase()).map(|found| (at, found))
                })?;
                // The name decides; the directories only order files that match it as well.
                score += part_score / 10;
                matched.extend(part_matched.into_iter().map(|index| index + at));
            }
            matched.sort_unstable();
        }
        Some((score, matched))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(query: &str, path: &str) -> Option<(i64, Vec<u32>)> {
        PathQuery::new(query)?.rank(path)
    }

    #[test]
    fn the_name_decides_and_directories_narrow() {
        let exact = rank("views.py", "app/console/views.py").unwrap().0;
        let start = rank("views", "app/console/views.py").unwrap().0;
        let letters = rank("eh", "app/event_handlers.py").unwrap().0;
        assert!(exact > start && start > letters);
        // A directory alone doesn't match a file's name.
        assert_eq!(rank("console", "app/console/views.py"), None);
        // Directory parts match in order, each a directory of the path.
        let (_, matched) = rank("emp/handlers", "modules/employment/event_handlers.py").unwrap();
        assert_eq!(&matched[..3], &[8, 9, 10]);
        assert_eq!(
            rank("handlers/emp", "modules/employment/event_handlers.py"),
            None
        );
        assert!(rank("console/", "app/console/views.py").is_some());
        assert_eq!(rank("console/", "app/views.py"), None);
    }

    #[test]
    fn a_line_at_the_end_is_kept() {
        let line = |query: &str| PathQuery::new(query).and_then(|query| query.line);
        assert_eq!(line("views.py:120"), Some(120));
        assert_eq!(line("views.py:120:7"), Some(120));
        assert_eq!(line("views.py"), None);
        assert_eq!(line("views.py:"), None);
        let (_, matched) = rank("./app/views.py:12", "app/views.py").unwrap();
        assert_eq!(matched.len(), "views.py".len() + "app".len());
    }
}
