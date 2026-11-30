//! People to suggest after `@` in a comment box (spec: user story 228).
//!
//! The PR's participants come first: its author, then everyone who reviewed it or commented on
//! it (in the conversation or in a thread), most recent first. They're read from what the sync
//! stored, so they're there offline and at once. Then, when asked for (`include_assignable`),
//! everyone who can be assigned in the repository (R12, loaded once per session and shared with
//! the assignee menu), by login; when GitHub can't be reached that part is simply left out. You
//! come last, marked, so typing your own name still finds someone.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Core;
use crate::error::Result;
use crate::registry::RepositoryId;

/// Someone to mention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionCandidate {
    pub login: String,
    /// Their profile name, when Reviewer knows it.
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// Opened, reviewed or commented on this PR.
    pub participant: bool,
    /// It's you (listed last).
    pub is_viewer: bool,
}

impl Core {
    /// Who to suggest after `@` in a comment on PR `number` (or on the repository when `None`):
    /// participants first, then (with `include_assignable`, which may ask GitHub) the
    /// repository's assignable users, then you.
    pub fn mention_candidates(
        &self,
        repository_id: RepositoryId,
        number: Option<u64>,
        include_assignable: bool,
    ) -> Result<Vec<MentionCandidate>> {
        let viewer = self.viewer_login()?;
        let viewer_key = viewer.as_ref().map(|login| login.to_lowercase());
        // Best effort: offline (or a token that can't read them) leaves just the participants.
        let assignable = if include_assignable {
            self.assignable(repository_id, false).unwrap_or_default()
        } else {
            Vec::new()
        };
        let known: HashMap<String, (Option<String>, Option<String>)> = assignable
            .iter()
            .map(|user| {
                (
                    user.login.to_lowercase(),
                    (user.name.clone(), user.avatar_url.clone()),
                )
            })
            .collect();

        let mut seen: HashSet<String> = viewer_key.into_iter().collect();
        let mut out = Vec::new();
        let participants = match number {
            Some(number) => self
                .store
                .with(|conn| participants(conn, repository_id, number))?,
            None => Vec::new(),
        };
        for (login, name) in participants {
            if !seen.insert(login.to_lowercase()) {
                continue;
            }
            let (known_name, avatar_url) = known
                .get(&login.to_lowercase())
                .cloned()
                .unwrap_or_default();
            out.push(MentionCandidate {
                name: known_name.or(name),
                avatar_url,
                participant: true,
                is_viewer: false,
                login,
            });
        }
        let mut others: Vec<MentionCandidate> = assignable
            .into_iter()
            .filter(|user| seen.insert(user.login.to_lowercase()))
            .map(|user| MentionCandidate {
                login: user.login,
                name: user.name,
                avatar_url: user.avatar_url,
                participant: false,
                is_viewer: false,
            })
            .collect();
        others.sort_by_key(|candidate| candidate.login.to_lowercase());
        out.extend(others);
        // You, last: mentioning yourself is rare, but your own name should still find someone.
        if let Some(login) = viewer {
            let (name, avatar_url) = known
                .get(&login.to_lowercase())
                .cloned()
                .unwrap_or_default();
            out.push(MentionCandidate {
                login,
                name,
                avatar_url,
                participant: false,
                is_viewer: true,
            });
        }
        Ok(out)
    }
}

/// The PR's author (with their profile name), then everyone who reviewed or commented, most
/// recent first. Empty when the PR isn't followed.
fn participants(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Vec<(String, Option<String>)>> {
    let Some(followed_pr_id): Option<i64> = conn
        .query_row(
            "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
            params![repository_id.0, number as i64],
            |row| row.get(0),
        )
        .optional()?
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let author: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT author_login, author_name FROM pull_request_details WHERE followed_pr_id = ?1",
            params![followed_pr_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((Some(login), name)) = author {
        out.push((login, name));
    }
    let mut statement = conn.prepare(
        "SELECT login FROM (
             SELECT author_login AS login, at FROM conversation_comments WHERE followed_pr_id = ?1
             UNION ALL
             SELECT author_login, at FROM conversation_reviews WHERE followed_pr_id = ?1
             UNION ALL
             SELECT author_login, created_at FROM review_thread_comments WHERE followed_pr_id = ?1
         )
         WHERE login IS NOT NULL
         GROUP BY login COLLATE NOCASE
         ORDER BY MAX(at) DESC, login",
    )?;
    let rows = statement.query_map(params![followed_pr_id], |row| row.get::<_, String>(0))?;
    for login in rows {
        out.push((login?, None));
    }
    Ok(out)
}
