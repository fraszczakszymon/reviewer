#![allow(dead_code)]

use reviewer_anchor::{
    Anchor, DiffSide, FileTexts, Reanchored, RevisionRef, RevisionView, Selection, texts_needed,
};
use reviewer_git::{Diff, FileDiff, Git, LineKind, NoiseRules, Oid, Repo, Revision};
use reviewer_testkit::{Fixture, numbered_lines, write};

pub const PATH: &str = "app/service.py";

/// The PR's change: line 20 of the base file becomes these three lines
/// (RIGHT 20–22).
pub const FETCH: [&str; 3] = [
    "def fetch(conn):",
    "    retry(conn)",
    "    return conn.read()",
];

/// `"line N"` for `1..=n`, with some lines replaced by several.
pub fn text(n: u32, replace: &[(u32, &[&str])]) -> String {
    let mut out = String::new();
    for i in 1..=n {
        match replace.iter().find(|(at, _)| *at == i) {
            Some((_, lines)) => lines.iter().for_each(|l| {
                out.push_str(l);
                out.push('\n');
            }),
            None => out.push_str(&format!("line {i}\n")),
        }
    }
    out
}

/// The base file: 40 numbered lines.
pub fn base_file() -> String {
    numbered_lines("line", 1..=40)
}

/// The PR's version of the file.
pub fn pr_file() -> String {
    text(40, &[(20, &FETCH)])
}

pub struct Session {
    pub fx: Fixture,
    pub repo: Repo,
    pub pr: u64,
}

/// A repository whose `main` holds [`base_file`] and a PR that applies
/// [`FETCH`].
pub fn session() -> Session {
    session_with(base_file(), pr_file())
}

pub fn session_with(base: String, pr: String) -> Session {
    let fx = Fixture::with_initial_files(vec![write(PATH, base)]);
    fx.create_branch("feature", "main");
    fx.commit("feature", "fetch", vec![write(PATH, pr)]);
    let pr = fx.open_pr("feature", "main");
    let repo = Repo::open(Git::new().with_envs(fx.git_env()), fx.clone_dir()).expect("open clone");
    Session { fx, repo, pr }
}

/// One revision as core would hold it.
pub struct Snapshot {
    pub revision: RevisionRef,
    pub git: Revision,
    pub diff: Diff,
    pub texts: FileTexts,
}

impl Snapshot {
    pub fn view(&self) -> RevisionView<'_> {
        RevisionView::new(self.revision.clone(), &self.diff.files, &self.texts)
    }

    pub fn file(&self, path: &str) -> &FileDiff {
        self.diff.file(path).expect("file in diff")
    }

    pub fn capture(&self, path: &str, selection: Selection) -> Anchor {
        Anchor::capture(&self.view(), path, selection).expect("capture")
    }

    pub fn right(&self, line: u32) -> Anchor {
        self.capture(PATH, Selection::line(DiffSide::Right, line))
    }

    pub fn head(&self) -> String {
        self.git.head.to_string()
    }
}

impl Session {
    /// Fetch the PR, diff it, and load the texts of every file in the diff
    /// plus whatever re-anchoring `anchors` needs.
    pub fn snapshot(&self, id: &str, anchors: &[&Anchor]) -> Snapshot {
        let mut snap = self.snapshot_without_texts(id);
        let mut requests = texts_needed(&snap.diff.files, anchors.iter().copied());
        for f in &snap.diff.files {
            if let Some(path) = &f.old_path {
                requests.push(reviewer_anchor::TextRequest {
                    side: DiffSide::Left,
                    path: path.clone(),
                });
            }
            if let Some(path) = &f.new_path {
                requests.push(reviewer_anchor::TextRequest {
                    side: DiffSide::Right,
                    path: path.clone(),
                });
            }
        }
        for request in requests {
            let commit = match request.side {
                DiffSide::Left => &snap.git.merge_base,
                DiffSide::Right => &snap.git.head,
            };
            if let Some(bytes) = self.read(commit, &request.path) {
                snap.texts.insert_bytes(request.side, request.path, &bytes);
            }
        }
        snap
    }

    /// Only the diff: lines outside display hunks are unknown.
    pub fn snapshot_without_texts(&self, id: &str) -> Snapshot {
        let git = self
            .repo
            .fetch_pr("origin", self.pr, &self.fx.pr(self.pr).base_branch)
            .expect("fetch PR");
        let diff = self
            .repo
            .diff_revision(&git, &NoiseRules::default())
            .expect("diff revision");
        Snapshot {
            revision: RevisionRef::new(id, git.head.to_string()),
            git,
            diff,
            texts: FileTexts::new(),
        }
    }

    pub fn read(&self, commit: &Oid, path: &str) -> Option<Vec<u8>> {
        self.repo.read_file(commit, path).expect("read blob")
    }

    /// The base gains `n` lines at the top of the file and the PR is rebased.
    pub fn rebase_onto_header(&self, n: u32) {
        let header = numbered_lines("header", 1..=n);
        let current = String::from_utf8(self.read_origin("main", PATH).expect("base file exists"))
            .expect("utf-8");
        self.fx
            .commit("main", "header", vec![write(PATH, header + &current)]);
        self.fx.rebase_pr(self.pr);
    }

    /// A text file on an origin branch (the test files all end in a newline,
    /// which the fixture's git output trims).
    pub fn read_origin(&self, branch: &str, path: &str) -> Option<Vec<u8>> {
        let out = self
            .fx
            .try_git(
                self.fx.origin(),
                &["show", &format!("refs/heads/{branch}:{path}")],
            )
            .ok()?;
        Some((out + "\n").into_bytes())
    }
}

pub fn carried(outcome: &Reanchored) -> &Anchor {
    match outcome {
        Reanchored::Carried(anchor) => anchor,
        other => panic!("expected carried, got {other:#?}"),
    }
}

pub fn probable(outcome: &Reanchored) -> &reviewer_anchor::Suggestion {
    match outcome {
        Reanchored::Probable(s) => s,
        other => panic!("expected probable, got {other:#?}"),
    }
}

pub fn lines_of(anchor: &Anchor) -> (DiffSide, u32, u32) {
    let l = anchor.lines().expect("line anchor");
    (l.side, l.start, l.end)
}

/// GitHub's `diffHunk` for a comment on `line` of `side`: the display hunk
/// holding it, up to and including that line.
pub fn github_diff_hunk(file: &FileDiff, side: DiffSide, line: u32) -> String {
    let number = |l: &reviewer_git::DiffLine| match side {
        DiffSide::Left => l.old_line,
        DiffSide::Right => l.new_line,
    };
    let hunk = file
        .hunks
        .iter()
        .find(|h| h.lines.iter().any(|l| number(l) == Some(line)))
        .expect("line inside a hunk");
    let mut out = hunk.header();
    for l in &hunk.lines {
        let marker = match l.kind {
            LineKind::Context => ' ',
            LineKind::Removed => '-',
            LineKind::Added => '+',
        };
        out.push('\n');
        out.push(marker);
        out.push_str(&l.text);
        if number(l) == Some(line) {
            break;
        }
    }
    out
}
