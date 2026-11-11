//! Local storage: one SQLite database in the data directory the caller injects.
//!
//! Feature modules own their tables' SQL; this module only opens the database, applies
//! [`migrations`] and hands out the connection.

mod migrations;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::{CoreError, Result};

const DATABASE_FILE: &str = "reviewer.sqlite3";

pub(crate) struct Store {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Store {
    pub(crate) fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir).map_err(|source| CoreError::DataDir {
            path: data_dir.display().to_string(),
            source,
        })?;
        let path = data_dir.join(DATABASE_FILE);
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrations::apply(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Runs `f` with exclusive access to the connection. Keep slow work (spawning processes,
    /// network) outside: resolve first, then write.
    pub(crate) fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        // A panic while holding the lock leaves no half-written state behind (uncommitted
        // transactions roll back on drop), so a poisoned lock is safe to keep using.
        let mut conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut conn)
    }
}
