//! Reactions (catalog R7–R9 read them, W10 writes them; spec: user story 209): the emoji people
//! left under review comments, reviews and conversation comments, and yours. They come with the
//! cached threads and conversation.
//!
//! Reacting (or taking a reaction back) goes through the outbox like a reply or a comment
//! ([`Core::queue_reaction`]; see [`crate::outbox`]): it is queued on this machine, offline too,
//! and goes out with the next review or "Send now". Until then the conversation and threads show
//! it applied to GitHub's counts as last synced, marked [`Reaction::pending`]; toggling it back
//! before it's sent just drops it. Sending (W10) is audited and caches the comment's reactions as
//! GitHub returns them.

use std::collections::HashMap;

use reviewer_github::{ReactionContent, Reactions, ReviewThread};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Core;
use crate::error::{CoreError, Result};
use crate::outbox;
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
    /// Your part of it is queued in the outbox, not on GitHub yet: added (`viewer_reacted`) or
    /// taken back.
    pub pending: bool,
}

pub(crate) fn reactions_of(list: &[reviewer_github::Reaction]) -> Vec<Reaction> {
    list.iter()
        .map(|reaction| Reaction {
            content: reaction.content,
            count: reaction.count,
            viewer_reacted: reaction.viewer_reacted,
            pending: false,
        })
        .collect()
}

/// Applies your queued reactions (oldest first) to a comment's reactions as last synced: a queued
/// one counts you in (or out), marked pending; a kind nobody's left any more goes.
pub(crate) fn with_queued(reactions: &mut Vec<Reaction>, queued: &[(ReactionContent, bool)]) {
    for &(content, reacted) in queued {
        match reactions.iter().position(|r| r.content == content) {
            Some(at) => {
                let reaction = &mut reactions[at];
                if reaction.viewer_reacted != reacted {
                    reaction.viewer_reacted = reacted;
                    reaction.count = if reacted {
                        reaction.count + 1
                    } else {
                        reaction.count.saturating_sub(1)
                    };
                }
                reaction.pending = true;
                if reaction.count == 0 {
                    reactions.remove(at);
                }
            }
            None if reacted => reactions.push(Reaction {
                content,
                count: 1,
                viewer_reacted: true,
                pending: true,
            }),
            None => {}
        }
    }
}

impl Core {
    /// Reacts to a comment (a review comment, a review or a conversation comment) of followed PR
    /// `number`, or (`reacted` false) takes your reaction back: queued in the outbox (works
    /// offline). Toggling back a reaction that's still queued drops it; asking for what GitHub
    /// already shows (as last synced) queues nothing. Returns the comment's reactions as they
    /// show now, the queued ones applied.
    pub fn queue_reaction(
        &self,
        repository_id: RepositoryId,
        number: u64,
        subject_id: &str,
        content: ReactionContent,
        reacted: bool,
    ) -> Result<Vec<Reaction>> {
        // Followed, and the comment is one of its own as last synced.
        self.reaction_subject(repository_id, number, subject_id)?;
        self.store.with(|conn| {
            let tx = conn.transaction()?;
            let followed_pr_id =
                followed_pr_id(&tx, repository_id, number)?.ok_or(CoreError::NotFollowed {
                    repository_id,
                    number,
                })?;
            let cached = cached(&tx, followed_pr_id, subject_id)?;
            let mine = cached
                .iter()
                .any(|reaction| reaction.content == content && reaction.viewer_reacted);
            outbox::toggle_queued_reaction(
                &tx,
                followed_pr_id,
                subject_id,
                content,
                reacted,
                mine,
            )?;
            let mut shown = reactions_of(&cached);
            let queued = outbox::queued_reactions(&tx, followed_pr_id)?;
            with_queued(
                &mut shown,
                queued.get(subject_id).map_or(&[][..], Vec::as_slice),
            );
            tx.commit()?;
            Ok(shown)
        })
    }

    /// Caches a comment's reactions as W10 returned them.
    pub(crate) fn save_reactions(
        &self,
        repository_id: RepositoryId,
        number: u64,
        reactions: &Reactions,
    ) -> Result<()> {
        self.store.with(|conn| {
            save(
                conn,
                repository_id,
                number,
                &reactions.subject_id,
                &reactions.reactions,
            )
        })
    }

    /// Your queued reactions on a followed PR, by the comment they're on (see [`with_queued`]).
    pub(crate) fn queued_reactions(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<HashMap<String, Vec<(ReactionContent, bool)>>> {
        self.store
            .with(|conn| match followed_pr_id(conn, repository_id, number)? {
                Some(id) => outbox::queued_reactions(conn, id),
                None => Ok(HashMap::new()),
            })
    }
}

fn followed_pr_id(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM followed_pull_requests WHERE repository_id = ?1 AND number = ?2",
            params![repository_id.0, number as i64],
            |row| row.get(0),
        )
        .optional()?)
}

/// A comment's (or review's) reactions as last synced; empty when the cache doesn't hold it.
fn cached(
    conn: &Connection,
    followed_pr_id: i64,
    subject_id: &str,
) -> Result<Vec<reviewer_github::Reaction>> {
    for table in ["conversation_reviews", "conversation_comments"] {
        let json: Option<Option<String>> = conn
            .query_row(
                &format!("SELECT reactions FROM {table} WHERE followed_pr_id = ?1 AND id = ?2"),
                params![followed_pr_id, subject_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(json) = json {
            return Ok(json
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default());
        }
    }
    let mut stmt = conn.prepare("SELECT thread FROM review_threads WHERE followed_pr_id = ?1")?;
    let threads = stmt.query_map([followed_pr_id], |row| row.get::<_, String>(0))?;
    for json in threads {
        let Ok(thread) = serde_json::from_str::<ReviewThread>(&json?) else {
            continue;
        };
        if let Some(comment) = thread.comments.into_iter().find(|c| c.id == subject_id) {
            return Ok(comment.reactions);
        }
    }
    Ok(Vec::new())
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
    let Some(followed_pr_id) = followed_pr_id(conn, repository_id, number)? else {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn reaction(content: ReactionContent, count: u64, viewer: bool, pending: bool) -> Reaction {
        Reaction {
            content,
            count,
            viewer_reacted: viewer,
            pending,
        }
    }

    #[test]
    fn queued_reactions_count_you_in_or_out() {
        use ReactionContent::{Eyes, Heart, ThumbsUp};
        let mut shown = vec![
            reaction(Heart, 2, false, false),
            reaction(ThumbsUp, 1, true, false),
            reaction(Eyes, 3, true, false),
        ];
        with_queued(
            &mut shown,
            &[
                (Heart, true),
                (ThumbsUp, false),
                (Eyes, true),
                (ReactionContent::Rocket, true),
            ],
        );
        assert_eq!(
            shown,
            [
                reaction(Heart, 3, true, true),
                // Nobody's left: it goes.
                reaction(Eyes, 3, true, true),
                reaction(ReactionContent::Rocket, 1, true, true),
            ]
        );
        // Taking back one that isn't there changes nothing.
        let mut none = Vec::new();
        with_queued(&mut none, &[(Heart, false)]);
        assert!(none.is_empty());
    }
}
