//! Helpers for review sessions that span PRs and revisions: name change blocks by their file and
//! text (as the reviewer reads them), apply them, and bring new revisions in through a sync.

use std::collections::BTreeSet;

use reviewer_core::{BlockId, Core, DiffLineKind, DiffView, RepositoryId, ReviewState, SyncStatus};

/// A block as the reviewer reads it: its file and its removed (`-`) and added (`+`) lines.
pub type Text = (String, String);

pub fn text(path: &str, lines: &str) -> Text {
    (path.to_owned(), lines.to_owned())
}

/// The diff of a followed PR's pinned revision.
pub fn view(core: &Core, id: RepositoryId, pr: u64) -> DiffView {
    let revision = core.pinned_revision(id, pr).unwrap();
    core.diff_revision(id, &revision).unwrap()
}

/// Every block of a view with its text, rebuilt from the lines that show it (whole-file blocks
/// have none and read as `<kind>`).
pub fn blocks(view: &DiffView) -> Vec<(BlockId, Text)> {
    let mut out = Vec::new();
    for file in &view.files {
        for (index, block) in file.blocks.iter().enumerate() {
            let mut lines = String::new();
            for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
                if line.block != Some(index) {
                    continue;
                }
                lines.push(if line.kind == DiffLineKind::Removed {
                    '-'
                } else {
                    '+'
                });
                lines.push_str(&line.text);
                lines.push('\n');
            }
            if lines.is_empty() {
                lines = format!("<{:?}>", block.kind);
            }
            out.push((block.id.clone(), (file.path.clone(), lines)));
        }
    }
    out
}

/// The texts of every block of a view.
pub fn texts(view: &DiffView) -> BTreeSet<Text> {
    blocks(view).into_iter().map(|(_, text)| text).collect()
}

/// The identity of the block reading `text` (panics with the blocks there are otherwise).
pub fn id(view: &DiffView, text: &Text) -> BlockId {
    blocks(view)
        .into_iter()
        .find(|(_, candidate)| candidate == text)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no block {text:?} in {:#?}", texts(view)))
}

pub fn ids(view: &DiffView, texts: &[&Text]) -> Vec<BlockId> {
    texts.iter().map(|text| id(view, text)).collect()
}

/// Every block of a view.
pub fn all(view: &DiffView) -> Vec<BlockId> {
    blocks(view).into_iter().map(|(id, _)| id).collect()
}

/// The texts of the applied blocks of a review state, matched against `view` (the same
/// revision).
pub fn applied(view: &DiffView, state: &ReviewState) -> BTreeSet<Text> {
    let all = blocks(view);
    state
        .applied
        .iter()
        .map(|block| {
            all.iter()
                .find(|(id, _)| *id == block.id)
                .map(|(_, text)| text.clone())
                .expect("applied blocks belong to the revision")
        })
        .collect()
}

/// The texts of the reopened blocks of a review state.
pub fn reopened(view: &DiffView, state: &ReviewState) -> BTreeSet<Text> {
    let all = blocks(view);
    state
        .reopened
        .iter()
        .map(|block| {
            all.iter()
                .find(|(id, _)| *id == block.id)
                .map(|(_, text)| text.clone())
                .expect("reopened blocks belong to the revision")
        })
        .collect()
}

pub fn set(texts: &[&Text]) -> BTreeSet<Text> {
    texts.iter().map(|text| (*text).clone()).collect()
}

/// Syncs and checks that PR `pr` recorded a new revision; returns its number.
pub fn sync_new_revision(core: &Core, pr: u64) -> u32 {
    // On the fake GitHub's day, so merged PRs aren't a day old yet (and stay followed).
    let report = core
        .sync_followed_pull_requests_at(super::fake_github_day())
        .expect("sync");
    assert_eq!(report.status, SyncStatus::Online, "{report:?}");
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    report
        .updated
        .iter()
        .find(|synced| synced.number == pr)
        .and_then(|synced| synced.new_revision)
        .unwrap_or_else(|| panic!("no new revision of #{pr}: {report:?}"))
}
