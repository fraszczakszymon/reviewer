//! The `outbox_items` table (migrations 0015, 0028): one row per queued item, owned by its
//! followed PR. Also reads the caches the outbox leans on: review threads (migration 0012) for
//! what an item replies to, the comments and reviews reactions are queued on, and the comment ids
//! already on GitHub, so a write whose answer was lost is recognised rather than repeated.

use std::collections::{HashMap, HashSet};

use reviewer_github::{ReactionContent, ReviewThread};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{
    OutboxItemId, OutboxKind, PullRequestOutbox, ReactionSubject, ReactionSubjectKind, ThreadAction,
};
use crate::error::Result;
use crate::follow::PrState;
use crate::registry::RepositoryId;

/// Which items to load.
pub(super) enum Filter {
    All,
    PullRequest(RepositoryId, u64),
    Item(OutboxItemId),
}

/// An item as stored, before the UI's context (the thread it's about) is filled in.
pub(super) struct Stored {
    pub id: OutboxItemId,
    pub followed_pr_id: i64,
    pub repository_id: RepositoryId,
    pub number: u64,
    pub kind: OutboxKind,
    pub thread_id: Option<String>,
    pub body: Option<String>,
    pub action: Option<ThreadAction>,
    pub subject_id: Option<String>,
    pub reaction: Option<ReactionContent>,
    pub reacted: Option<bool>,
    pub created_at: String,
    pub updated_at: String,
}

/// What a new or edited row holds.
pub(super) struct NewRow<'a> {
    pub kind: OutboxKind,
    pub thread_id: Option<&'a str>,
    pub body: Option<&'a str>,
    pub action: Option<ThreadAction>,
    /// A reaction: what it's on, the emoji, and whether it adds yours or takes it back.
    pub reaction: Option<(&'a str, ReactionContent, bool)>,
}

fn kind_text(kind: OutboxKind) -> &'static str {
    match kind {
        OutboxKind::Reply => "reply",
        OutboxKind::ResolveAction => "resolve_action",
        OutboxKind::Comment => "comment",
        OutboxKind::Reaction => "reaction",
    }
}

/// GitHub's name for a reaction, as stored (`HEART`).
fn reaction_text(content: ReactionContent) -> &'static str {
    match content {
        ReactionContent::ThumbsUp => "THUMBS_UP",
        ReactionContent::ThumbsDown => "THUMBS_DOWN",
        ReactionContent::Laugh => "LAUGH",
        ReactionContent::Hooray => "HOORAY",
        ReactionContent::Confused => "CONFUSED",
        ReactionContent::Heart => "HEART",
        ReactionContent::Rocket => "ROCKET",
        ReactionContent::Eyes => "EYES",
    }
}

fn reaction_of(text: &str) -> Option<ReactionContent> {
    Some(match text {
        "THUMBS_UP" => ReactionContent::ThumbsUp,
        "THUMBS_DOWN" => ReactionContent::ThumbsDown,
        "LAUGH" => ReactionContent::Laugh,
        "HOORAY" => ReactionContent::Hooray,
        "CONFUSED" => ReactionContent::Confused,
        "HEART" => ReactionContent::Heart,
        "ROCKET" => ReactionContent::Rocket,
        "EYES" => ReactionContent::Eyes,
        _ => return None,
    })
}

fn action_text(action: ThreadAction) -> &'static str {
    match action {
        ThreadAction::Resolve => "resolve",
        ThreadAction::Unresolve => "unresolve",
    }
}

/// The row id of a followed PR.
pub(super) fn followed_pr_id(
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

/// Stores a new item and returns its id.
pub(super) fn insert(
    conn: &Connection,
    followed_pr_id: i64,
    row: &NewRow<'_>,
) -> Result<OutboxItemId> {
    let (subject_id, reaction, reacted) = match row.reaction {
        Some((subject_id, content, reacted)) => (
            Some(subject_id),
            Some(reaction_text(content)),
            Some(reacted),
        ),
        None => (None, None, None),
    };
    conn.execute(
        "INSERT INTO outbox_items
             (followed_pr_id, kind, thread_id, body, action, subject_id, reaction, reacted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            followed_pr_id,
            kind_text(row.kind),
            row.thread_id,
            row.body,
            row.action.map(action_text),
            subject_id,
            reaction,
            reacted,
        ],
    )?;
    Ok(OutboxItemId(conn.last_insert_rowid()))
}

/// The reaction queued on `subject_id` with `content` (one per comment and emoji): its id and
/// whether it adds yours.
pub(super) fn queued_reaction(
    conn: &Connection,
    followed_pr_id: i64,
    subject_id: &str,
    content: ReactionContent,
) -> Result<Option<(OutboxItemId, bool)>> {
    Ok(conn
        .query_row(
            "SELECT id, reacted FROM outbox_items
              WHERE followed_pr_id = ?1 AND kind = 'reaction' AND subject_id = ?2
                AND reaction = ?3
              ORDER BY id LIMIT 1",
            params![followed_pr_id, subject_id, reaction_text(content)],
            |row| Ok((OutboxItemId(row.get(0)?), row.get(1)?)),
        )
        .optional()?)
}

/// Points a queued reaction at adding (or taking back) yours.
pub(super) fn set_reacted(conn: &Connection, id: OutboxItemId, reacted: bool) -> Result<()> {
    conn.execute(
        "UPDATE outbox_items
            SET reacted = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
          WHERE id = ?1 AND kind = 'reaction'",
        params![id.0, reacted],
    )?;
    Ok(())
}

/// Every reaction queued on a followed PR, by what it's on: the emoji and whether it adds yours,
/// oldest first.
pub(crate) fn queued_reactions(
    conn: &Connection,
    followed_pr_id: i64,
) -> Result<HashMap<String, Vec<(ReactionContent, bool)>>> {
    let mut stmt = conn.prepare(
        "SELECT subject_id, reaction, reacted FROM outbox_items
          WHERE followed_pr_id = ?1 AND kind = 'reaction'
          ORDER BY id",
    )?;
    let rows = stmt.query_map([followed_pr_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, bool>(2)?,
        ))
    })?;
    let mut out: HashMap<String, Vec<(ReactionContent, bool)>> = HashMap::new();
    for row in rows {
        let (subject, reaction, reacted) = row?;
        if let Some(content) = reaction_of(&reaction) {
            out.entry(subject).or_default().push((content, reacted));
        }
    }
    Ok(out)
}

/// A comment or review of the PR as last synced, for a reaction queued on it: who wrote it, what
/// it says, and its thread (thread comments). `None` when the cache doesn't hold it.
pub(super) fn reaction_subject(
    conn: &Connection,
    followed_pr_id: i64,
    threads: &HashMap<String, ReviewThread>,
    subject_id: &str,
) -> Result<Option<ReactionSubject>> {
    for (table, kind) in [
        ("conversation_reviews", ReactionSubjectKind::Review),
        ("conversation_comments", ReactionSubjectKind::Comment),
    ] {
        let found = conn
            .query_row(
                &format!(
                    "SELECT author_login, body FROM {table} WHERE followed_pr_id = ?1 AND id = ?2"
                ),
                params![followed_pr_id, subject_id],
                |row| {
                    Ok(ReactionSubject {
                        kind,
                        author: row.get(0)?,
                        body: row.get(1)?,
                        thread: None,
                    })
                },
            )
            .optional()?;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(threads.values().find_map(|thread| {
        thread
            .comments
            .iter()
            .find(|comment| comment.id == subject_id)
            .map(|comment| ReactionSubject {
                kind: ReactionSubjectKind::ThreadComment,
                author: comment.author.as_ref().map(|a| a.login.clone()),
                body: comment.body.clone(),
                thread: Some(super::outbox_thread(thread)),
            })
    }))
}

/// Points the resolve action already queued on a thread (on its own, not after a reply) at
/// `action`; its id, or `None` if there was none.
pub(super) fn replace_action(
    conn: &Connection,
    followed_pr_id: i64,
    thread_id: &str,
    action: ThreadAction,
) -> Result<Option<OutboxItemId>> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM outbox_items
              WHERE followed_pr_id = ?1 AND kind = 'resolve_action' AND thread_id = ?2
              ORDER BY id LIMIT 1",
            params![followed_pr_id, thread_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(id) = existing else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE outbox_items
            SET action = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
          WHERE id = ?1",
        params![id, action_text(action)],
    )?;
    Ok(Some(OutboxItemId(id)))
}

/// Replaces an item's text and action; false if there's no such item.
pub(super) fn update(
    conn: &Connection,
    id: OutboxItemId,
    body: Option<&str>,
    action: Option<ThreadAction>,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE outbox_items
            SET body = ?2, action = ?3, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
          WHERE id = ?1",
        params![id.0, body, action.map(action_text)],
    )?;
    Ok(changed > 0)
}

pub(super) fn delete(conn: &Connection, id: OutboxItemId) -> Result<()> {
    conn.execute("DELETE FROM outbox_items WHERE id = ?1", [id.0])?;
    Ok(())
}

/// What became of a sent item.
pub(crate) enum Settled<'a> {
    /// Everything it asked for is on GitHub: it leaves the outbox.
    Sent {
        id: OutboxItemId,
        updated_at: &'a str,
    },
    /// Its reply is on GitHub but its resolve action isn't: only the action stays.
    ActionLeft {
        id: OutboxItemId,
        updated_at: &'a str,
    },
}

/// Settles sent items in one transaction, each only if it still reads as it was sent
/// (`updated_at` unchanged): one edited meanwhile stays as it is. Returns how many left the
/// outbox.
pub(super) fn settle(conn: &mut Connection, settled: &[Settled<'_>]) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut removed = 0;
    for item in settled {
        match item {
            Settled::Sent { id, updated_at } => {
                removed += tx.execute(
                    "DELETE FROM outbox_items WHERE id = ?1 AND updated_at = ?2",
                    params![id.0, updated_at],
                )?;
            }
            Settled::ActionLeft { id, updated_at } => {
                tx.execute(
                    "UPDATE outbox_items
                        SET kind = 'resolve_action', body = NULL,
                            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                      WHERE id = ?1 AND updated_at = ?2 AND kind = 'reply' AND action IS NOT NULL",
                    params![id.0, updated_at],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(removed)
}

/// Items matching `filter`, oldest first (the order they are sent in).
pub(super) fn load(conn: &Connection, filter: Filter) -> Result<Vec<Stored>> {
    let (id, repository_id, number) = match filter {
        Filter::All => (None, None, None),
        Filter::PullRequest(repository_id, number) => {
            (None, Some(repository_id.0), Some(number as i64))
        }
        Filter::Item(id) => (Some(id.0), None, None),
    };
    let mut stmt = conn.prepare(
        "SELECT o.id, o.followed_pr_id, f.repository_id, f.number, o.kind, o.thread_id, o.body,
                o.action, o.created_at, o.updated_at, o.subject_id, o.reaction, o.reacted
           FROM outbox_items o
           JOIN followed_pull_requests f ON f.id = o.followed_pr_id
          WHERE (?1 IS NULL OR o.id = ?1)
            AND (?2 IS NULL OR (f.repository_id = ?2 AND f.number = ?3))
          ORDER BY o.id",
    )?;
    let rows = stmt.query_map(params![id, repository_id, number], stored)?;
    rows.map(|row| Ok(row?)).collect()
}

fn stored(row: &Row<'_>) -> rusqlite::Result<Stored> {
    let kind: String = row.get(4)?;
    let action: Option<String> = row.get(7)?;
    let reaction: Option<String> = row.get(11)?;
    Ok(Stored {
        id: OutboxItemId(row.get(0)?),
        followed_pr_id: row.get(1)?,
        repository_id: RepositoryId(row.get(2)?),
        number: row.get::<_, i64>(3)? as u64,
        kind: match kind.as_str() {
            "reply" => OutboxKind::Reply,
            "resolve_action" => OutboxKind::ResolveAction,
            "reaction" => OutboxKind::Reaction,
            _ => OutboxKind::Comment,
        },
        thread_id: row.get(5)?,
        body: row.get(6)?,
        action: action.map(|action| match action.as_str() {
            "unresolve" => ThreadAction::Unresolve,
            _ => ThreadAction::Resolve,
        }),
        subject_id: row.get(10)?,
        reaction: reaction.as_deref().and_then(reaction_of),
        reacted: row.get(12)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

/// The cached review threads of a followed PR (as R7 last reported them), by node id. A row
/// that no longer decodes is left out.
pub(super) fn cached_threads(
    conn: &Connection,
    followed_pr_id: i64,
) -> Result<HashMap<String, ReviewThread>> {
    let mut stmt = conn.prepare("SELECT thread FROM review_threads WHERE followed_pr_id = ?1")?;
    let rows = stmt.query_map([followed_pr_id], |row| row.get::<_, String>(0))?;
    let mut out = HashMap::new();
    for json in rows {
        if let Ok(thread) = serde_json::from_str::<ReviewThread>(&json?) {
            out.insert(thread.id.clone(), thread);
        }
    }
    Ok(out)
}

/// The ids of the PR's thread comments and conversation comments as last synced: comments
/// already on GitHub, so none of them is taken for a write whose answer was lost.
pub(super) fn known_comment_ids(conn: &Connection, followed_pr_id: i64) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM review_thread_comments WHERE followed_pr_id = ?1
         UNION
         SELECT id FROM conversation_comments WHERE followed_pr_id = ?1",
    )?;
    let ids = stmt.query_map([followed_pr_id], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Every followed PR with queued items, with what the outbox list shows about it (items not
/// filled in), in repository (`owner/repo`) order, then by number.
pub(super) fn pull_requests_with_items(conn: &Connection) -> Result<Vec<PullRequestOutbox>> {
    let mut stmt = conn.prepare(
        "SELECT f.repository_id, rp.owner, rp.name, f.number, d.title, d.state
           FROM followed_pull_requests f
           JOIN repositories rp ON rp.id = f.repository_id
           JOIN pull_request_details d ON d.followed_pr_id = f.id
          WHERE EXISTS (SELECT 1 FROM outbox_items o WHERE o.followed_pr_id = f.id)
          ORDER BY rp.owner, rp.name, f.number",
    )?;
    let rows = stmt.query_map([], |row| {
        let owner: String = row.get(1)?;
        let name: String = row.get(2)?;
        let state: String = row.get(5)?;
        Ok(PullRequestOutbox {
            repository_id: RepositoryId(row.get(0)?),
            repository: format!("{owner}/{name}"),
            number: row.get::<_, i64>(3)? as u64,
            title: row.get(4)?,
            state: match state.as_str() {
                "MERGED" => PrState::Merged,
                "CLOSED" => PrState::Closed,
                _ => PrState::Open,
            },
            items: Vec::new(),
        })
    })?;
    rows.map(|row| Ok(row?)).collect()
}
