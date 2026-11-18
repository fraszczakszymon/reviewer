//! Finding a phrase in a commit's files (the viewer's ⌘F across a PR), with `git grep` on the
//! commit's tree: offline, nothing checked out, no worktree read.
//!
//! **Matching** is a plain substring (`-F`), one line at a time. Ignoring case folds ASCII letters
//! only: git runs with `LC_ALL=C`, where `-i` folds ASCII, and [`count_occurrences`] (which counts
//! a hit line's occurrences) and the viewer fold the same way, so all three agree. Binary files
//! are skipped (`-I`).
//!
//! **Bounds.** Paths are searched in the caller's order, in batches (so the command line stays
//! short on a PR with thousands of files), until [`GrepOptions::max_files`] files have a match.
//! Each file reports at most [`GrepOptions::max_lines_per_file`] lines (`-m`). Either cut sets
//! [`Grep::truncated`].

use crate::error::{Error, Result};
use crate::oid::Oid;
use crate::repo::Repo;

/// Configuration that would change `git grep`'s output, pinned to stock behaviour.
const GREP_CONFIG: &[&str] = &[
    "grep.lineNumber=false",
    "grep.column=false",
    "grep.fullName=false",
    "grep.patternType=basic",
    "grep.extendedRegexp=false",
    "grep.fallbackToNoIndex=false",
    "color.grep=never",
    "color.ui=never",
    "submodule.recurse=false",
];

/// Paths per `git grep` run.
const PATHS_PER_RUN: usize = 100;

/// How [`Repo::grep`] matches and how much it reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrepOptions {
    /// Fold ASCII letters (`-i`).
    pub ignore_case: bool,
    /// Stop once this many files have a match (in the order the paths were given).
    pub max_files: usize,
    /// Report at most this many matching lines per file (`-m`).
    pub max_lines_per_file: usize,
}

impl Default for GrepOptions {
    fn default() -> Self {
        Self {
            ignore_case: false,
            max_files: 100,
            max_lines_per_file: 1000,
        }
    }
}

/// What [`Repo::grep`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grep {
    /// Files with at least one match, in the order their paths were given.
    pub files: Vec<GrepFile>,
    /// A bound cut the search short: more files, or more lines of a file, may match.
    pub truncated: bool,
}

/// One file's matching lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepFile {
    pub path: String,
    /// Ascending by line number.
    pub lines: Vec<GrepLine>,
}

/// A matching line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrepLine {
    /// 1-based.
    pub number: u32,
    /// How many times the phrase occurs in it (non-overlapping, left to right); at least 1.
    pub occurrences: u32,
}

impl Repo {
    /// The lines of `paths` (at `commit`) that contain `phrase`, read from the object store with
    /// `git grep`. Paths that don't exist at `commit` are skipped; an empty phrase (or one with a
    /// line break or NUL, which no line can hold) finds nothing.
    pub fn grep(
        &self,
        commit: &Oid,
        paths: &[String],
        phrase: &str,
        options: &GrepOptions,
    ) -> Result<Grep> {
        let mut found = Grep::default();
        if phrase.is_empty() || phrase.contains(['\n', '\r', '\0']) || options.max_files == 0 {
            return Ok(found);
        }
        let paths: Vec<&String> = paths
            .iter()
            .filter(|path| !path.is_empty() && !path.contains('\0'))
            .collect();
        let mut batches = paths.chunks(PATHS_PER_RUN).peekable();
        while let Some(batch) = batches.next() {
            let mut hits = self.grep_batch(commit, batch, phrase, options)?;
            // git lists files in tree order; report them in the caller's.
            for path in batch {
                let Some(at) = hits.iter().position(|file| &file.path == *path) else {
                    continue;
                };
                let file = hits.swap_remove(at);
                if found.files.len() == options.max_files {
                    found.truncated = true;
                    return Ok(found);
                }
                if file.lines.len() >= options.max_lines_per_file {
                    found.truncated = true;
                }
                found.files.push(file);
            }
            if found.files.len() == options.max_files && batches.peek().is_some() {
                found.truncated = true;
                return Ok(found);
            }
        }
        Ok(found)
    }

    fn grep_batch(
        &self,
        commit: &Oid,
        paths: &[&String],
        phrase: &str,
        options: &GrepOptions,
    ) -> Result<Vec<GrepFile>> {
        let mut args: Vec<String> = Vec::new();
        for setting in GREP_CONFIG {
            args.push("-c".into());
            args.push((*setting).into());
        }
        // Paths are file names, never patterns.
        args.push("--literal-pathspecs".into());
        args.extend(
            [
                "grep",
                "--no-color",
                "--no-column",
                "--no-textconv",
                "--no-recurse-submodules",
                "--line-number",
                "--null",
                "-I",
                "--fixed-strings",
            ]
            .map(String::from),
        );
        if options.ignore_case {
            args.push("--ignore-case".into());
        }
        args.push(format!("--max-count={}", options.max_lines_per_file.max(1)));
        // `-e`, so a phrase starting with `-` stays a phrase.
        args.push("-e".into());
        args.push(phrase.to_owned());
        args.push(commit.to_string());
        args.push("--".into());
        args.extend(paths.iter().map(|path| (*path).clone()));

        let (output, command) = self.git().output(self.git_dir(), &args, None)?;
        match output.status.code() {
            Some(0) => parse_grep(&output.stdout, commit, phrase, options.ignore_case),
            // No line matched.
            Some(1) => Ok(Vec::new()),
            _ => Err(crate::command::command_error(command, &output)),
        }
    }
}

/// How [`Repo::grep_tree`] matches and how much it reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeGrepOptions {
    /// Fold ASCII letters (`-i`).
    pub ignore_case: bool,
    /// Report at most this many matching lines per file (`-m`).
    pub max_lines_per_file: usize,
    /// Report at most this many matching lines in all.
    pub max_lines: usize,
}

/// What [`Repo::grep_tree`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeGrep {
    /// In git's (tree) order, by line number within a file.
    pub lines: Vec<TreeGrepLine>,
    /// A bound cut the search short: more lines may match.
    pub truncated: bool,
}

/// A matching line and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeGrepLine {
    pub path: String,
    /// 1-based.
    pub number: u32,
    /// The line, without its newline (invalid UTF-8 replaced, cut at [`MAX_LINE_TEXT`] chars).
    pub text: String,
}

/// Characters of a matching line's text kept by [`Repo::grep_tree`].
pub const MAX_LINE_TEXT: usize = 400;

impl Repo {
    /// The lines of every file in `commit`'s tree that contain `phrase` (a plain substring;
    /// binary files skipped), with their text, read from the object store with `git grep`. An
    /// empty phrase (or one with a line break or NUL) finds nothing.
    pub fn grep_tree(
        &self,
        commit: &Oid,
        phrase: &str,
        options: &TreeGrepOptions,
    ) -> Result<TreeGrep> {
        let mut found = TreeGrep::default();
        if phrase.is_empty() || phrase.contains(['\n', '\r', '\0']) || options.max_lines == 0 {
            return Ok(found);
        }
        let mut args: Vec<String> = Vec::new();
        for setting in GREP_CONFIG {
            args.push("-c".into());
            args.push((*setting).into());
        }
        args.extend(
            [
                "grep",
                "--no-color",
                "--no-column",
                "--no-textconv",
                "--no-recurse-submodules",
                "--line-number",
                "--null",
                "-I",
                "--fixed-strings",
            ]
            .map(String::from),
        );
        if options.ignore_case {
            args.push("--ignore-case".into());
        }
        args.push(format!("--max-count={}", options.max_lines_per_file.max(1)));
        args.push("-e".into());
        args.push(phrase.to_owned());
        args.push(commit.to_string());
        let (output, command) = self.git().output(self.git_dir(), &args, None)?;
        match output.status.code() {
            Some(0) => {}
            Some(1) => return Ok(found),
            _ => return Err(crate::command::command_error(command, &output)),
        }
        let prefix = format!("{commit}:");
        let mut rest: &[u8] = &output.stdout;
        while !rest.is_empty() {
            let bad = || Error::Parse(format!("git grep: {:?}", String::from_utf8_lossy(rest)));
            let after_prefix = rest.strip_prefix(prefix.as_bytes()).ok_or_else(bad)?;
            let (path, after_path) = split_once(after_prefix, 0).ok_or_else(bad)?;
            let (number, after_number) = split_once(after_path, 0).ok_or_else(bad)?;
            let (text, after_text) = split_once(after_number, b'\n').unwrap_or((after_number, &[]));
            let number = std::str::from_utf8(number)
                .ok()
                .and_then(|n| n.parse::<u32>().ok())
                .ok_or_else(bad)?;
            if found.lines.len() == options.max_lines {
                found.truncated = true;
                break;
            }
            let text = String::from_utf8_lossy(text);
            found.lines.push(TreeGrepLine {
                path: String::from_utf8_lossy(path).into_owned(),
                number,
                text: text.chars().take(MAX_LINE_TEXT).collect(),
            });
            rest = after_text;
        }
        Ok(found)
    }
}

/// `git grep --null --line-number <commit>` output: `<commit>:<path>\0<line>\0<text>\n` per
/// matching line, grouped by file.
fn parse_grep(out: &[u8], commit: &Oid, phrase: &str, ignore_case: bool) -> Result<Vec<GrepFile>> {
    let prefix = format!("{commit}:");
    let mut files: Vec<GrepFile> = Vec::new();
    let mut rest = out;
    while !rest.is_empty() {
        let bad = || Error::Parse(format!("git grep: {:?}", String::from_utf8_lossy(rest)));
        let after_prefix = rest.strip_prefix(prefix.as_bytes()).ok_or_else(bad)?;
        let (path, after_path) = split_once(after_prefix, 0).ok_or_else(bad)?;
        let (number, after_number) = split_once(after_path, 0).ok_or_else(bad)?;
        let (text, after_text) = split_once(after_number, b'\n').unwrap_or((after_number, &[]));
        let number = std::str::from_utf8(number)
            .ok()
            .and_then(|n| n.parse::<u32>().ok())
            .ok_or_else(bad)?;
        let path = String::from_utf8_lossy(path).into_owned();
        let line = GrepLine {
            number,
            occurrences: count_occurrences(text, phrase.as_bytes(), ignore_case).max(1),
        };
        match files.last_mut() {
            Some(file) if file.path == path => file.lines.push(line),
            _ => files.push(GrepFile {
                path,
                lines: vec![line],
            }),
        }
        rest = after_text;
    }
    Ok(files)
}

fn split_once(bytes: &[u8], separator: u8) -> Option<(&[u8], &[u8])> {
    let at = bytes.iter().position(|b| *b == separator)?;
    Some((&bytes[..at], &bytes[at + 1..]))
}

/// How many times `phrase` occurs in `text`, non-overlapping, left to right; with `ignore_case`,
/// ASCII letters fold (as `git grep -i` does under `LC_ALL=C`).
pub fn count_occurrences(text: &[u8], phrase: &[u8], ignore_case: bool) -> u32 {
    if phrase.is_empty() || phrase.len() > text.len() {
        return 0;
    }
    let same = |a: u8, b: u8| {
        if ignore_case {
            a.eq_ignore_ascii_case(&b)
        } else {
            a == b
        }
    };
    let mut count = 0;
    let mut at = 0;
    while at + phrase.len() <= text.len() {
        if text[at..at + phrase.len()]
            .iter()
            .zip(phrase)
            .all(|(a, b)| same(*a, *b))
        {
            count += 1;
            at += phrase.len();
        } else {
            at += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_occurrences_without_overlap() {
        assert_eq!(count_occurrences(b"aaaa", b"aa", false), 2);
        assert_eq!(count_occurrences(b"Hello hello HELLO", b"hello", true), 3);
        assert_eq!(count_occurrences(b"Hello hello HELLO", b"hello", false), 1);
        assert_eq!(count_occurrences(b"short", b"longer phrase", true), 0);
        assert_eq!(count_occurrences(b"anything", b"", true), 0);
        // Only ASCII folds.
        assert_eq!(
            count_occurrences("Ärger ärger".as_bytes(), "ärger".as_bytes(), true),
            1
        );
    }

    #[test]
    fn parses_null_separated_output() {
        let commit = Oid::new(&"a".repeat(40)).unwrap();
        let out = format!(
            "{c}:src/a b.py\x0012\x00Foo foo\n{c}:src/a b.py\x0030\x00foo\n{c}:x:y\x001\x00 FOO\n",
            c = commit
        );
        let files = parse_grep(out.as_bytes(), &commit, "foo", true).unwrap();
        assert_eq!(
            files,
            vec![
                GrepFile {
                    path: "src/a b.py".into(),
                    lines: vec![
                        GrepLine {
                            number: 12,
                            occurrences: 2
                        },
                        GrepLine {
                            number: 30,
                            occurrences: 1
                        },
                    ],
                },
                GrepFile {
                    path: "x:y".into(),
                    lines: vec![GrepLine {
                        number: 1,
                        occurrences: 1
                    }],
                },
            ]
        );
        assert!(parse_grep(b"garbage", &commit, "foo", true).is_err());
    }
}
