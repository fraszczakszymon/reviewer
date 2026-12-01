//! Three-dot diffs through the `git` CLI, parsed into files, display hunks and
//! change blocks.
//!
//! Every diff runs with flags and `-c` overrides that pin the output to stock
//! git defaults whatever the user's configuration says (algorithm, prefixes,
//! colour, rename detection, external diff, textconv, path quoting, context
//! size, submodule format, order file…), and with `.gitattributes` read from
//! the head commit rather than from any working tree. That keeps hunks
//! identical to GitHub's for comment anchoring and keeps block identities
//! stable from one machine state to the next.
//!
//! [`DiffOptions::ignore_whitespace`] swaps the display hunks for `git diff
//! -w` ones while keeping the normal diff's change blocks (see the
//! `whitespace` module).

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::blocks::{self, AppliedState, BlockId, ChangeBlock};
use crate::error::{Error, Result};
use crate::noise::NoiseRules;
use crate::oid::Oid;
use crate::repo::{Repo, Revision};
use crate::whitespace;

/// Global `git -c` overrides applied to every diff (and attribute) run.
const DIFF_CONFIG: &[&str] = &[
    "core.quotePath=true",
    "core.attributesFile=/dev/null",
    "core.bigFileThreshold=512m",
    "diff.algorithm=myers",
    "diff.indentHeuristic=true",
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "diff.renames=true",
    "diff.renameLimit=1000",
    "diff.suppressBlankEmpty=false",
    "diff.context=3",
    "diff.interHunkContext=0",
    "diff.orderFile=/dev/null",
    "diff.relative=false",
    "diff.ignoreSubmodules=none",
    "diff.submodule=short",
    "color.ui=never",
    "color.diff=never",
];

/// `git diff` options that also pin stock behaviour (command-line flags win
/// over any configuration).
const DIFF_FLAGS: &[&str] = &[
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-relative",
    "--find-renames",
    "--diff-algorithm=myers",
    "--indent-heuristic",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--ignore-submodules=none",
    "--submodule=short",
    "--inter-hunk-context=0",
];

/// How a diff is computed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiffOptions {
    /// Hide whitespace-only changes, like `git diff -w` (GitHub's `?w=1`).
    /// Only the display hunks change: every file keeps the change blocks of
    /// the normal diff (applied state is keyed on them), and each shown line
    /// points at the normal block that changes the same line, or at none
    /// when the two diffs aligned it differently. A file whose changes are
    /// all whitespace stays listed, without hunks. Additions and deletions
    /// count the shown lines.
    pub ignore_whitespace: bool,
}

/// What happened to a file between the two commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    /// File ↔ symlink ↔ submodule.
    TypeChanged,
}

/// Kind of a line in a display hunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineKind {
    Context,
    Removed,
    Added,
}

/// One rendered line of a display hunk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Line number on the old (merge-base) side; `None` for added lines.
    pub old_line: Option<u32>,
    /// Line number on the new (head) side; `None` for removed lines.
    pub new_line: Option<u32>,
    /// The line without its `-`/`+`/space prefix or newline (a `\r` of CRLF
    /// files is kept).
    pub text: String,
    /// The file ends after this line without a newline.
    pub no_newline: bool,
    /// Index into [`FileDiff::blocks`] of the change block this removed or
    /// added line belongs to; `None` for context lines.
    pub block: Option<usize>,
}

/// A standard 3-line-context hunk, as GitHub shows it: a grouping of change
/// blocks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// The function context git prints after the `@@` header (cosmetic).
    pub section: String,
    pub lines: Vec<DiffLine>,
    /// Indexes into [`FileDiff::blocks`] of the blocks shown in this hunk.
    pub blocks: Vec<usize>,
}

impl DisplayHunk {
    /// The `@@ -a,b +c,d @@` header.
    pub fn header(&self) -> String {
        format!(
            "@@ -{},{} +{},{} @@",
            self.old_start, self.old_lines, self.new_start, self.new_lines
        )
    }
}

/// One changed file of a diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub status: FileStatus,
    /// `None` for added files.
    pub old_path: Option<String>,
    /// `None` for deleted files.
    pub new_path: Option<String>,
    pub old_oid: Option<Oid>,
    pub new_oid: Option<Oid>,
    /// Octal git modes, e.g. `100644`.
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    /// Rename/copy similarity percentage.
    pub similarity: Option<u8>,
    pub binary: bool,
    /// Renamed without any content change: shown and applied as one item.
    pub pure_rename: bool,
    /// Classified as a noise file: collapsed into one block.
    pub noise: bool,
    pub additions: u32,
    pub deletions: u32,
    pub hunks: Vec<DisplayHunk>,
    /// The file's change blocks in diff order; every file has at least one.
    pub blocks: Vec<ChangeBlock>,
}

impl FileDiff {
    /// The path the file is keyed on: the new path, or the old one for a
    /// deletion.
    pub fn path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or_default()
    }

    /// The blocks shown in display hunk `hunk`.
    pub fn hunk_blocks(&self, hunk: usize) -> impl Iterator<Item = &ChangeBlock> {
        self.hunks
            .get(hunk)
            .map(|h| h.blocks.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|&i| self.blocks.get(i))
    }

    /// A display hunk's state, derived from its blocks.
    pub fn hunk_state(&self, hunk: usize, is_applied: impl Fn(&BlockId) -> bool) -> AppliedState {
        AppliedState::of(self.hunk_blocks(hunk), is_applied)
    }

    /// The file's state, derived from all its blocks.
    pub fn state(&self, is_applied: impl Fn(&BlockId) -> bool) -> AppliedState {
        AppliedState::of(&self.blocks, is_applied)
    }
}

/// The parsed diff between two commits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub from: Oid,
    pub to: Oid,
    pub files: Vec<FileDiff>,
}

/// How two diffs (typically two revisions of one PR) differ, by block
/// identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffDelta {
    /// Blocks present in both.
    pub unchanged: BTreeSet<BlockId>,
    /// Blocks only in the newer diff (new or changed).
    pub added: BTreeSet<BlockId>,
    /// Blocks only in the older diff.
    pub removed: BTreeSet<BlockId>,
    /// Paths whose set of blocks differs.
    pub changed_files: BTreeSet<String>,
}

impl Diff {
    /// All change blocks, file by file.
    pub fn blocks(&self) -> impl Iterator<Item = &ChangeBlock> {
        self.files.iter().flat_map(|f| f.blocks.iter())
    }

    /// The file keyed on `path` (see [`FileDiff::path`]).
    pub fn file(&self, path: &str) -> Option<&FileDiff> {
        self.files.iter().find(|f| f.path() == path)
    }

    /// Compare against a newer diff: which blocks carry over, which are new
    /// and which are gone, and how many files differ.
    pub fn delta(&self, newer: &Diff) -> DiffDelta {
        let old: BTreeSet<BlockId> = self.blocks().map(|b| b.id.clone()).collect();
        let new: BTreeSet<BlockId> = newer.blocks().map(|b| b.id.clone()).collect();
        let added: BTreeSet<BlockId> = new.difference(&old).cloned().collect();
        let removed: BTreeSet<BlockId> = old.difference(&new).cloned().collect();
        let changed_files = added
            .iter()
            .chain(&removed)
            .map(|id| id.path.clone())
            .collect();
        DiffDelta {
            unchanged: old.intersection(&new).cloned().collect(),
            added,
            removed,
            changed_files,
        }
    }
}

impl Repo {
    /// The paths changed between two commits (new path, or old path for a
    /// deletion), in diff order.
    pub fn changed_paths(&self, from: &Oid, to: &Oid) -> Result<Vec<String>> {
        Ok(self
            .raw_entries(from, to)?
            .into_iter()
            .map(|e| e.key_path().to_owned())
            .collect())
    }

    /// Diff `from` → `to` with rename detection. `is_noise` is asked once per
    /// changed path (the new path, or the old one for deletions); noise files
    /// collapse into a single block.
    ///
    /// For GitHub's three-dot semantics pass the merge-base as `from`, or use
    /// [`Repo::diff_revision`].
    pub fn diff(&self, from: &Oid, to: &Oid, is_noise: impl Fn(&str) -> bool) -> Result<Diff> {
        self.diff_with(from, to, is_noise, &DiffOptions::default())
    }

    /// [`Repo::diff`] with options (see [`DiffOptions`]).
    pub fn diff_with(
        &self,
        from: &Oid,
        to: &Oid,
        is_noise: impl Fn(&str) -> bool,
        options: &DiffOptions,
    ) -> Result<Diff> {
        let entries = self.raw_entries(from, to)?;
        let display = parse_patch(&self.run_diff(from, to, &["-p", "-U3"])?)?;
        let zero = parse_patch(&self.run_diff(from, to, &["-p", "-U0"])?)?;
        if !options.ignore_whitespace {
            return assemble(from, to, entries, display, zero, is_noise);
        }
        let owners = section_owners(&entries, &display);
        let hidden =
            parse_patch(&self.run_diff(from, to, &["-p", "-U3", "--ignore-all-space"])?)?;
        let mut diff = assemble(from, to, entries, display, zero, is_noise)?;
        whitespace::hide_whitespace(&mut diff, &owners, hidden)?;
        Ok(diff)
    }

    /// The three-dot diff of a revision (merge-base → head), with noise files
    /// classified from `.gitattributes` at the head plus `rules`.
    pub fn diff_revision(&self, revision: &Revision, rules: &NoiseRules) -> Result<Diff> {
        self.diff_revision_with(revision, rules, &DiffOptions::default())
    }

    /// [`Repo::diff_revision`] with options (see [`DiffOptions`]).
    pub fn diff_revision_with(
        &self,
        revision: &Revision,
        rules: &NoiseRules,
        options: &DiffOptions,
    ) -> Result<Diff> {
        let paths = self.changed_paths(&revision.merge_base, &revision.head)?;
        let noise = self.classify_noise(&revision.head, &paths, rules)?;
        self.diff_with(
            &revision.merge_base,
            &revision.head,
            |path| noise.contains_key(path),
            options,
        )
    }

    fn raw_entries(&self, from: &Oid, to: &Oid) -> Result<Vec<RawEntry>> {
        parse_raw(&self.run_diff(from, to, &["--raw", "-z", "--no-abbrev"])?)
    }

    fn run_diff(&self, from: &Oid, to: &Oid, format: &[&str]) -> Result<Vec<u8>> {
        let mut args: Vec<String> = Vec::new();
        // Attributes (binary, -diff) from the head commit. Before git 2.42 (Apple's 2.39 among
        // them) git reads them from the clone's checkout instead: close, and the best it can do.
        if self.git().has(crate::command::ATTR_SOURCE) {
            args.push(format!("--attr-source={to}"));
        }
        for setting in DIFF_CONFIG {
            args.push("-c".into());
            args.push((*setting).into());
        }
        args.push("diff".into());
        args.extend(DIFF_FLAGS.iter().map(|f| (*f).to_owned()));
        args.extend(format.iter().map(|f| (*f).to_owned()));
        args.push(from.to_string());
        args.push(to.to_string());
        args.push("--".into());
        self.git_bytes(&args)
    }
}

// ----- raw (-z) listing ------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct RawEntry {
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    pub old_oid: Option<Oid>,
    pub new_oid: Option<Oid>,
    pub status: FileStatus,
    pub score: Option<u8>,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
}

impl RawEntry {
    fn key_path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or_default()
    }

    /// Number of `diff --git` sections git prints for this entry: a type
    /// change is shown as a deletion followed by a creation.
    fn patch_sections(&self) -> usize {
        if self.status == FileStatus::TypeChanged {
            2
        } else {
            1
        }
    }
}

fn parse_raw(out: &[u8]) -> Result<Vec<RawEntry>> {
    let mut tokens = out.split(|b| *b == 0);
    let mut entries = Vec::new();
    while let Some(meta) = tokens.next() {
        if meta.is_empty() {
            continue;
        }
        let meta = String::from_utf8_lossy(meta);
        let fields: Vec<&str> = meta
            .strip_prefix(':')
            .ok_or_else(|| Error::Parse(format!("raw diff record {meta:?}")))?
            .split(' ')
            .collect();
        let [old_mode, new_mode, old_oid, new_oid, status] = fields[..] else {
            return Err(Error::Parse(format!("raw diff record {meta:?}")));
        };
        let (letter, score) = status.split_at(1);
        let status = match letter {
            "A" => FileStatus::Added,
            "D" => FileStatus::Deleted,
            "M" => FileStatus::Modified,
            "R" => FileStatus::Renamed,
            "C" => FileStatus::Copied,
            "T" => FileStatus::TypeChanged,
            other => return Err(Error::Parse(format!("unsupported diff status {other:?}"))),
        };
        let mut path = || {
            tokens
                .next()
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .ok_or_else(|| Error::Parse("raw diff record without a path".into()))
        };
        let first = path()?;
        let second = if matches!(status, FileStatus::Renamed | FileStatus::Copied) {
            Some(path()?)
        } else {
            None
        };
        let mode = |m: &str| (m != "000000").then(|| m.to_owned());
        let oid = |o: &str| -> Result<Option<Oid>> {
            let oid = Oid::new(o)?;
            Ok((!oid.is_null()).then_some(oid))
        };
        let (old_path, new_path) = match (status, second) {
            (FileStatus::Added, _) => (None, Some(first)),
            (FileStatus::Deleted, _) => (Some(first), None),
            (_, Some(second)) => (Some(first), Some(second)),
            (_, None) => (Some(first.clone()), Some(first)),
        };
        entries.push(RawEntry {
            old_mode: mode(old_mode),
            new_mode: mode(new_mode),
            old_oid: oid(old_oid)?,
            new_oid: oid(new_oid)?,
            status,
            score: score.parse().ok(),
            old_path,
            new_path,
        });
    }
    Ok(entries)
}

// ----- patch (-p) output -------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub(crate) struct PatchSection {
    /// The `diff --git a/… b/…` line that opens the section.
    pub header: Vec<u8>,
    pub binary: bool,
    pub hunks: Vec<PatchHunk>,
}

#[derive(Clone, Debug)]
pub(crate) struct PatchHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub section: String,
    pub lines: Vec<PatchLine>,
}

#[derive(Clone, Debug)]
pub(crate) struct PatchLine {
    pub kind: LineKind,
    pub text: String,
    pub no_newline: bool,
}

/// A maximal run of removed/added lines inside a hunk, positioned like the
/// change it came from: `old_start`/`new_start` are the 1-based numbers of the
/// first line at the change position on each side (even when that side has no
/// lines), which is how `-U0` and `-U3` runs are matched up.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// Indexes into the hunk's lines.
    pub lines: std::ops::Range<usize>,
}

fn parse_patch(out: &[u8]) -> Result<Vec<PatchSection>> {
    let mut lines: Vec<&[u8]> = out.split(|b| *b == b'\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let mut sections: Vec<PatchSection> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.starts_with(b"diff --git ") {
            sections.push(PatchSection {
                header: line.to_vec(),
                ..PatchSection::default()
            });
            continue;
        }
        let Some(section) = sections.last_mut() else {
            return Err(Error::Parse(
                "patch output before the first file header".into(),
            ));
        };
        if line.starts_with(b"@@ ") {
            let mut hunk = parse_hunk_header(line)?;
            let (mut old_left, mut new_left) = (hunk.old_lines, hunk.new_lines);
            while old_left > 0 || new_left > 0 || lines.get(i).is_some_and(|l| l.starts_with(b"\\"))
            {
                let Some(body) = lines.get(i) else {
                    return Err(Error::Parse("truncated hunk".into()));
                };
                i += 1;
                let (kind, text) = match body.first() {
                    // An empty line is blank context (diff.suppressBlankEmpty).
                    None => (LineKind::Context, &b""[..]),
                    Some(b' ') => (LineKind::Context, &body[1..]),
                    Some(b'-') => (LineKind::Removed, &body[1..]),
                    Some(b'+') => (LineKind::Added, &body[1..]),
                    Some(b'\\') => {
                        if let Some(last) = hunk.lines.last_mut() {
                            last.no_newline = true;
                        }
                        continue;
                    }
                    Some(_) => {
                        return Err(Error::Parse(format!(
                            "unexpected hunk line {:?}",
                            String::from_utf8_lossy(body)
                        )));
                    }
                };
                let (takes_old, takes_new) = match kind {
                    LineKind::Context => (true, true),
                    LineKind::Removed => (true, false),
                    LineKind::Added => (false, true),
                };
                if (takes_old && old_left == 0) || (takes_new && new_left == 0) {
                    return Err(Error::Parse("hunk longer than its header".into()));
                }
                old_left -= u32::from(takes_old);
                new_left -= u32::from(takes_new);
                hunk.lines.push(PatchLine {
                    kind,
                    text: String::from_utf8_lossy(text).into_owned(),
                    no_newline: false,
                });
            }
            section.hunks.push(hunk);
        } else if line.starts_with(b"Binary files ") || line == b"GIT binary patch" {
            section.binary = true;
        }
    }
    Ok(sections)
}

fn parse_hunk_header(line: &[u8]) -> Result<PatchHunk> {
    let text = String::from_utf8_lossy(line);
    let bad = || Error::Parse(format!("hunk header {text:?}"));
    let rest = text.strip_prefix("@@ -").ok_or_else(bad)?;
    let (old, rest) = rest.split_once(" +").ok_or_else(bad)?;
    let (new, section) = rest.split_once(" @@").ok_or_else(bad)?;
    let range = |r: &str| -> Result<(u32, u32)> {
        let (start, count) = r.split_once(',').unwrap_or((r, "1"));
        Ok((
            start.parse().map_err(|_| bad())?,
            count.parse().map_err(|_| bad())?,
        ))
    };
    let (old_start, old_lines) = range(old)?;
    let (new_start, new_lines) = range(new)?;
    Ok(PatchHunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
        section: section.strip_prefix(' ').unwrap_or(section).to_owned(),
        lines: Vec::new(),
    })
}

/// Number a hunk's lines and find its runs of removed/added lines.
pub(crate) fn walk_hunk(hunk: &PatchHunk) -> (Vec<DiffLine>, Vec<Run>) {
    // A side with zero lines prints the line *before* the change; the next
    // line on that side is one further.
    let mut old = if hunk.old_lines == 0 {
        hunk.old_start + 1
    } else {
        hunk.old_start
    };
    let mut new = if hunk.new_lines == 0 {
        hunk.new_start + 1
    } else {
        hunk.new_start
    };
    let mut lines = Vec::with_capacity(hunk.lines.len());
    let mut runs: Vec<Run> = Vec::new();
    let mut in_run = false;
    for (index, line) in hunk.lines.iter().enumerate() {
        let (old_line, new_line) = match line.kind {
            LineKind::Context => (Some(old), Some(new)),
            LineKind::Removed => (Some(old), None),
            LineKind::Added => (None, Some(new)),
        };
        if line.kind == LineKind::Context {
            in_run = false;
        } else {
            if !in_run {
                runs.push(Run {
                    old_start: old,
                    old_lines: 0,
                    new_start: new,
                    new_lines: 0,
                    lines: index..index,
                });
                in_run = true;
            }
            if let Some(run) = runs.last_mut() {
                run.lines.end = index + 1;
                match line.kind {
                    LineKind::Removed => run.old_lines += 1,
                    _ => run.new_lines += 1,
                }
            }
        }
        old += u32::from(old_line.is_some());
        new += u32::from(new_line.is_some());
        lines.push(DiffLine {
            kind: line.kind,
            old_line,
            new_line,
            text: line.text.clone(),
            no_newline: line.no_newline,
            block: None,
        });
    }
    (lines, runs)
}

/// Which file (index into `entries`) each patch section belongs to, with the
/// section's header line.
fn section_owners(entries: &[RawEntry], sections: &[PatchSection]) -> Vec<(usize, Vec<u8>)> {
    let mut sections = sections.iter();
    let mut owners = Vec::with_capacity(sections.len());
    for (file, entry) in entries.iter().enumerate() {
        for section in sections.by_ref().take(entry.patch_sections()) {
            owners.push((file, section.header.clone()));
        }
    }
    owners
}

fn assemble(
    from: &Oid,
    to: &Oid,
    entries: Vec<RawEntry>,
    display: Vec<PatchSection>,
    zero: Vec<PatchSection>,
    is_noise: impl Fn(&str) -> bool,
) -> Result<Diff> {
    let expected: usize = entries.iter().map(RawEntry::patch_sections).sum();
    if display.len() != expected || zero.len() != expected {
        return Err(Error::Parse(format!(
            "expected {expected} file sections, got {} and {}",
            display.len(),
            zero.len()
        )));
    }
    let mut display = display.into_iter();
    let mut zero = zero.into_iter();
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        let n = entry.patch_sections();
        let display: Vec<PatchSection> = display.by_ref().take(n).collect();
        let zero: Vec<PatchSection> = zero.by_ref().take(n).collect();
        let noise = is_noise(entry.key_path());
        files.push(build_file(entry, display, zero, noise));
    }
    Ok(Diff {
        from: from.clone(),
        to: to.clone(),
        files,
    })
}

fn build_file(
    entry: RawEntry,
    display: Vec<PatchSection>,
    zero: Vec<PatchSection>,
    noise: bool,
) -> FileDiff {
    let binary = display.iter().chain(&zero).any(|s| s.binary);
    let pure_rename = entry.status == FileStatus::Renamed && entry.old_oid == entry.new_oid;

    let mut hunks = Vec::new();
    let mut display_runs = Vec::new();
    for hunk in display.iter().flat_map(|s| &s.hunks) {
        let (lines, runs) = walk_hunk(hunk);
        display_runs.push(runs);
        hunks.push(DisplayHunk {
            old_start: hunk.old_start,
            old_lines: hunk.old_lines,
            new_start: hunk.new_start,
            new_lines: hunk.new_lines,
            section: hunk.section.clone(),
            lines,
            blocks: Vec::new(),
        });
    }
    let additions = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind == LineKind::Added)
        .count() as u32;
    let deletions = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind == LineKind::Removed)
        .count() as u32;

    let mut file = FileDiff {
        status: entry.status,
        old_path: entry.old_path,
        new_path: entry.new_path,
        old_oid: entry.old_oid,
        new_oid: entry.new_oid,
        old_mode: entry.old_mode,
        new_mode: entry.new_mode,
        similarity: entry
            .score
            .filter(|_| matches!(entry.status, FileStatus::Renamed | FileStatus::Copied)),
        binary,
        pure_rename,
        noise,
        additions,
        deletions,
        hunks,
        blocks: Vec::new(),
    };
    let zero_hunks: Vec<&PatchHunk> = zero.iter().flat_map(|s| &s.hunks).collect();
    blocks::attach_blocks(&mut file, &zero_hunks, &display_runs);
    file
}

/// Position and size of a run: the key that matches display runs to `-U0`
/// blocks. The sizes matter for type changes, whose deletion and creation
/// sections both start at line 1.
pub(crate) type RunKey = (u32, u32, u32, u32);

pub(crate) fn run_key(run: &Run) -> RunKey {
    (run.old_start, run.old_lines, run.new_start, run.new_lines)
}

pub(crate) type RunIndex = HashMap<RunKey, usize>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_records() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let z = "0".repeat(40);
        let raw = format!(
            ":100644 100644 {a} {b} M\0f.txt\0:100644 100644 {a} {a} R100\0old name\0new name\0:000000 100644 {z} {b} A\0added\0"
        );
        let entries = parse_raw(raw.as_bytes()).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].status, FileStatus::Renamed);
        assert_eq!(entries[1].score, Some(100));
        assert_eq!(entries[1].old_path.as_deref(), Some("old name"));
        assert_eq!(entries[1].new_path.as_deref(), Some("new name"));
        assert_eq!(entries[2].old_oid, None);
        assert_eq!(entries[2].old_mode, None);
        assert_eq!(entries[2].old_path, None);
    }

    #[test]
    fn parses_hunks_with_markers_and_blank_context() {
        let patch = b"diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@ fn x\n a\n\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n";
        let sections = parse_patch(patch).unwrap();
        let hunk = &sections[0].hunks[0];
        assert_eq!(hunk.section, "fn x");
        assert_eq!(hunk.lines.len(), 4);
        assert_eq!(hunk.lines[1].kind, LineKind::Context);
        assert!(hunk.lines[2].no_newline && hunk.lines[3].no_newline);
        let (lines, runs) = walk_hunk(hunk);
        assert_eq!(lines[3].new_line, Some(3));
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].old_start, runs[0].new_start), (3, 3));
    }

    #[test]
    fn positions_insertions_and_deletions_after_the_previous_line() {
        let patch = b"diff --git a/f b/f\n@@ -10,0 +11,2 @@\n+x\n+y\n@@ -20,2 +21,0 @@\n-p\n-q\n";
        let sections = parse_patch(patch).unwrap();
        let (_, insert) = walk_hunk(&sections[0].hunks[0]);
        let (_, delete) = walk_hunk(&sections[0].hunks[1]);
        assert_eq!((insert[0].old_start, insert[0].new_start), (11, 11));
        assert_eq!((delete[0].old_start, delete[0].new_start), (20, 22));
    }

    #[test]
    fn rejects_inconsistent_hunks() {
        assert!(parse_patch(b"diff --git a/f b/f\n@@ -1 +1 @@\n-a\n-b\n+c\n").is_err());
        assert!(parse_patch(b"@@ -1 +1 @@\n").is_err());
    }
}
