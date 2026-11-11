//! The top-to-bottom view's structure (spec: user stories 92–108; Implementation Decisions ›
//! Structure engine; ticket 21): a followed PR's revision grouped into layers, modules, files and
//! nodes by `reviewer-structure`, built offline from the revision's diff and git blobs, without
//! any LLM.
//!
//! - **Input.** Every changed file of the revision's diff (the normal one, shared with the diff
//!   viewer and review state through the diff cache) becomes an engine `ChangedFile`:
//!   - its change blocks, with their identities as ids ([`block_key`]) and their zero-context
//!     line ranges (git's convention: an empty side starts at the line before the change);
//!   - its old side read at the merge base and its new side at the head (text only);
//!   - the noise flag from the repository's noise rules, so a noise file is one whole-file node.
//!     Binary changes, pure renames and other content-less changes carry no line ranges and
//!     become whole-file nodes too.
//! - **The rest of the repository** is a `SourceProvider` over the head commit: its file list for
//!   preset detection and import resolution, and unchanged files for dependencies that pass
//!   through unchanged code. Nothing is checked out.
//! - **Output.** [`PrStructure`]: the engine's [`Structure`] as is (its serde shape, snake_case),
//!   plus where each node block id sits in the revision's diff ([`StructureBlock`]: file, block,
//!   display hunk), so the UI renders the actual lines and applies blocks by identity. Applied
//!   state is the same as in the tree view because it is keyed on the same identities.
//! - **Layer rules** are detected from the repository's paths (the built-in presets) until
//!   ticket 22 stores per-repository rules; [`Core::layer_rules`] is that seam, and the rules are
//!   already part of the cache key.
//! - **Cache.** Structures are cached per (repository, revision, noise fingerprint, layer rules,
//!   direction): a revision names fixed commits, so only the rules can change its structure.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use reviewer_git as git;
use reviewer_structure as engine;
use serde::Serialize;

pub use reviewer_structure::{Direction as ReadingDirection, Structure};

use crate::Core;
use crate::diff::{DiffCommits, git_error};
use crate::error::{CoreError, Result};
use crate::registry::RepositoryId;
use crate::review_state::BlockId;

/// The structure of a revision, as the top-to-bottom view renders it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStructure {
    /// The revision it was built for (the diff to render it with).
    pub commits: DiffCommits,
    /// Layers → modules → files → nodes, in reading order. Node block ids are [`block_key`]s.
    pub structure: Structure,
    /// Every node block id, and where that change block is in the revision's diff.
    pub blocks: BTreeMap<String, StructureBlock>,
}

/// Where a change block of the structure is in the revision's diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureBlock {
    /// The identity applied state is keyed on.
    pub id: BlockId,
    /// Index into [`crate::DiffView::files`] (git's diff order, the same with whitespace hidden).
    pub file: usize,
    /// Index into the file's [`crate::DiffFile::blocks`] (the same with whitespace hidden).
    pub block: usize,
    /// The normal diff's display hunk showing it; `None` for whole-file blocks (binary, pure
    /// rename, noise, other content-less changes). With whitespace hidden, hunks differ: find the
    /// block in [`crate::DiffHunk::blocks`] instead.
    pub hunk: Option<usize>,
}

/// The structure engine's id for a change block: its full identity, `path@hash#occurrence`.
pub fn block_key(id: &BlockId) -> String {
    format!("{}@{}#{}", id.path, id.hash, id.occurrence)
}

impl Core {
    /// The structure of a followed PR's pinned revision, read in `direction`. Works offline.
    pub fn pr_structure(
        &self,
        repository_id: RepositoryId,
        number: u64,
        direction: ReadingDirection,
    ) -> Result<PrStructure> {
        let revision = self.pinned_revision(repository_id, number)?;
        self.structure_at(repository_id, &revision, direction)
    }

    /// The structure of any revision whose commits are in the repository's clone.
    pub fn structure_at(
        &self,
        repository_id: RepositoryId,
        revision: &git::Revision,
        direction: ReadingDirection,
    ) -> Result<PrStructure> {
        let noise = self.noise_rules(repository_id)?;
        let layer_rules = self.layer_rules(repository_id)?;
        let key = StructureKey {
            repository: repository_id,
            revision: revision.clone(),
            noise: noise.fingerprint(),
            layer_rules: rules_fingerprint(layer_rules.as_ref()),
            direction,
        };
        if let Some(cached) = self.structures.get(&key) {
            return Ok((*cached).clone());
        }

        let diff = self.revision_diff(repository_id, revision)?;
        let repo = self.open_git_repo(repository_id)?;
        let (files, blocks) = changed_files(&repo, revision, &diff)?;
        let source = HeadSource {
            repo: &repo,
            commit: &revision.head,
        };
        let options = engine::StructureOptions {
            layer_rules,
            direction,
        };
        let structure = engine::build_structure(&files, &source, &options).map_err(|error| {
            CoreError::Structure {
                message: error.to_string(),
            }
        })?;
        let built = Arc::new(PrStructure {
            commits: revision.into(),
            structure,
            blocks,
        });
        self.structures.insert(key, Arc::clone(&built));
        Ok((*built).clone())
    }

    /// The repository's layer rules; `None` detects the built-in presets from its paths.
    /// Ticket 22 stores edited rules per repository and returns them here.
    fn layer_rules(&self, _repository_id: RepositoryId) -> Result<Option<engine::LayerRules>> {
        Ok(None)
    }
}

/// The engine's input for a revision's diff, and where each block id is in that diff.
fn changed_files(
    repo: &git::Repo,
    revision: &git::Revision,
    diff: &git::Diff,
) -> Result<(Vec<engine::ChangedFile>, BTreeMap<String, StructureBlock>)> {
    let mut files = Vec::with_capacity(diff.files.len());
    let mut located = BTreeMap::new();
    for (file_index, file) in diff.files.iter().enumerate() {
        // Noise files are whole-file nodes and binary files have no text: skip their blobs.
        let read = |commit: &git::Oid, path: Option<&str>| match path {
            Some(path) if !file.noise && !file.binary => read_text(repo, commit, path),
            _ => Ok(None),
        };
        let mut changed = engine::ChangedFile {
            path: file.path().to_owned(),
            old_source: read(&revision.merge_base, file.old_path.as_deref())?,
            new_source: read(&revision.head, file.new_path.as_deref())?,
            noise: file.noise,
            blocks: Vec::with_capacity(file.blocks.len()),
        };
        for (block_index, block) in file.blocks.iter().enumerate() {
            let key = block_key(&block.id);
            let (old, new) = match block.kind {
                git::BlockKind::Text => (
                    line_range(block.old_start, block.old_lines),
                    line_range(block.new_start, block.new_lines),
                ),
                _ => (engine::LineRange::EMPTY, engine::LineRange::EMPTY),
            };
            changed.blocks.push(engine::ChangeBlock {
                id: key.clone(),
                old,
                new,
            });
            located.insert(
                key,
                StructureBlock {
                    id: block.id.clone(),
                    file: file_index,
                    block: block_index,
                    hunk: block.hunk,
                },
            );
        }
        files.push(changed);
    }
    Ok((files, located))
}

/// A block side in the engine's convention. `reviewer-git` positions an empty side at the line
/// after the change; the engine (like a `@@` header) at the line before it.
fn line_range(start: u32, lines: u32) -> engine::LineRange {
    if lines == 0 {
        engine::LineRange::new(start.saturating_sub(1), 0)
    } else {
        engine::LineRange::new(start, lines)
    }
}

/// A file's text at a commit; `None` when it isn't there or isn't text.
fn read_text(repo: &git::Repo, commit: &git::Oid, path: &str) -> Result<Option<String>> {
    match repo.read_file(commit, path) {
        Ok(Some(bytes)) if !git::looks_binary(&bytes) => {
            Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
        }
        Ok(_) | Err(git::Error::NotAFile { .. }) => Ok(None),
        Err(error) => Err(git_error(error)),
    }
}

/// The repository at the revision's head, for the engine.
struct HeadSource<'a> {
    repo: &'a git::Repo,
    commit: &'a git::Oid,
}

impl engine::SourceProvider for HeadSource<'_> {
    fn list_paths(&self) -> std::result::Result<Vec<String>, engine::SourceError> {
        Ok(self.repo.list_files(self.commit)?)
    }

    fn read_file(&self, path: &str) -> std::result::Result<Option<String>, engine::SourceError> {
        match self.repo.read_file(self.commit, path) {
            Ok(Some(bytes)) if !git::looks_binary(&bytes) => {
                Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
            }
            Ok(_) | Err(git::Error::NotAFile { .. } | git::Error::Invalid { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn rules_fingerprint(rules: Option<&engine::LayerRules>) -> String {
    match rules {
        None => "detected".into(),
        Some(rules) => serde_json::to_string(rules).unwrap_or_default(),
    }
}

/// How many structures [`StructureCache`] keeps: the PRs open in tabs, in both directions.
const CACHED_STRUCTURES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
struct StructureKey {
    repository: RepositoryId,
    revision: git::Revision,
    noise: String,
    layer_rules: String,
    direction: ReadingDirection,
}

/// Recently built structures, most recently used last.
#[derive(Default)]
pub(crate) struct StructureCache {
    entries: Mutex<VecDeque<(StructureKey, Arc<PrStructure>)>>,
}

impl StructureCache {
    fn get(&self, key: &StructureKey) -> Option<Arc<PrStructure>> {
        let mut entries = self.lock();
        let index = entries.iter().position(|(k, _)| k == key)?;
        let entry = entries.remove(index)?;
        let structure = Arc::clone(&entry.1);
        entries.push_back(entry);
        Some(structure)
    }

    fn insert(&self, key: StructureKey, structure: Arc<PrStructure>) {
        let mut entries = self.lock();
        entries.retain(|(k, _)| *k != key);
        entries.push_back((key, structure));
        while entries.len() > CACHED_STRUCTURES {
            entries.pop_front();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<(StructureKey, Arc<PrStructure>)>> {
        // Entries are only ever whole, so a poisoned lock is safe to keep using.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_sides_move_to_the_line_before_the_change() {
        assert_eq!(line_range(5, 2), engine::LineRange::new(5, 2));
        assert_eq!(line_range(5, 0), engine::LineRange::new(4, 0));
        assert_eq!(line_range(1, 0), engine::LineRange::new(0, 0));
        assert_eq!(line_range(0, 0), engine::LineRange::new(0, 0));
    }
}
