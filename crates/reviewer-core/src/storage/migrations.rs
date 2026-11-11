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
    // 0012 is reserved for existing threads (ticket 14), built in parallel; drop it from
    // `RESERVED` when it lands.
    Migration {
        version: 13,
        sql: include_str!("migrations/0013_github_audit_log.sql"),
    },
];

/// Versions taken by migrations that land from another branch. Remove each once it's merged.
#[cfg(test)]
const RESERVED: &[u32] = &[12];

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
        // must be contiguous once merged. Only versions reserved for a parallel branch may be
        // missing, and only until it lands.
        let versions = (1..=MIGRATIONS.last().map_or(0, |m| m.version))
            .filter(|version| !RESERVED.contains(version));
        assert!(
            versions.eq(MIGRATIONS.iter().map(|m| m.version)),
            "migration versions must count up from 1 (reserved: {RESERVED:?})"
        );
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
