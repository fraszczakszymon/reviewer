//! Versioned schema migrations, tracked in SQLite's `user_version`.
//!
//! To change the schema, append a migration with the next version number and a new SQL file.
//! Never edit or reorder a migration that has shipped. Each one runs in its own transaction
//! together with the version bump, so a failed migration leaves the database untouched.

use rusqlite::Connection;

use crate::error::{CoreError, Result};

struct Migration {
    version: u32,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("migrations/0001_repository_registry.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("migrations/0002_worktrees_from_git.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("migrations/0003_pull_request_lists.sql"),
    },
    Migration {
        version: 4,
        sql: include_str!("migrations/0004_followed_pull_requests.sql"),
    },
    Migration {
        version: 5,
        sql: include_str!("migrations/0005_sync.sql"),
    },
    Migration {
        version: 6,
        sql: include_str!("migrations/0006_conversation.sql"),
    },
    Migration {
        version: 7,
        sql: include_str!("migrations/0007_applied_blocks.sql"),
    },
    Migration {
        version: 8,
        sql: include_str!("migrations/0008_viewer_and_avatars.sql"),
    },
    Migration {
        version: 9,
        sql: include_str!("migrations/0009_repository_settings.sql"),
    },
    Migration {
        version: 10,
        sql: include_str!("migrations/0010_applied_scope.sql"),
    },
    Migration {
        version: 11,
        sql: include_str!("migrations/0011_drafts.sql"),
    },
    Migration {
        version: 12,
        sql: include_str!("migrations/0012_review_threads.sql"),
    },
    Migration {
        version: 13,
        sql: include_str!("migrations/0013_github_audit_log.sql"),
    },
    Migration {
        version: 14,
        sql: include_str!("migrations/0014_draft_triage.sql"),
    },
    Migration {
        version: 15,
        sql: include_str!("migrations/0015_outbox.sql"),
    },
    Migration {
        version: 16,
        sql: include_str!("migrations/0016_layer_rules.sql"),
    },
    Migration {
        version: 17,
        sql: include_str!("migrations/0017_adopted_reviews.sql"),
    },
    Migration {
        version: 18,
        sql: include_str!("migrations/0018_llm.sql"),
    },
    Migration {
        version: 19,
        sql: include_str!("migrations/0019_github_access.sql"),
    },
    Migration {
        version: 20,
        sql: include_str!("migrations/0020_orderings.sql"),
    },
    Migration {
        version: 21,
        sql: include_str!("migrations/0021_test_globs.sql"),
    },
    Migration {
        version: 22,
        sql: include_str!("migrations/0022_review_status.sql"),
    },
    Migration {
        version: 23,
        sql: include_str!("migrations/0023_reactions.sql"),
    },
    Migration {
        version: 24,
        sql: include_str!("migrations/0024_author_name.sql"),
    },
    Migration {
        version: 25,
        sql: include_str!("migrations/0025_attachments.sql"),
    },
    Migration {
        version: 26,
        sql: include_str!("migrations/0026_local_attachments.sql"),
    },
    Migration {
        version: 27,
        sql: include_str!("migrations/0027_symbol_index.sql"),
    },
    Migration {
        version: 28,
        sql: include_str!("migrations/0028_queued_reactions.sql"),
    },
];

pub(super) fn apply(conn: &mut Connection) -> Result<()> {
    let current: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let latest = MIGRATIONS.last().map_or(0, |m| m.version);
    if current > latest {
        return Err(CoreError::DatabaseTooNew {
            found: current,
            supported: latest,
        });
    }
    for migration in MIGRATIONS.iter().filter(|m| m.version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(migration.sql)?;
        tx.pragma_update(None, "user_version", migration.version)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::Value;

    #[test]
    fn versions_are_contiguous_from_one() {
        // A database at version N never runs a lower-numbered migration added later, so numbers
        // must be contiguous: no gaps reserved for parallel work.
        for (index, migration) in MIGRATIONS.iter().enumerate() {
            assert_eq!(migration.version as usize, index + 1);
        }
    }

    #[test]
    fn every_migration_applies_to_an_empty_database() {
        let mut conn = Connection::open_in_memory().unwrap();
        apply(&mut conn).unwrap();
        let version: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.last().unwrap().version);
        // Re-applying is a no-op.
        apply(&mut conn).unwrap();
    }

    /// Applies the migrations up to `version` (inclusive).
    fn apply_up_to(conn: &mut Connection, version: u32) {
        for migration in MIGRATIONS.iter().filter(|m| m.version <= version) {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(migration.sql).unwrap();
            tx.pragma_update(None, "user_version", migration.version)
                .unwrap();
            tx.commit().unwrap();
        }
    }

    /// Inserts a row into `table` with `values`, filling every other required column (NOT NULL,
    /// no default) with a placeholder; returns its rowid.
    fn insert(conn: &Connection, table: &str, values: &[(&str, Value)]) -> i64 {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let columns: Vec<(String, String, bool, Option<String>, i64)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut names: Vec<String> = values.iter().map(|(name, _)| (*name).to_owned()).collect();
        let mut params: Vec<Value> = values.iter().map(|(_, value)| value.clone()).collect();
        for (name, kind, not_null, default, pk) in columns {
            if !not_null || default.is_some() || pk > 0 || names.contains(&name) {
                continue;
            }
            params.push(if kind.to_uppercase().contains("INT") {
                Value::Integer(1)
            } else {
                Value::Text(format!("{name}-placeholder"))
            });
            names.push(name);
        }
        let marks = vec!["?"; names.len()].join(", ");
        conn.execute(
            &format!(
                "INSERT INTO {table} ({}) VALUES ({marks})",
                names.join(", ")
            ),
            rusqlite::params_from_iter(params),
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn queued_reactions_keep_every_outbox_item_and_the_links_adopted_comments_have() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        apply_up_to(&mut conn, 27);
        let repository = insert(&conn, "repositories", &[]);
        let pr = insert(
            &conn,
            "followed_pull_requests",
            &[
                ("repository_id", Value::Integer(repository)),
                ("number", Value::Integer(7)),
            ],
        );
        let reply = insert(
            &conn,
            "outbox_items",
            &[
                ("followed_pr_id", Value::Integer(pr)),
                ("kind", Value::Text("reply".into())),
                ("thread_id", Value::Text("PRRT_1".into())),
                ("body", Value::Text("Done.".into())),
            ],
        );
        let comment = insert(
            &conn,
            "outbox_items",
            &[
                ("followed_pr_id", Value::Integer(pr)),
                ("kind", Value::Text("comment".into())),
                ("body", Value::Text("Thanks!".into())),
            ],
        );
        insert(
            &conn,
            "adopted_reviews",
            &[("followed_pr_id", Value::Integer(pr))],
        );
        insert(
            &conn,
            "adopted_review_comments",
            &[
                ("followed_pr_id", Value::Integer(pr)),
                ("comment_id", Value::Text("PRRC_9".into())),
                ("outbox_item_id", Value::Integer(reply)),
            ],
        );

        apply(&mut conn).unwrap();

        let ids: Vec<(i64, String)> = conn
            .prepare("SELECT id, kind FROM outbox_items ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(ids, [(reply, "reply".into()), (comment, "comment".into())]);
        let link: Option<i64> = conn
            .query_row(
                "SELECT outbox_item_id FROM adopted_review_comments WHERE comment_id = 'PRRC_9'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            link,
            Some(reply),
            "the adopted comment still knows its reply"
        );
        // The new kind takes a reaction, and only a whole one.
        conn.execute(
            "INSERT INTO outbox_items (followed_pr_id, kind, subject_id, reaction, reacted)
             VALUES (?1, 'reaction', 'IC_1', 'HEART', 1)",
            [pr],
        )
        .unwrap();
        for half in [
            "INSERT INTO outbox_items (followed_pr_id, kind, subject_id) VALUES (?1, 'reaction', 'IC_1')",
            "INSERT INTO outbox_items (followed_pr_id, kind, body, reaction) VALUES (?1, 'comment', 'x', 'HEART')",
        ] {
            assert!(conn.execute(half, [pr]).is_err(), "{half}");
        }
        // Unfollowing still takes the PR's items with it.
        conn.execute("DELETE FROM followed_pull_requests WHERE id = ?1", [pr])
            .unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM outbox_items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn refuses_a_database_from_a_newer_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(
            apply(&mut conn),
            Err(CoreError::DatabaseTooNew { found: 999, .. })
        ));
    }
}
