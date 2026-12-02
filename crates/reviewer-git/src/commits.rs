//! The commits of a range (`git log from..to`), for a PR's Commits tab, and the commits of a
//! local branch, pushed or not.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::oid::Oid;
use crate::repo::Repo;

/// Fields per commit in the `git log` format below.
const FIELDS: usize = 8;
/// Hash, parents, author name, email, author date, committer date, subject and body, NUL-separated
/// (`-z` ends each record with a NUL too). Dates are strict ISO 8601.
const FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%aI%x00%cI%x00%s%x00%b";

/// One commit, as a log lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub oid: Oid,
    /// More than one for a merge commit.
    pub parents: Vec<Oid>,
    pub author_name: String,
    pub author_email: String,
    /// Strict ISO 8601 in the author's time zone (`Z` for UTC).
    pub authored_at: String,
    /// Strict ISO 8601 in the committer's time zone (`Z` for UTC).
    pub committed_at: String,
    /// The first paragraph of the message, joined into one line.
    pub subject: String,
    /// The rest of the message, without trailing blank lines; empty when there is none.
    pub body: String,
}

/// A commit of a local branch, as [`Repo::branch_commits`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchCommit {
    pub commit: CommitInfo,
    /// GitHub has it as far as the clone knows; false: it was never pushed.
    pub pushed: bool,
}

impl Repo {
    /// The commits reachable from `to` but not from `from` (`git log
    /// from..to`), oldest first like GitHub's Commits tab. For a revision pass
    /// its merge base and head. Local objects only; nothing is fetched.
    pub fn commits_between(&self, from: &Oid, to: &Oid) -> Result<Vec<CommitInfo>> {
        let range = format!("{from}..{to}");
        let out = self.git_bytes(&[
            "-c",
            "log.showSignature=false",
            "-c",
            "i18n.logOutputEncoding=UTF-8",
            "log",
            "-z",
            "--no-color",
            "--no-mailmap",
            "--topo-order",
            "--reverse",
            "--encoding=UTF-8",
            FORMAT,
            &range,
            "--",
        ])?;
        parse_log(&out)
    }

    /// The commits reachable from any of `tips` (a local branch, a newer revision's head) but not
    /// from any of `hidden` (say, the base branch, or a revision's head), oldest first like
    /// [`Repo::commits_between`], each once, with whether GitHub has it as far as this clone
    /// knows: on a remote-tracking branch (a `git push` updates those) or under one of Reviewer's
    /// refs (`refs/reviewer/`: every PR head and revision it fetched). Local objects only;
    /// nothing is fetched.
    pub fn branch_commits(&self, tips: &[Oid], hidden: &[Oid]) -> Result<Vec<BranchCommit>> {
        if tips.is_empty() {
            return Ok(Vec::new());
        }
        // Object ids only (never options), so no `--end-of-options`: it would make `--not`,
        // `--remotes` and `--glob` revisions too.
        let mut log = vec![
            "-c",
            "log.showSignature=false",
            "-c",
            "i18n.logOutputEncoding=UTF-8",
            "log",
            "-z",
            "--no-color",
            "--no-mailmap",
            "--topo-order",
            "--reverse",
            "--encoding=UTF-8",
            FORMAT,
        ];
        log.extend(tips.iter().map(Oid::as_str));
        log.push("--not");
        log.extend(hidden.iter().map(Oid::as_str));
        log.push("--");
        let commits = parse_log(&self.git_bytes(&log)?)?;
        if commits.is_empty() {
            return Ok(Vec::new());
        }
        // Those no remote has: `git rev-list tips… --not --remotes --glob=refs/reviewer/* hidden…`.
        let mut never = vec!["rev-list"];
        never.extend(tips.iter().map(Oid::as_str));
        never.extend(["--not", "--remotes", "--glob=refs/reviewer/*"]);
        never.extend(hidden.iter().map(Oid::as_str));
        never.push("--");
        let never_pushed: HashSet<String> = self
            .git_text(&never)?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        Ok(commits
            .into_iter()
            .map(|commit| BranchCommit {
                pushed: !never_pushed.contains(commit.oid.as_str()),
                commit,
            })
            .collect())
    }
}

fn parse_log(out: &[u8]) -> Result<Vec<CommitInfo>> {
    let text = String::from_utf8_lossy(out);
    let mut fields: Vec<&str> = text.split('\0').collect();
    // `-z` terminates the last record too.
    if fields.last().is_some_and(|f| f.trim().is_empty()) {
        fields.pop();
    }
    if !fields.len().is_multiple_of(FIELDS) {
        return Err(Error::Parse(format!(
            "git log printed {} fields, not a multiple of {FIELDS}",
            fields.len()
        )));
    }
    fields
        .chunks(FIELDS)
        .map(|record| {
            let [
                oid,
                parents,
                name,
                email,
                authored,
                committed,
                subject,
                body,
            ] = record
            else {
                return Err(Error::Parse("git log record".into()));
            };
            Ok(CommitInfo {
                // Records after the first start with the newline git prints between them.
                oid: Oid::new(oid.trim())?,
                parents: parents
                    .split_whitespace()
                    .map(Oid::new)
                    .collect::<Result<_>>()?,
                author_name: (*name).to_owned(),
                author_email: (*email).to_owned(),
                authored_at: (*authored).to_owned(),
                committed_at: (*committed).to_owned(),
                subject: (*subject).to_owned(),
                body: body.trim_end().to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_separated_records() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let out = format!(
            "{a}\0{b}\0Ann\0ann@x.invalid\02023-11-14T22:13:20+00:00\02023-11-14T22:13:20+00:00\0Add x\0Why:\n\nbecause\n\n\0\
             \n{b}\0\0Bob\0bob@x.invalid\02023-11-15T00:00:00+01:00\02023-11-15T00:00:00+01:00\0Root\0\0"
        );
        let commits = parse_log(out.as_bytes()).unwrap();
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].oid.as_str(), a);
        assert_eq!(commits[0].parents.len(), 1);
        assert_eq!(commits[0].subject, "Add x");
        assert_eq!(commits[0].body, "Why:\n\nbecause");
        assert_eq!(commits[1].oid.as_str(), b);
        assert!(commits[1].parents.is_empty());
        assert_eq!(commits[1].body, "");
        assert!(parse_log(b"").unwrap().is_empty());
        assert!(parse_log(b"x\0y\0").is_err());
    }
}
