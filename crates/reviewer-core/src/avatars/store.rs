//! The avatar cache's index (`avatars`); the images are files next to the database.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

/// The cached image of `login`: its file name and media type. `None` if none was downloaded.
pub(super) fn cached_file(conn: &Connection, login: &str) -> Result<Option<(String, String)>> {
    Ok(conn
        .query_row(
            "SELECT file_name, content_type FROM avatars
              WHERE login = ?1 AND file_name IS NOT NULL AND content_type IS NOT NULL",
            [login],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// When `login`'s avatar was last downloaded or tried (Unix seconds).
pub(super) fn checked_at(conn: &Connection, login: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT checked_at FROM avatars WHERE login = ?1",
            [login],
            |row| row.get(0),
        )
        .optional()?)
}

pub(super) fn save_download(
    conn: &Connection,
    login: &str,
    file_name: &str,
    content_type: &str,
    source_url: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO avatars (login, file_name, content_type, source_url, checked_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (login) DO UPDATE SET
             file_name = excluded.file_name,
             content_type = excluded.content_type,
             source_url = excluded.source_url,
             checked_at = excluded.checked_at",
        params![login, file_name, content_type, source_url, now],
    )?;
    Ok(())
}

/// A failed download: the image cached before (if any) stays.
pub(super) fn save_attempt(conn: &Connection, login: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO avatars (login, checked_at) VALUES (?1, ?2)
         ON CONFLICT (login) DO UPDATE SET checked_at = excluded.checked_at",
        params![login, now],
    )?;
    Ok(())
}
