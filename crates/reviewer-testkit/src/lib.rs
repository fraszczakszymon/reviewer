//! reviewer-testkit — script-built fixture repositories for tests.
//!
//! A [`Fixture`] owns a temporary directory holding:
//!
//! - a bare **origin** that behaves like GitHub: branches under `refs/heads/*`
//!   and one `refs/pull/<N>/head` per pull request, kept in sync whenever the
//!   PR's head branch moves (fork PRs only exist under `refs/pull/<N>/head`);
//! - a user **clone** of that origin (remote `origin`), plus any extra
//!   worktrees a test adds.
//!
//! Scripts commit file maps, open PRs and stacks, rebase, retarget,
//! force-push, squash-merge and merge PRs into their base branch, all with the
//! real `git` CLI. Every commit uses fixed identities and a deterministic clock,
//! so the same script always produces the same object ids, and every `git` run
//! is isolated from the developer's own configuration (`GIT_CONFIG_GLOBAL`,
//! `GIT_CONFIG_NOSYSTEM`, a private `HOME`).
//!
//! Code under test gets its own environment from [`Fixture::git_env`]: a
//! separate global config file that tests may make hostile with
//! [`Fixture::set_user_config`] without affecting the fixture's own git runs.
//!
//! This crate is test support: every method panics with a descriptive message
//! when git fails, so tests stay short.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// Seconds since the epoch of the first fixture commit (2023-11-14).
const EPOCH: i64 = 1_700_000_000;
const AUTHOR_NAME: &str = "Fixture Author";
const AUTHOR_EMAIL: &str = "author@fixture.invalid";
const USER_NAME: &str = "Fixture Reviewer";
const USER_EMAIL: &str = "reviewer@fixture.invalid";

/// One edit applied by [`Fixture::commit`] and friends, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Create or overwrite a file (mode `100644`, `100755` or `120000`).
    Write {
        path: String,
        content: Vec<u8>,
        mode: &'static str,
    },
    /// Remove a file.
    Delete { path: String },
    /// Move a file, keeping its content and mode. Follow it with a
    /// [`write`] of the new path for a rename with edits.
    Rename { from: String, to: String },
}

/// Write a regular file.
pub fn write(path: &str, content: impl AsRef<[u8]>) -> Change {
    Change::Write {
        path: path.to_owned(),
        content: content.as_ref().to_vec(),
        mode: "100644",
    }
}

/// Write an executable file.
pub fn write_executable(path: &str, content: impl AsRef<[u8]>) -> Change {
    Change::Write {
        path: path.to_owned(),
        content: content.as_ref().to_vec(),
        mode: "100755",
    }
}

/// Write a symbolic link pointing at `target`.
pub fn symlink(path: &str, target: &str) -> Change {
    Change::Write {
        path: path.to_owned(),
        content: target.as_bytes().to_vec(),
        mode: "120000",
    }
}

/// Delete a file.
pub fn delete(path: &str) -> Change {
    Change::Delete {
        path: path.to_owned(),
    }
}

/// Rename a file without changing its content.
pub fn rename(from: &str, to: &str) -> Change {
    Change::Rename {
        from: from.to_owned(),
        to: to.to_owned(),
    }
}

/// A file map: one [`write`] per `(path, content)`.
pub fn files(map: &[(&str, &str)]) -> Vec<Change> {
    map.iter()
        .map(|(path, content)| write(path, content))
        .collect()
}

/// `"<prefix> <n>\n"` for every `n` in `range`: handy for files with many
/// distinct lines.
pub fn numbered_lines(prefix: &str, range: RangeInclusive<u32>) -> String {
    let mut out = String::new();
    for n in range {
        let _ = writeln!(out, "{prefix} {n}");
    }
    out
}

/// Deterministic bytes that git classifies as binary (they contain NULs).
pub fn binary_content(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            if i % 7 == 0 {
                0
            } else {
                seed.wrapping_add(i as u8)
            }
        })
        .collect()
}

/// State of a fixture pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

/// A pull request served by the fixture origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    /// The origin branch the PR is opened from; `None` for a fork PR, whose
    /// commits only exist under `refs/pull/<N>/head`.
    pub head_branch: Option<String>,
    pub base_branch: String,
    pub state: PrState,
}

/// Everything about a worktree that a read-only operation must leave alone:
/// HEAD, the index, the working tree files and the user's refs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSnapshot {
    /// Raw content of the worktree's `HEAD` file.
    pub head: String,
    pub head_mtime: Option<SystemTime>,
    /// Object id of the raw index file content (empty when there is no index).
    pub index_digest: String,
    pub index_mtime: Option<SystemTime>,
    /// Every file below the worktree except `.git`, with its bytes.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Local branches, remote-tracking refs, tags and the stash.
    pub refs: String,
}

/// A temporary origin + clone pair driven by test scripts. See the crate docs.
pub struct Fixture {
    root: PathBuf,
    origin: PathBuf,
    clone: PathBuf,
    home: PathBuf,
    kit_config: PathBuf,
    user_config: PathBuf,
    clock: Cell<i64>,
    scratch: Cell<u32>,
    next_pr: Cell<u64>,
    prs: RefCell<BTreeMap<u64, PullRequest>>,
    _tmp: tempfile::TempDir,
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Fixture {
    /// An origin whose `main` holds one commit with a `README.md`, and a clone
    /// of it with `main` checked out.
    pub fn new() -> Self {
        Self::with_initial_files(vec![write("README.md", "# Fixture\n")])
    }

    /// Like [`Fixture::new`], with the given files in the initial commit.
    pub fn with_initial_files(changes: Vec<Change>) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("reviewer-fixture-")
            .tempdir()
            .expect("create fixture temp dir");
        // Canonical, so paths compare equal to what git prints (macOS /private/var).
        let root = tmp.path().canonicalize().expect("canonicalize fixture dir");
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".config/git")).expect("create fixture home");
        std::fs::create_dir_all(root.join("scratch")).expect("create scratch dir");
        let kit_config = root.join("kit.gitconfig");
        let user_config = root.join("user.gitconfig");
        std::fs::write(&kit_config, kit_gitconfig()).expect("write fixture git config");
        std::fs::write(&user_config, user_gitconfig()).expect("write user git config");

        let fixture = Fixture {
            origin: root.join("origin.git"),
            clone: root.join("clone"),
            root,
            home,
            kit_config,
            user_config,
            clock: Cell::new(0),
            scratch: Cell::new(0),
            next_pr: Cell::new(1),
            prs: RefCell::new(BTreeMap::new()),
            _tmp: tmp,
        };
        let origin = fixture.origin.to_string_lossy().into_owned();
        fixture.git(
            &fixture.root,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                &origin,
            ],
        );
        let initial = fixture.make_commit(None, "Initial commit", &changes);
        fixture.update_ref("refs/heads/main", &initial);
        let clone = fixture.clone.to_string_lossy().into_owned();
        fixture.git(&fixture.root, &["clone", "--quiet", &origin, &clone]);
        fixture
    }

    // ----- locations and environments ------------------------------------

    /// The fixture's temporary directory (canonicalized).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The bare origin repository.
    pub fn origin(&self) -> &Path {
        &self.origin
    }

    /// The user's clone (main worktree).
    pub fn clone_dir(&self) -> &Path {
        &self.clone
    }

    /// A fresh, not yet existing path inside the fixture directory.
    pub fn scratch_path(&self, name: &str) -> PathBuf {
        self.root.join("scratch").join(name)
    }

    /// Environment variables for code under test that spawns `git`: an
    /// isolated `HOME`, the user global config file (see
    /// [`Fixture::set_user_config`]) and no system config.
    pub fn git_env(&self) -> Vec<(String, String)> {
        vec![
            ("HOME".into(), self.home.to_string_lossy().into_owned()),
            (
                "XDG_CONFIG_HOME".into(),
                self.home.join(".config").to_string_lossy().into_owned(),
            ),
            (
                "GIT_CONFIG_GLOBAL".into(),
                self.user_config.to_string_lossy().into_owned(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ]
    }

    /// Set a key in the global config seen by code under test (and by
    /// [`Fixture::user_git`]), e.g. to make it hostile.
    pub fn set_user_config(&self, key: &str, value: &str) {
        let file = self.user_config.to_string_lossy().into_owned();
        self.git(&self.root, &["config", "--file", &file, key, value]);
    }

    /// Write the user's global attributes file (`$XDG_CONFIG_HOME/git/attributes`).
    pub fn write_user_attributes(&self, contents: &str) {
        std::fs::write(self.home.join(".config/git/attributes"), contents)
            .expect("write user attributes");
    }

    // ----- running git -----------------------------------------------------

    /// Run git in `dir` with the fixture's own isolated environment and return
    /// its stdout without the trailing newline. Panics on failure.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        self.try_git(dir, args).unwrap_or_else(|err| {
            panic!(
                "git {} (in {}) failed: {err}",
                args.join(" "),
                dir.display()
            )
        })
    }

    /// Like [`Fixture::git`], returning stderr on failure instead of panicking.
    pub fn try_git(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        let mut cmd = self.kit_command(dir);
        cmd.args(args);
        run(cmd, None).map(|out| trim_newline(&out))
    }

    /// Run git as the user would in their terminal (the user global config,
    /// default dates), e.g. `git branch` or `git fetch --prune`.
    pub fn user_git(&self, dir: &Path, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).env_clear();
        inherit_path(&mut cmd);
        for (key, value) in self.git_env() {
            cmd.env(key, value);
        }
        cmd.args(args);
        run(cmd, None)
            .map(|out| trim_newline(&out))
            .unwrap_or_else(|err| {
                panic!(
                    "git {} (in {}) failed: {err}",
                    args.join(" "),
                    dir.display()
                )
            })
    }

    /// Run git in the origin.
    pub fn origin_git(&self, args: &[&str]) -> String {
        self.git(&self.origin, args)
    }

    /// Run git in the user's clone.
    pub fn clone_git(&self, args: &[&str]) -> String {
        self.git(&self.clone, args)
    }

    /// Resolve a revision in the origin to a full object id.
    pub fn rev_parse(&self, rev: &str) -> String {
        self.origin_git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{object}}"),
        ])
    }

    /// Resolve a revision in the clone to a full object id.
    pub fn clone_rev_parse(&self, rev: &str) -> String {
        self.clone_git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{object}}"),
        ])
    }

    // ----- branches on origin ----------------------------------------------

    /// The commit an origin branch points at.
    pub fn branch_tip(&self, branch: &str) -> String {
        self.rev_parse(&format!("refs/heads/{branch}"))
    }

    /// Create an origin branch at `from` (any revision) and return its tip.
    pub fn create_branch(&self, name: &str, from: &str) -> String {
        let oid = self.rev_parse(from);
        self.set_branch(name, &oid);
        oid
    }

    /// Commit `changes` on top of an origin branch (as a push would) and
    /// return the new commit. Open PRs from that branch follow it.
    pub fn commit(&self, branch: &str, message: &str, changes: Vec<Change>) -> String {
        let parent = self.branch_tip(branch);
        let commit = self.make_commit(Some(&parent), message, &changes);
        self.set_branch(branch, &commit);
        commit
    }

    /// Point an origin branch at `commit` (a force-push). Open PRs from that
    /// branch follow it.
    pub fn set_branch(&self, branch: &str, commit: &str) {
        self.update_ref(&format!("refs/heads/{branch}"), commit);
        let prs: Vec<u64> = self
            .prs
            .borrow()
            .values()
            .filter(|pr| pr.state == PrState::Open && pr.head_branch.as_deref() == Some(branch))
            .map(|pr| pr.number)
            .collect();
        for number in prs {
            self.update_ref(&format!("refs/pull/{number}/head"), commit);
        }
    }

    /// Delete an origin branch.
    pub fn delete_branch(&self, branch: &str) {
        self.origin_git(&["update-ref", "-d", &format!("refs/heads/{branch}")]);
    }

    /// `git rebase <onto> <branch>`: replay the branch's commits that are not
    /// reachable from `onto`, then force-push the branch. Returns the new tip.
    pub fn rebase_branch(&self, branch: &str, onto: &str) -> String {
        self.rebase_branch_onto(branch, onto, onto)
    }

    /// `git rebase --onto <onto> <upstream> <branch>`, then force-push the
    /// branch. Returns the new tip.
    pub fn rebase_branch_onto(&self, branch: &str, onto: &str, upstream: &str) -> String {
        let tip = self.replay(&self.branch_tip(branch), onto, upstream);
        self.set_branch(branch, &tip);
        tip
    }

    // ----- pull requests ---------------------------------------------------

    /// Open a PR from an origin branch into `base_branch`. Returns its number.
    pub fn open_pr(&self, head_branch: &str, base_branch: &str) -> u64 {
        let head = self.branch_tip(head_branch);
        self.branch_tip(base_branch);
        let number = self.allocate_pr();
        self.update_ref(&format!("refs/pull/{number}/head"), &head);
        self.prs.borrow_mut().insert(
            number,
            PullRequest {
                number,
                head_branch: Some(head_branch.to_owned()),
                base_branch: base_branch.to_owned(),
                state: PrState::Open,
            },
        );
        number
    }

    /// Open a PR from a fork: one commit on top of `base_branch` that exists
    /// only under `refs/pull/<N>/head` on origin. Returns its number.
    pub fn open_fork_pr(&self, base_branch: &str, message: &str, changes: Vec<Change>) -> u64 {
        let parent = self.branch_tip(base_branch);
        let head = self.make_commit(Some(&parent), message, &changes);
        let number = self.allocate_pr();
        self.update_ref(&format!("refs/pull/{number}/head"), &head);
        self.prs.borrow_mut().insert(
            number,
            PullRequest {
                number,
                head_branch: None,
                base_branch: base_branch.to_owned(),
                state: PrState::Open,
            },
        );
        number
    }

    /// Build a stack on top of `base_branch`: each `(branch, changes)` layer is
    /// one commit on a new branch created from the layer below, opened as a PR
    /// whose base is the layer below. Returns the PR numbers, bottom first.
    pub fn stack(&self, base_branch: &str, layers: Vec<(&str, Vec<Change>)>) -> Vec<u64> {
        let mut base = base_branch.to_owned();
        let mut numbers = Vec::new();
        for (branch, changes) in layers {
            self.create_branch(branch, &format!("refs/heads/{base}"));
            self.commit(branch, branch, changes);
            numbers.push(self.open_pr(branch, &base));
            base = branch.to_owned();
        }
        numbers
    }

    /// The PR's current metadata.
    pub fn pr(&self, number: u64) -> PullRequest {
        self.prs
            .borrow()
            .get(&number)
            .cloned()
            .unwrap_or_else(|| panic!("fixture has no PR #{number}"))
    }

    /// The commit at `refs/pull/<N>/head` on origin.
    pub fn pr_head(&self, number: u64) -> String {
        self.rev_parse(&format!("refs/pull/{number}/head"))
    }

    /// The tip of the PR's base branch on origin.
    pub fn pr_base_tip(&self, number: u64) -> String {
        self.branch_tip(&self.pr(number).base_branch)
    }

    /// Push a new commit to the PR (its branch, or its fork head).
    pub fn push_to_pr(&self, number: u64, message: &str, changes: Vec<Change>) -> String {
        let parent = self.pr_head(number);
        let commit = self.make_commit(Some(&parent), message, &changes);
        self.force_push_pr(number, &commit);
        commit
    }

    /// Rewrite the PR's tip commit with extra `changes` (amend + force-push).
    pub fn amend_pr(&self, number: u64, changes: Vec<Change>) -> String {
        let head = self.pr_head(number);
        let parent = self.rev_parse(&format!("{head}^"));
        let message = self.origin_git(&["log", "-1", "--format=%B", &head]);
        let mut all = self.diff_as_changes(&parent, &head);
        all.extend(changes);
        let commit = self.make_commit(Some(&parent), &message, &all);
        self.force_push_pr(number, &commit);
        commit
    }

    /// Point the PR's head (branch, or fork head) at any commit.
    pub fn force_push_pr(&self, number: u64, commit: &str) {
        match self.pr(number).head_branch {
            Some(branch) => self.set_branch(&branch, commit),
            None => self.update_ref(&format!("refs/pull/{number}/head"), commit),
        }
    }

    /// Rebase the PR onto the current tip of its base branch (`git rebase
    /// <base>`) and force-push it. Returns the new head.
    pub fn rebase_pr(&self, number: u64) -> String {
        let base = format!("refs/heads/{}", self.pr(number).base_branch);
        self.rebase_pr_onto(number, &base, &base)
    }

    /// `git rebase --onto <onto> <upstream>` of the PR head, then force-push.
    /// Use the old head of a squash-merged lower PR as `upstream` to drop its
    /// commits. Returns the new head.
    pub fn rebase_pr_onto(&self, number: u64, onto: &str, upstream: &str) -> String {
        let tip = self.replay(&self.pr_head(number), onto, upstream);
        self.force_push_pr(number, &tip);
        tip
    }

    /// Change the PR's base branch (no new commits).
    pub fn retarget_pr(&self, number: u64, base_branch: &str) {
        self.branch_tip(base_branch);
        self.with_pr(number, |pr| pr.base_branch = base_branch.to_owned());
    }

    /// Squash-merge the PR into its base branch: one new commit with the PR's
    /// combined changes. Returns the squash commit.
    pub fn squash_merge_pr(&self, number: u64) -> String {
        let pr = self.pr(number);
        let base = self.branch_tip(&pr.base_branch);
        let head = self.pr_head(number);
        let tree = self.merge_trees(None, &base, &head);
        let commit = self.commit_tree(&tree, &[&base], &format!("PR {number} (#{number})"));
        self.set_branch(&pr.base_branch, &commit);
        self.with_pr(number, |pr| pr.state = PrState::Merged);
        commit
    }

    /// Merge the PR into its base branch with a merge commit (for a stacked PR,
    /// that is its parent PR's branch). Returns the merge commit.
    pub fn merge_pr(&self, number: u64) -> String {
        let pr = self.pr(number);
        let base = self.branch_tip(&pr.base_branch);
        let head = self.pr_head(number);
        let tree = self.merge_trees(None, &base, &head);
        let commit = self.commit_tree(
            &tree,
            &[&base, &head],
            &format!("Merge pull request #{number}"),
        );
        self.set_branch(&pr.base_branch, &commit);
        self.with_pr(number, |pr| pr.state = PrState::Merged);
        commit
    }

    /// Close the PR without merging.
    pub fn close_pr(&self, number: u64) {
        self.with_pr(number, |pr| pr.state = PrState::Closed);
    }

    // ----- the user's clone ------------------------------------------------

    /// `git fetch origin` in the clone, as the user would.
    pub fn user_fetch(&self) {
        self.clone_git(&["fetch", "--quiet", "origin"]);
    }

    /// Add a detached worktree of the clone at `rev` (fetching first), in a
    /// sibling folder named `name`. Returns its path.
    pub fn add_worktree(&self, name: &str, rev: &str) -> PathBuf {
        self.user_fetch();
        let path = self.root.join(name);
        let path_str = path.to_string_lossy().into_owned();
        self.clone_git(&["worktree", "add", "--quiet", "--detach", &path_str, rev]);
        path
    }

    /// Add a worktree of the clone with a new local branch starting at `start`.
    pub fn add_worktree_branch(&self, name: &str, branch: &str, start: &str) -> PathBuf {
        self.user_fetch();
        let path = self.root.join(name);
        let path_str = path.to_string_lossy().into_owned();
        self.clone_git(&["worktree", "add", "--quiet", "-b", branch, &path_str, start]);
        path
    }

    /// Capture HEAD, index, working tree files and user refs of a worktree.
    pub fn snapshot(&self, worktree: &Path) -> WorktreeSnapshot {
        let head_path = PathBuf::from(self.git(
            worktree,
            &["rev-parse", "--path-format=absolute", "--git-path", "HEAD"],
        ));
        let index_path = PathBuf::from(self.git(
            worktree,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        ));
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let index_digest = match std::fs::read(&index_path) {
            Ok(bytes) => {
                let mut cmd = self.kit_command(&self.root);
                cmd.args(["hash-object", "--stdin"]);
                trim_newline(&run(cmd, Some(&bytes)).expect("hash index"))
            }
            Err(_) => String::new(),
        };
        let mut files = BTreeMap::new();
        collect_files(worktree, worktree, &mut files);
        WorktreeSnapshot {
            head: std::fs::read_to_string(&head_path).expect("read HEAD"),
            head_mtime: mtime(&head_path),
            index_digest,
            index_mtime: mtime(&index_path),
            files,
            refs: self.git(
                worktree,
                &[
                    "for-each-ref",
                    "--format=%(objectname) %(refname)",
                    "refs/heads",
                    "refs/remotes",
                    "refs/tags",
                    "refs/stash",
                ],
            ),
        }
    }

    // ----- internals -------------------------------------------------------

    fn kit_command(&self, dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).env_clear();
        inherit_path(&mut cmd);
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_GLOBAL", &self.kit_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", AUTHOR_NAME)
            .env("GIT_AUTHOR_EMAIL", AUTHOR_EMAIL)
            .env("GIT_COMMITTER_NAME", AUTHOR_NAME)
            .env("GIT_COMMITTER_EMAIL", AUTHOR_EMAIL);
        let date = format!("{} +0000", EPOCH + self.clock.get() * 60);
        cmd.env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date);
        cmd
    }

    fn origin_command(&self) -> Command {
        self.kit_command(&self.origin)
    }

    fn allocate_pr(&self) -> u64 {
        let number = self.next_pr.get();
        self.next_pr.set(number + 1);
        number
    }

    fn with_pr(&self, number: u64, f: impl FnOnce(&mut PullRequest)) {
        let mut prs = self.prs.borrow_mut();
        let pr = prs
            .get_mut(&number)
            .unwrap_or_else(|| panic!("fixture has no PR #{number}"));
        f(pr);
    }

    fn update_ref(&self, name: &str, oid: &str) {
        self.origin_git(&["update-ref", name, oid]);
    }

    fn tick(&self) {
        self.clock.set(self.clock.get() + 1);
    }

    /// Build a commit on `parent` with `changes` applied, without touching any
    /// ref. Uses a scratch index so it works in the bare origin.
    fn make_commit(&self, parent: Option<&str>, message: &str, changes: &[Change]) -> String {
        let mut entries: BTreeMap<String, (String, String)> = BTreeMap::new();
        if let Some(parent) = parent {
            let listing = self.origin_git(&["ls-tree", "-r", "-z", "--full-tree", parent]);
            for record in listing.split('\0').filter(|r| !r.is_empty()) {
                let (meta, path) = record.split_once('\t').expect("ls-tree record");
                let mut fields = meta.split(' ');
                let mode = fields.next().expect("mode").to_owned();
                let _kind = fields.next();
                let oid = fields.next().expect("oid").to_owned();
                entries.insert(path.to_owned(), (mode, oid));
            }
        }
        for change in changes {
            match change {
                Change::Write {
                    path,
                    content,
                    mode,
                } => {
                    let mut cmd = self.origin_command();
                    cmd.args(["hash-object", "-w", "--stdin"]);
                    let oid = trim_newline(&run(cmd, Some(content)).expect("hash-object"));
                    entries.insert(path.clone(), ((*mode).to_owned(), oid));
                }
                Change::Delete { path } => {
                    entries
                        .remove(path)
                        .unwrap_or_else(|| panic!("cannot delete missing file {path}"));
                }
                Change::Rename { from, to } => {
                    let entry = entries
                        .remove(from)
                        .unwrap_or_else(|| panic!("cannot rename missing file {from}"));
                    entries.insert(to.clone(), entry);
                }
            }
        }
        let n = self.scratch.get();
        self.scratch.set(n + 1);
        let index = self.root.join("scratch").join(format!("index-{n}"));
        let mut info = Vec::new();
        for (path, (mode, oid)) in &entries {
            info.extend_from_slice(format!("{mode} {oid}\t{path}").as_bytes());
            info.push(0);
        }
        let mut cmd = self.origin_command();
        cmd.env("GIT_INDEX_FILE", &index)
            .args(["update-index", "-z", "--index-info"]);
        run(cmd, Some(&info)).expect("update-index");
        let mut cmd = self.origin_command();
        cmd.env("GIT_INDEX_FILE", &index).arg("write-tree");
        let tree = trim_newline(&run(cmd, None).expect("write-tree"));
        let _ = std::fs::remove_file(&index);
        let parents: Vec<&str> = parent.into_iter().collect();
        self.commit_tree(&tree, &parents, message)
    }

    fn commit_tree(&self, tree: &str, parents: &[&str], message: &str) -> String {
        self.tick();
        let mut cmd = self.origin_command();
        cmd.args(["commit-tree", tree]);
        for parent in parents {
            cmd.args(["-p", parent]);
        }
        cmd.args(["-F", "-"]);
        trim_newline(&run(cmd, Some(message.as_bytes())).expect("commit-tree"))
    }

    /// Three-way merge of trees with `git merge-tree`; panics on conflicts.
    fn merge_trees(&self, merge_base: Option<&str>, ours: &str, theirs: &str) -> String {
        let mut args = vec!["merge-tree".to_owned(), "--write-tree".to_owned()];
        if let Some(base) = merge_base {
            args.push(format!("--merge-base={base}"));
        }
        args.push(ours.to_owned());
        args.push(theirs.to_owned());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match self.try_git(&self.origin, &args) {
            Ok(out) => out.lines().next().unwrap_or_default().to_owned(),
            Err(err) => panic!("merging {theirs} into {ours} conflicts: {err}"),
        }
    }

    /// Cherry-pick every non-merge commit in `upstream..tip` onto `onto`,
    /// dropping commits that become empty, like `git rebase`.
    fn replay(&self, tip: &str, onto: &str, upstream: &str) -> String {
        let onto = self.rev_parse(onto);
        let upstream = self.rev_parse(upstream);
        let list = self.origin_git(&[
            "rev-list",
            "--reverse",
            "--topo-order",
            "--no-merges",
            &format!("{upstream}..{tip}"),
        ]);
        let mut current = onto;
        for commit in list.lines().filter(|l| !l.is_empty()) {
            let parent = self.rev_parse(&format!("{commit}^"));
            let tree = self.merge_trees(Some(&parent), &current, commit);
            if tree == self.rev_parse(&format!("{current}^{{tree}}")) {
                continue;
            }
            let message = self.origin_git(&["log", "-1", "--format=%B", commit]);
            current = self.commit_tree(&tree, &[&current], &message);
        }
        current
    }

    /// The edits between two commits, as [`Change`]s (used by amend).
    fn diff_as_changes(&self, from: &str, to: &str) -> Vec<Change> {
        let out = self.origin_git(&["diff-tree", "-r", "-z", "--no-renames", from, to]);
        let mut tokens = out.split('\0').filter(|t| !t.is_empty());
        let mut changes = Vec::new();
        while let Some(meta) = tokens.next() {
            let path = tokens.next().expect("diff-tree path");
            let fields: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let (new_mode, new_oid, status) = (fields[1], fields[3], fields[4]);
            if status == "D" {
                changes.push(delete(path));
            } else {
                let mut cmd = self.origin_command();
                cmd.args(["cat-file", "blob", new_oid]);
                let content = run_bytes(cmd, None).expect("cat-file");
                let mode = match new_mode {
                    "100755" => "100755",
                    "120000" => "120000",
                    _ => "100644",
                };
                changes.push(Change::Write {
                    path: path.to_owned(),
                    content,
                    mode,
                });
            }
        }
        changes
    }
}

fn kit_gitconfig() -> String {
    format!(
        "[user]\n\tname = {AUTHOR_NAME}\n\temail = {AUTHOR_EMAIL}\n\
         [init]\n\tdefaultBranch = main\n\
         [core]\n\tautocrlf = false\n\
         [advice]\n\tdetachedHead = false\n\
         [gc]\n\tauto = 0\n\
         [maintenance]\n\tauto = false\n"
    )
}

fn user_gitconfig() -> String {
    format!(
        "[user]\n\tname = {USER_NAME}\n\temail = {USER_EMAIL}\n\
         [init]\n\tdefaultBranch = main\n"
    )
}

fn inherit_path(cmd: &mut Command) {
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    if let Some(tmp) = std::env::var_os("TMPDIR") {
        cmd.env("TMPDIR", tmp);
    }
}

fn run(cmd: Command, stdin: Option<&[u8]>) -> Result<String, String> {
    run_bytes(cmd, stdin).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn run_bytes(mut cmd: Command, stdin: Option<&[u8]>) -> Result<Vec<u8>, String> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("cannot spawn git: {err}"))?;
    if let Some(input) = stdin {
        let mut pipe = child.stdin.take().expect("stdin pipe");
        let input = input.to_vec();
        // Write from a thread so a large input cannot deadlock against stdout.
        let writer = std::thread::spawn(move || pipe.write_all(&input));
        let output = child.wait_with_output().map_err(|err| err.to_string())?;
        writer
            .join()
            .map_err(|_| "stdin writer panicked".to_owned())?
            .map_err(|err| err.to_string())?;
        return finish(output);
    }
    finish(child.wait_with_output().map_err(|err| err.to_string())?)
}

fn finish(output: std::process::Output) -> Result<Vec<u8>, String> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "{}: {}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        ))
    }
}

fn trim_newline(s: &str) -> String {
    s.strip_suffix('\n').unwrap_or(s).to_owned()
}

fn collect_files(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read worktree dir")
        .map(|e| e.expect("dir entry"))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if entry.file_name() == ".git" {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .expect("inside worktree")
            .to_string_lossy()
            .into_owned();
        let kind = entry.file_type().expect("file type");
        if kind.is_symlink() {
            let target = std::fs::read_link(&path).expect("read link");
            out.insert(rel, target.to_string_lossy().into_owned().into_bytes());
        } else if kind.is_dir() {
            collect_files(base, &path, out);
        } else {
            out.insert(rel, std::fs::read(&path).expect("read file"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_deterministic() {
        let script = |fx: &Fixture| {
            fx.create_branch("feature", "main");
            fx.commit("feature", "add a", vec![write("a.txt", "a\n")]);
            let pr = fx.open_pr("feature", "main");
            fx.commit("main", "base moves", vec![write("b.txt", "b\n")]);
            fx.rebase_pr(pr)
        };
        let one = Fixture::new();
        let two = Fixture::new();
        assert_eq!(script(&one), script(&two));
    }

    #[test]
    fn git_is_isolated_from_developer_config() {
        let fx = Fixture::new();
        assert_eq!(fx.clone_git(&["config", "user.name"]), AUTHOR_NAME);
        assert_eq!(
            fx.user_git(fx.clone_dir(), &["config", "user.name"]),
            USER_NAME
        );
        assert!(
            fx.try_git(fx.clone_dir(), &["config", "--system", "--list"])
                .unwrap_or_default()
                .is_empty()
        );
    }

    #[test]
    fn pr_refs_follow_their_branch() {
        let fx = Fixture::new();
        fx.create_branch("feature", "main");
        fx.commit("feature", "one", vec![write("a.txt", "1\n")]);
        let pr = fx.open_pr("feature", "main");
        let two = fx.commit("feature", "two", vec![write("a.txt", "2\n")]);
        assert_eq!(fx.pr_head(pr), two);
        fx.squash_merge_pr(pr);
        assert_eq!(fx.pr(pr).state, PrState::Merged);
        let three = fx.commit("feature", "after merge", vec![write("a.txt", "3\n")]);
        assert_eq!(fx.pr_head(pr), two, "merged PR refs stay put");
        assert_ne!(three, two);
    }

    #[test]
    fn fork_pr_exists_only_under_pull_ref() {
        let fx = Fixture::new();
        let pr = fx.open_fork_pr("main", "fork change", vec![write("f.txt", "fork\n")]);
        let head = fx.pr_head(pr);
        let containing =
            fx.origin_git(&["for-each-ref", "--contains", &head, "--format=%(refname)"]);
        assert_eq!(containing, format!("refs/pull/{pr}/head"));
    }

    #[test]
    fn commits_from_file_maps() {
        let fx = Fixture::new();
        let c = fx.commit(
            "main",
            "map",
            files(&[("a.txt", "a\n"), ("dir/b.txt", "b\n")]),
        );
        let listing = fx.origin_git(&["ls-tree", "-r", "--name-only", &c]);
        assert_eq!(listing, "README.md\na.txt\ndir/b.txt");
    }

    #[test]
    fn commits_apply_renames_deletes_and_modes() {
        let fx = Fixture::with_initial_files(vec![
            write("old.txt", "content\n"),
            write("gone.txt", "bye\n"),
        ]);
        let c = fx.commit(
            "main",
            "edit",
            vec![
                rename("old.txt", "dir/new name.txt"),
                write("dir/new name.txt", "content\nmore\n"),
                delete("gone.txt"),
                write_executable("run.sh", "#!/bin/sh\n"),
                symlink("link", "run.sh"),
                write("blob.bin", binary_content(3, 64)),
            ],
        );
        let listing = fx.origin_git(&["ls-tree", "-r", "--name-only", &c]);
        assert_eq!(listing, "blob.bin\ndir/new name.txt\nlink\nrun.sh");
        assert_eq!(
            fx.origin_git(&["show", &format!("{c}:dir/new name.txt")]),
            "content\nmore"
        );
        let modes = fx.origin_git(&["ls-tree", "-r", "--format=%(objectmode) %(path)", &c]);
        assert!(modes.contains("100755 run.sh"));
        assert!(modes.contains("120000 link"));
    }

    #[test]
    fn stacks_rebases_and_merges() {
        let fx = Fixture::new();
        let prs = fx.stack(
            "main",
            vec![
                ("one", vec![write("one.txt", "1\n")]),
                ("two", vec![write("two.txt", "2\n")]),
                ("three", vec![write("three.txt", "3\n")]),
                ("four", vec![write("four.txt", "4\n")]),
            ],
        );
        assert_eq!(prs, vec![1, 2, 3, 4]);
        assert_eq!(fx.pr(2).base_branch, "one");

        // Merge the top PR into its parent branch: PR 3 now holds both.
        fx.merge_pr(4);
        let three = fx.pr_head(3);
        assert_eq!(fx.origin_git(&["show", &format!("{three}:four.txt")]), "4");

        // Squash-merge the bottom PR, retarget and rebase the next one.
        let old_one = fx.pr_head(1);
        fx.squash_merge_pr(1);
        fx.retarget_pr(2, "main");
        let new_two = fx.rebase_pr_onto(2, "refs/heads/main", &old_one);
        let parents = fx.origin_git(&["rev-list", "--count", &format!("main..{new_two}")]);
        assert_eq!(parents, "1", "only PR 2's own commit is replayed");
        assert_eq!(fx.origin_git(&["show", &format!("{new_two}:one.txt")]), "1");
    }

    #[test]
    fn amend_rewrites_the_tip() {
        let fx = Fixture::new();
        fx.create_branch("feature", "main");
        fx.commit(
            "feature",
            "work",
            vec![write("a.txt", "a\n"), write("b.txt", "b\n")],
        );
        let pr = fx.open_pr("feature", "main");
        let before = fx.pr_head(pr);
        let after = fx.amend_pr(pr, vec![write("b.txt", "B\n")]);
        assert_ne!(before, after);
        assert_eq!(fx.rev_parse(&format!("{after}^")), fx.branch_tip("main"));
        assert_eq!(fx.origin_git(&["show", &format!("{after}:a.txt")]), "a");
        assert_eq!(fx.origin_git(&["show", &format!("{after}:b.txt")]), "B");
    }

    #[test]
    fn snapshots_see_working_tree_changes() {
        let fx = Fixture::new();
        let before = fx.snapshot(fx.clone_dir());
        std::fs::write(fx.clone_dir().join("README.md"), "edited\n").unwrap();
        assert_ne!(before, fx.snapshot(fx.clone_dir()));
    }

    #[test]
    fn worktrees_are_added_to_the_clone() {
        let fx = Fixture::new();
        fx.create_branch("feature", "main");
        let tip = fx.commit("feature", "work", vec![write("a.txt", "a\n")]);
        let wt = fx.add_worktree("wt-feature", &tip);
        assert_eq!(fx.git(&wt, &["rev-parse", "HEAD"]), tip);
        let branch = fx.add_worktree_branch("wt-branch", "local", "origin/feature");
        assert_eq!(
            fx.git(&branch, &["symbolic-ref", "HEAD"]),
            "refs/heads/local"
        );
    }
}
