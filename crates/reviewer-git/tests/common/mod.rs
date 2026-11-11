#![allow(dead_code)]

use std::collections::BTreeSet;

use reviewer_git::{BlockId, Diff, FileDiff, Git, LineKind, NoiseRules, Oid, Repo, Revision};
use reviewer_testkit::Fixture;

/// A spawner isolated like the fixture (its user config, no system config).
pub fn git(fx: &Fixture) -> Git {
    Git::new().with_envs(fx.git_env())
}

/// The user's clone, as the app opens it.
pub fn open(fx: &Fixture) -> Repo {
    Repo::open(git(fx), fx.clone_dir()).expect("open clone")
}

pub fn oid(hex: &str) -> Oid {
    Oid::new(hex).expect("valid oid")
}

/// Fetch a PR from `origin` with its current base branch.
pub fn follow(fx: &Fixture, repo: &Repo, pr: u64) -> Revision {
    repo.fetch_pr("origin", pr, &fx.pr(pr).base_branch)
        .expect("fetch PR")
}

/// Three-dot diff of a revision with default noise rules.
pub fn diff(repo: &Repo, revision: &Revision) -> Diff {
    repo.diff_revision(revision, &NoiseRules::default())
        .expect("diff revision")
}

pub fn ids(diff: &Diff) -> BTreeSet<BlockId> {
    diff.blocks().map(|b| b.id.clone()).collect()
}

/// The normalized texts of the blocks of the file keyed on `path`.
pub fn texts(diff: &Diff, path: &str) -> Vec<String> {
    file(diff, path)
        .blocks
        .iter()
        .map(|b| b.normalized.clone())
        .collect()
}

pub fn file<'a>(diff: &'a Diff, path: &str) -> &'a FileDiff {
    diff.file(path)
        .unwrap_or_else(|| panic!("no file {path} in diff; files: {:?}", paths(diff)))
}

pub fn paths(diff: &Diff) -> Vec<String> {
    diff.files.iter().map(|f| f.path().to_owned()).collect()
}

/// Every removed/added line belongs to a block listed by its hunk, and every
/// text block is shown in exactly the hunk it points at.
pub fn assert_blocks_cover_hunks(diff: &Diff) {
    for file in &diff.files {
        for (h, hunk) in file.hunks.iter().enumerate() {
            for line in &hunk.lines {
                match (line.kind, line.block) {
                    (LineKind::Context, None) => {}
                    (LineKind::Context, Some(_)) => {
                        panic!("{}: context line in a block", file.path())
                    }
                    (_, Some(b)) => assert!(
                        hunk.blocks.contains(&b),
                        "{}: hunk {h} does not list block {b}",
                        file.path()
                    ),
                    (_, None) => panic!(
                        "{}: changed line {:?} without a block",
                        file.path(),
                        line.text
                    ),
                }
            }
        }
        for (b, block) in file.blocks.iter().enumerate() {
            if let Some(h) = block.hunk {
                assert!(
                    file.hunks[h].blocks.contains(&b),
                    "{}: block {b} not in hunk {h}",
                    file.path()
                );
            }
        }
        assert!(
            !file.blocks.is_empty(),
            "{}: a file always has a block",
            file.path()
        );
    }
}
