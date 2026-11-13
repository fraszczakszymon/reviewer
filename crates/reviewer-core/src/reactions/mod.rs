//! Reactions (catalog R7–R9 read them, W10 writes them): the emoji people left under review
//! comments, reviews and conversation comments, and yours. They come with the cached threads and
//! conversation; reacting (or taking a reaction back) needs GitHub, is audited, and updates the
//! cache so the new state shows offline too.

use reviewer_github::{ReactionContent, ReviewThread, SetReaction};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Core;
use crate::audit;
use crate::error::Result;
use crate::github::github_failure;
use crate::registry::RepositoryId;

/// One kind of reaction on a comment: how many left it, and whether you did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    /// GitHub's name: `THUMBS_UP`, `THUMBS_DOWN`, `LAUGH`, `HOORAY`, `CONFUSED`, `HEART`,
    /// `ROCKET`, `EYES`.
    pub content: ReactionContent,
    pub count: u64,
    pub viewer_reacted: bool,
}

pub(crate) fn reactions_of(list: &[reviewer_github::Reaction]) -> Vec<Reaction> {
    list.iter()
        .map(|reaction| Reaction {
            content: reaction.content,
            count: reaction.count,
            viewer_reacted: reaction.viewer_reacted,
        })
        .collect()
}

impl Core {
    /// Reacts to a comment (a review comment, a review or a conversation comment) of PR
    /// `number`, or (`reacted` false) takes your reaction back. Returns its reactions afterwards.
    pub fn set_reaction(
        &self,
        repository_id: RepositoryId,
        number: u64,
        subject_id: &str,
        content: ReactionContent,
        reacted: bool,
    ) -> Result<Vec<Reaction>> {
        self.ensure_writable()?;
        let repository = self.repository(repository_id)?;
        let action = format!(
            "{} on #{number}",
            if reacted {
                "react"
            } else {
                "take back a reaction"
            }
        );
        let result = {
            let _audit = audit::scope(&repository.full_name, number);
            self.github
                .set_reaction(&SetReaction {
                    subject_id: subject_id.to_owned(),
                    content,
                    reacted,
                })
                .map_err(|error| github_failure(&action, &error))?
        };
        self.store.with(|conn| {
            save(
                conn,
                repository_id,
                number,
                &result.subject_id,
                &result.reactions,
            )
        })?;
        Ok(reactions_of(&result.reactions))
    }
}

/// Stores a comment's reactions wherever the PR's cache holds it (conversation reviews and
/// comments, thread comments).
fn save(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
    subject_id: &str,
    reactions: &[reviewer_github::Reaction],
) -> Result<()> {
    let Some(followed_pr_id): Option<i64> = conn
        .query_row(
            "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
            params![repository_id.0, number as i64],
            |row| row.get(0),
        )
        .optional()?
    else {
        return Ok(());
    };
    let json = serde_json::to_string(reactions)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    for table in ["conversation_reviews", "conversation_comments"] {
        conn.execute(
            &format!("UPDATE {table} SET reactions = ?1 WHERE followed_pr_id = ?2 AND id = ?3"),
            params![json, followed_pr_id, subject_id],
        )?;
    }
    let mut stmt =
        conn.prepare("SELECT id, thread FROM review_threads WHERE followed_pr_id = ?1")?;
    let threads = stmt
        .query_map([followed_pr_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, json_thread) in threads {
        let Ok(mut thread) = serde_json::from_str::<ReviewThread>(&json_thread) else {
            continue;
        };
        let Some(comment) = thread.comments.iter_mut().find(|c| c.id == subject_id) else {
            continue;
        };
        comment.reactions = reactions.to_vec();
        let updated = serde_json::to_string(&thread)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        conn.execute(
            "UPDATE review_threads SET thread = ?1 WHERE followed_pr_id = ?2 AND id = ?3",
            params![updated, followed_pr_id, id],
        )?;
    }
    Ok(())
}

/// A stored reactions column (`'[]'` when there are none, or it can't be read).
pub(crate) fn from_column(json: Option<String>) -> Vec<Reaction> {
    json.and_then(|json| serde_json::from_str::<Vec<reviewer_github::Reaction>>(&json).ok())
        .map(|list| reactions_of(&list))
        .unwrap_or_default()
}
