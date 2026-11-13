//! Conversation tables: `conversation_reviews`, `conversation_comments`, `conversation_fetches`
//! (migration 0007) plus the description cached in `pull_request_details`.

use reviewer_github::{Author, ConversationComment, Review, ReviewState};
use rusqlite::{Connection, OptionalExtension, params};

use super::{ConversationItem, ItemKind};
use crate::error::Result;
use crate::registry::RepositoryId;

/// What GitHub said about a PR's conversation (R8 and R9).
pub(crate) struct Fetched {
    pub reviews: Vec<Review>,
    pub comments: Vec<ConversationComment>,
}

fn state_text(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Pending => "PENDING",
        ReviewState::Commented => "COMMENTED",
        ReviewState::Approved => "APPROVED",
        ReviewState::ChangesRequested => "CHANGES_REQUESTED",
        ReviewState::Dismissed => "DISMISSED",
    }
}

fn login(author: &Option<Author>) -> (Option<&str>, bool) {
    (
        author.as_ref().map(|a| a.login.as_str()),
        author.as_ref().is_some_and(|a| a.is_bot),
    )
}

/// The row id of a followed PR.
pub(crate) fn followed_pr_id(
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

/// Replaces the stored conversation of a followed PR, all or nothing.
pub(crate) fn save(
    conn: &mut Connection,
    followed_pr_id: i64,
    fetched: &Fetched,
    now: &str,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM conversation_reviews WHERE followed_pr_id = ?1",
        [followed_pr_id],
    )?;
    tx.execute(
        "DELETE FROM conversation_comments WHERE followed_pr_id = ?1",
        [followed_pr_id],
    )?;
    for review in &fetched.reviews {
        let (author, bot) = login(&review.author);
        tx.execute(
            "INSERT OR REPLACE INTO conversation_reviews
                 (followed_pr_id, id, author_login, author_is_bot, state, body, at, url,
                  reactions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                followed_pr_id,
                review.id,
                author,
                bot,
                state_text(review.state),
                review.body,
                review.submitted_at.as_ref().unwrap_or(&review.created_at),
                review.url,
                reactions_json(&review.reactions)?,
            ],
        )?;
    }
    for comment in &fetched.comments {
        let (author, bot) = login(&comment.author);
        tx.execute(
            "INSERT OR REPLACE INTO conversation_comments
                 (followed_pr_id, id, author_login, author_is_bot, body, at, url, reactions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                followed_pr_id,
                comment.id,
                author,
                bot,
                comment.body,
                comment.created_at,
                comment.url,
                reactions_json(&comment.reactions)?,
            ],
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO conversation_fetches (followed_pr_id, fetched_at)
         VALUES (?1, ?2)",
        params![followed_pr_id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// The cached conversation of a followed PR: items (unsorted) and when they were fetched.
/// `None` when the PR isn't followed.
pub(super) fn load(
    conn: &Connection,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<(Vec<ConversationItem>, Option<String>)>> {
    let Some(followed_pr_id) = followed_pr_id(conn, repository_id, number)? else {
        return Ok(None);
    };
    let mut items = conn
        .query_row(
            "SELECT body, author_login, author_is_bot, created_at, url
               FROM pull_request_details WHERE followed_pr_id = ?1",
            [followed_pr_id],
            |row| {
                Ok(ConversationItem {
                    kind: ItemKind::Description,
                    id: "description".into(),
                    author: row.get(1)?,
                    is_bot: row.get(2)?,
                    state: None,
                    body: row.get(0)?,
                    at: row.get(3)?,
                    url: row.get(4)?,
                    reactions: Vec::new(),
                })
            },
        )
        .optional()?
        .into_iter()
        .collect::<Vec<_>>();

    let mut stmt = conn.prepare(
        "SELECT id, author_login, author_is_bot, state, body, at, url, reactions
           FROM conversation_reviews WHERE followed_pr_id = ?1",
    )?;
    let reviews = stmt.query_map([followed_pr_id], |row| {
        Ok(ConversationItem {
            kind: ItemKind::Review,
            id: row.get(0)?,
            author: row.get(1)?,
            is_bot: row.get(2)?,
            state: Some(row.get(3)?),
            body: row.get(4)?,
            at: row.get(5)?,
            url: row.get(6)?,
            reactions: crate::reactions::from_column(row.get(7)?),
        })
    })?;
    for review in reviews {
        items.push(review?);
    }
    let mut stmt = conn.prepare(
        "SELECT id, author_login, author_is_bot, body, at, url, reactions
           FROM conversation_comments WHERE followed_pr_id = ?1",
    )?;
    let comments = stmt.query_map([followed_pr_id], |row| {
        Ok(ConversationItem {
            kind: ItemKind::Comment,
            id: row.get(0)?,
            author: row.get(1)?,
            is_bot: row.get(2)?,
            state: None,
            body: row.get(3)?,
            at: row.get(4)?,
            url: row.get(5)?,
            reactions: crate::reactions::from_column(row.get(6)?),
        })
    })?;
    for comment in comments {
        items.push(comment?);
    }
    let fetched_at = conn
        .query_row(
            "SELECT fetched_at FROM conversation_fetches WHERE followed_pr_id = ?1",
            [followed_pr_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(Some((items, fetched_at)))
}

fn reactions_json(reactions: &[reviewer_github::Reaction]) -> rusqlite::Result<String> {
    serde_json::to_string(reactions)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}
