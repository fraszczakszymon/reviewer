//! A revision as the engine sees it: its diff and the file texts the caller
//! loaded, plus file lookups that follow renames.

use std::collections::{BTreeMap, HashMap};

use reviewer_git::{FileDiff, FileStatus, looks_binary, split_lines};
use reviewer_github::DiffSide;
use serde::{Deserialize, Serialize};

use crate::model::{Anchor, Subject};

/// File texts of one revision, keyed by side and the path on that side:
/// LEFT texts are read at the revision's merge-base, RIGHT texts at its head.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTexts {
    texts: HashMap<(DiffSide, String), Vec<String>>,
}

impl FileTexts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Store a file's lines (without newlines, as [`split_lines`] makes them).
    pub fn insert(&mut self, side: DiffSide, path: impl Into<String>, lines: Vec<String>) {
        self.texts.insert((side, path.into()), lines);
    }

    /// Store a file's content as read from git. Binary content is ignored:
    /// comments cannot point at its lines.
    pub fn insert_bytes(&mut self, side: DiffSide, path: impl Into<String>, bytes: &[u8]) {
        if !looks_binary(bytes) {
            self.insert(side, path, split_lines(bytes));
        }
    }

    pub fn get(&self, side: DiffSide, path: &str) -> Option<&[String]> {
        self.texts.get(&(side, path.to_owned())).map(Vec::as_slice)
    }
}

/// A file text the engine wants: `path` at the revision's merge-base (LEFT)
/// or head (RIGHT). A file that does not exist there is simply left out of
/// [`FileTexts`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextRequest {
    pub side: DiffSide,
    pub path: String,
}

/// One revision: its diff, the texts loaded for it, and optional extra
/// renames.
#[derive(Clone, Debug)]
pub struct RevisionView<'a> {
    pub revision: crate::model::RevisionRef,
    /// The revision's three-dot diff (merge-base → head).
    pub files: &'a [FileDiff],
    pub texts: &'a FileTexts,
    renames: Vec<(String, String)>,
}

impl<'a> RevisionView<'a> {
    pub fn new(
        revision: crate::model::RevisionRef,
        files: &'a [FileDiff],
        texts: &'a FileTexts,
    ) -> Self {
        RevisionView {
            revision,
            files,
            texts,
            renames: Vec::new(),
        }
    }

    /// A rename known from elsewhere (for instance a head-to-head diff when
    /// the base renamed a file under a rebased PR). Renames the new diff
    /// itself shows are followed without this.
    pub fn with_rename(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.renames.push((from.into(), to.into()));
        self
    }

    /// The diff entry keyed on `path` (its new path, or old path if deleted).
    pub fn file(&self, path: &str) -> Option<&'a FileDiff> {
        self.files.iter().find(|f| f.path() == path)
    }

    /// Paths to try for a file, in order: the side's own path, the other
    /// side's, then any extra renames of those (transitively).
    fn candidates(&self, side: DiffSide, old: Option<&str>, new: Option<&str>) -> Vec<String> {
        let (first, second) = match side {
            DiffSide::Left => (old, new),
            DiffSide::Right => (new, old),
        };
        let mut out: Vec<String> = Vec::new();
        for path in [first, second].into_iter().flatten() {
            if !out.iter().any(|p| p == path) {
                out.push(path.to_owned());
            }
        }
        let mut i = 0;
        while i < out.len() {
            for (from, to) in &self.renames {
                if *from == out[i] && !out.contains(to) {
                    out.push(to.clone());
                }
            }
            i += 1;
        }
        out
    }

    /// Find the file an anchor points at in this revision, following renames.
    pub(crate) fn locate(
        &self,
        side: DiffSide,
        old: Option<&str>,
        new: Option<&str>,
    ) -> Lookup<'a> {
        let candidates = self.candidates(side, old, new);
        let mut deleted = false;
        let mut absent = Vec::new();
        for candidate in &candidates {
            match diff_hit(self.files, side, candidate) {
                DiffHit::Found(file, side_path) => {
                    return Lookup::Found(Located {
                        file: Some(file),
                        side_path,
                        old_path: file.old_path.clone(),
                        new_path: file.new_path.clone(),
                    });
                }
                DiffHit::Deleted => deleted = true,
                DiffHit::NoSide => {}
                DiffHit::Absent => absent.push(candidate),
            }
        }
        // Not in the diff: the file is unchanged in this revision, and exists
        // if its text was given.
        for candidate in absent {
            if self.texts.get(side, candidate).is_some() {
                return Lookup::Found(Located {
                    file: None,
                    side_path: candidate.clone(),
                    old_path: Some(candidate.clone()),
                    new_path: Some(candidate.clone()),
                });
            }
        }
        if deleted {
            Lookup::Deleted
        } else {
            Lookup::Missing
        }
    }

    /// The text of one side of a located file: the full text when given,
    /// otherwise the lines its display hunks show.
    pub(crate) fn side_text(&self, side: DiffSide, located: &Located<'a>) -> Option<SideText<'a>> {
        if let Some(lines) = self.texts.get(side, &located.side_path) {
            return Some(SideText::full(lines));
        }
        let text = SideText::from_hunks(located.file?, side);
        (!text.segments.is_empty()).then_some(text)
    }

    /// The texts re-anchoring `anchors` onto this revision would read
    /// (sorted, without duplicates). Only the diff and the extra renames are
    /// consulted, so this works on a view with empty texts.
    pub fn texts_needed<'x>(
        &self,
        anchors: impl IntoIterator<Item = &'x Anchor>,
    ) -> Vec<TextRequest> {
        let mut out = Vec::new();
        for anchor in anchors {
            self.needs(anchor, &mut out);
        }
        sort_requests(&mut out);
        out
    }

    fn needs(&self, anchor: &Anchor, out: &mut Vec<TextRequest>) {
        let (side, check_existence_only) = match &anchor.subject {
            Subject::Lines(l) => (l.side, false),
            Subject::File => (DiffSide::Right, true),
        };
        let candidates =
            self.candidates(side, anchor.old_path.as_deref(), anchor.new_path.as_deref());
        let mut absent = Vec::new();
        for candidate in &candidates {
            match diff_hit(self.files, side, candidate) {
                DiffHit::Found(_, side_path) => {
                    if !check_existence_only {
                        out.push(TextRequest {
                            side,
                            path: side_path,
                        });
                    }
                    return;
                }
                DiffHit::Absent => absent.push(candidate.clone()),
                DiffHit::Deleted | DiffHit::NoSide => {}
            }
        }
        out.extend(absent.into_iter().map(|path| TextRequest { side, path }));
    }
}

/// The texts to load so that `anchors` can be re-anchored onto the revision
/// whose diff is `files` (sorted, without duplicates). Load each one from the
/// revision's merge-base (LEFT) or head (RIGHT); skip files that don't exist.
pub fn texts_needed<'x>(
    files: &[FileDiff],
    anchors: impl IntoIterator<Item = &'x Anchor>,
) -> Vec<TextRequest> {
    let texts = FileTexts::new();
    RevisionView::new(crate::model::RevisionRef::new("", ""), files, &texts).texts_needed(anchors)
}

pub(crate) fn sort_requests(requests: &mut Vec<TextRequest>) {
    requests.sort_by(|a, b| (side_rank(a.side), &a.path).cmp(&(side_rank(b.side), &b.path)));
    requests.dedup();
}

fn side_rank(side: DiffSide) -> u8 {
    match side {
        DiffSide::Left => 0,
        DiffSide::Right => 1,
    }
}

/// Where a file is in a revision.
pub(crate) struct Located<'a> {
    /// Its diff entry; `None` when the revision does not change the file.
    pub file: Option<&'a FileDiff>,
    /// The file's path on the requested side.
    pub side_path: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
}

pub(crate) enum Lookup<'a> {
    Found(Located<'a>),
    /// The revision deletes the file (RIGHT side).
    Deleted,
    /// The file is not in the diff and no text was given for it.
    Missing,
}

enum DiffHit<'a> {
    Found(&'a FileDiff, String),
    Deleted,
    /// In the diff but without this side (LEFT of an added file).
    NoSide,
    Absent,
}

fn diff_hit<'a>(files: &'a [FileDiff], side: DiffSide, path: &str) -> DiffHit<'a> {
    let is = |p: &Option<String>| p.as_deref() == Some(path);
    match side {
        DiffSide::Right => {
            if let Some(f) = files.iter().find(|f| is(&f.new_path)) {
                return DiffHit::Found(f, path.to_owned());
            }
            if let Some((f, to)) = files.iter().find_map(|f| match &f.new_path {
                Some(to) if f.status == FileStatus::Renamed && is(&f.old_path) => Some((f, to)),
                _ => None,
            }) {
                return DiffHit::Found(f, to.clone());
            }
            if files
                .iter()
                .any(|f| f.status == FileStatus::Deleted && is(&f.old_path))
            {
                return DiffHit::Deleted;
            }
            DiffHit::Absent
        }
        DiffSide::Left => {
            // A copy also names the path as its source; prefer the entry
            // that is the file itself.
            let by_old = files
                .iter()
                .filter(|f| is(&f.old_path))
                .min_by_key(|f| u8::from(f.status == FileStatus::Copied));
            if let Some(f) = by_old {
                return DiffHit::Found(f, path.to_owned());
            }
            if let Some(f) = files.iter().find(|f| is(&f.new_path)) {
                return match &f.old_path {
                    Some(old) => DiffHit::Found(f, old.clone()),
                    None => DiffHit::NoSide,
                };
            }
            DiffHit::Absent
        }
    }
}

/// The lines of one side of a file: the whole text, or only what the display
/// hunks show (contiguous segments).
#[derive(Clone, Debug)]
pub(crate) struct SideText<'a> {
    pub segments: Vec<Segment<'a>>,
    /// The whole file: a line past the end does not exist.
    pub full: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Segment<'a> {
    /// Line number of `lines[0]`.
    pub first: u32,
    pub lines: Vec<&'a str>,
}

impl<'a> SideText<'a> {
    pub fn full(lines: &'a [String]) -> Self {
        let segments = if lines.is_empty() {
            Vec::new()
        } else {
            vec![Segment {
                first: 1,
                lines: lines.iter().map(String::as_str).collect(),
            }]
        };
        SideText {
            segments,
            full: true,
        }
    }

    pub fn from_hunks(file: &'a FileDiff, side: DiffSide) -> Self {
        let mut numbered: BTreeMap<u32, &'a str> = BTreeMap::new();
        for line in file.hunks.iter().flat_map(|h| &h.lines) {
            let number = match side {
                DiffSide::Left => line.old_line,
                DiffSide::Right => line.new_line,
            };
            if let Some(n) = number {
                numbered.entry(n).or_insert(line.text.as_str());
            }
        }
        let mut segments: Vec<Segment<'a>> = Vec::new();
        for (n, text) in numbered {
            match segments.last_mut() {
                Some(seg) if seg.first + seg.lines.len() as u32 == n => seg.lines.push(text),
                _ => segments.push(Segment {
                    first: n,
                    lines: vec![text],
                }),
            }
        }
        SideText {
            segments,
            full: false,
        }
    }

    pub fn get(&self, n: u32) -> Option<&'a str> {
        self.segments.iter().find_map(|seg| {
            n.checked_sub(seg.first)
                .and_then(|i| seg.lines.get(i as usize))
                .copied()
        })
    }
}
