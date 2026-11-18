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
