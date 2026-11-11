//! Placing threads with the anchor engine: the pinned revision, plus the recorded revisions the
//! threads were written on (so their anchors are captured exactly, with block identity), each with
//! the file texts placing reads.

use std::sync::Arc;

use reviewer_anchor::{
    Anchor, DiffSide, FileTexts, RevisionRef, RevisionView, TextRequest, ThreadLocation,
    ThreadPlacement, place_threads, texts_needed,
};
use reviewer_git as git;

use crate::Core;
use crate::diff::{DiffCommits, git_error};
use crate::error::Result;
use crate::follow::RevisionInfo;
use crate::registry::RepositoryId;

/// Whether a thread was written on (or GitHub currently positions it on) the commit `head`.
pub(super) fn written_on(location: &ThreadLocation, head: &str) -> bool {
    [&location.commit, &location.original_commit]
        .into_iter()
        .flatten()
        .any(|commit| commit.eq_ignore_ascii_case(head))
}

/// One revision loaded for placing: its diff and the file texts read so far. Re-anchoring drafts
/// (`crate::drafts`) loads the pinned revision the same way.
pub(crate) struct Loaded {
    revision: RevisionRef,
    commits: git::Revision,
    pub(crate) diff: Arc<git::Diff>,
    texts: FileTexts,
}

impl Loaded {
    pub(crate) fn view(&self) -> RevisionView<'_> {
        RevisionView::new(self.revision.clone(), &self.diff.files, &self.texts)
    }

    /// Reads the requested texts that aren't loaded yet: LEFT at the merge-base, RIGHT at the
    /// head. A file that doesn't exist there is left out.
    pub(crate) fn read(
        &mut self,
        repo: &git::Repo,
        requests: impl IntoIterator<Item = TextRequest>,
    ) -> Result<()> {
        for request in requests {
            if self.texts.get(request.side, &request.path).is_some() {
                continue;
            }
            let commit = match request.side {
                DiffSide::Left => &self.commits.merge_base,
                DiffSide::Right => &self.commits.head,
            };
            if let Some(bytes) = repo.read_file(commit, &request.path).map_err(git_error)? {
                self.texts.insert_bytes(request.side, request.path, &bytes);
            }
        }
        Ok(())
    }
}

/// The texts capturing `threads` on the revision whose diff is `files` reads, for the threads
/// written on its head.
fn capture_texts(
    threads: &[(String, &ThreadLocation)],
    head: &str,
    files: &[git::FileDiff],
) -> Vec<TextRequest> {
    threads
        .iter()
        .filter(|(_, location)| written_on(location, head))
        .flat_map(|(_, location)| location.texts_needed(files))
        .collect()
}

impl Core {
    /// Places `threads` on `pinned`. `revisions` are the PR's recorded revisions: those a thread
    /// was written on are loaded too, so its anchor is captured exactly there. A revision whose
    /// commits are gone from the clone is skipped (its threads fall back to their diff hunks);
    /// the pinned revision itself must be readable.
    pub(super) fn place_threads_on(
        &self,
        repository_id: RepositoryId,
        pinned: &RevisionInfo,
        revisions: &[RevisionInfo],
        threads: &[(String, &ThreadLocation)],
    ) -> Result<Vec<(String, ThreadPlacement)>> {
        let repo = self.open_git_repo(repository_id)?;
        let mut target = self.load_revision(repository_id, pinned)?;

        let mut others = Vec::new();
        for info in revisions {
            if info.number == pinned.number
                || !threads
                    .iter()
                    .any(|(_, location)| written_on(location, &info.head_oid))
            {
                continue;
            }
            let Ok(mut loaded) = self.load_revision(repository_id, info) else {
                continue;
            };
            let requests = capture_texts(threads, &info.head_oid, &loaded.diff.files);
            if loaded.read(&repo, requests).is_ok() {
                others.push(loaded);
            }
        }

        let requests = capture_texts(threads, &pinned.head_oid, &target.diff.files);
        target.read(&repo, requests)?;
        // Re-anchoring onto the pinned revision reads the files the threads' anchors point at.
        let sources: Vec<Anchor> = {
            let mut views = vec![target.view()];
            views.extend(others.iter().map(Loaded::view));
            threads
                .iter()
                .filter_map(|(_, location)| location.source_anchor(&views))
                .collect()
        };
        let requests = texts_needed(&target.diff.files, &sources);
        target.read(&repo, requests)?;

        let other_views: Vec<RevisionView<'_>> = others.iter().map(Loaded::view).collect();
        Ok(place_threads(
            threads.iter().map(|(id, location)| (id.clone(), *location)),
            &target.view(),
            &other_views,
        ))
    }

    /// A recorded revision's diff, with no texts read yet; its [`RevisionRef`] id is the
    /// revision's number.
    pub(crate) fn load_revision(
        &self,
        repository_id: RepositoryId,
        info: &RevisionInfo,
    ) -> Result<Loaded> {
        let commits = DiffCommits {
            head: info.head_oid.clone(),
            base: info.base_oid.clone(),
            merge_base: info.merge_base_oid.clone(),
        }
        .to_revision()?;
        let diff = self.revision_diff(repository_id, &commits)?;
        Ok(Loaded {
            revision: RevisionRef::new(info.number.to_string(), &info.head_oid),
            commits,
            diff,
            texts: FileTexts::new(),
        })
    }
}
