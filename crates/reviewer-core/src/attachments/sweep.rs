//! Clearing the attachment cache (story 200): files no stored comment links any more go, so the
//! cache doesn't grow for as long as Reviewer is used.
//!
//! What stays is what's linked from what this machine keeps of the followed PRs (their
//! descriptions, reviews, conversation and thread comments, and your drafts, outbox items and
//! adopted review summaries), and every file put into a comment box of a followed PR (a box may
//! hold one that isn't saved anywhere yet), with GitHub's copy once it's uploaded. The rest —
//! the attachments of PRs no longer followed, of comments edited since, and what was recorded
//! about files never downloaded — is forgotten, its file deleted. Files in the folder that the
//! cache doesn't index are deleted once they're an hour old (a download is written, then
//! indexed).
//!
//! It runs after a PR is unfollowed (by you, or by the sync once it's merged or closed) and with
//! the first background sync after the app starts.

use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use reviewer_github::attachment_keys;
use rusqlite::{Connection, params};
use serde::Serialize;

use super::local::local_keys;
use super::store;
use crate::Core;
use crate::error::Result;

/// Files in the folder that the cache doesn't index are left alone until they're this old.
const UNINDEXED_GRACE: Duration = Duration::from_secs(60 * 60);

/// What [`Core::sweep_attachments`] deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentSweep {
    pub files: u32,
    pub bytes: u64,
}

impl Core {
    /// Forgets the attachments nothing kept links any more and deletes their files (see the
    /// module docs). Works offline.
    pub fn sweep_attachments(&self) -> Result<AttachmentSweep> {
        let (gone, kept) = self.store.with(|conn| {
            let tx = conn.transaction()?;
            let linked = linked_keys(&tx)?;
            let rows: Vec<(String, Option<String>)> = {
                let mut stmt = tx.prepare("SELECT key, file_name FROM attachments")?;
                let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut gone = Vec::new();
            let mut kept = HashSet::new();
            for (key, file_name) in rows {
                if linked.contains(&key) {
                    kept.extend(file_name);
                    continue;
                }
                tx.execute("DELETE FROM attachments WHERE key = ?1", params![key])?;
                tx.execute("DELETE FROM local_attachments WHERE key = ?1", params![key])?;
                gone.extend(file_name);
            }
            tx.commit()?;
            Ok((gone, kept))
        })?;

        let mut swept = AttachmentSweep::default();
        let dir = &self.attachments.dir;
        let mut delete = |path: &std::path::Path| {
            let bytes = std::fs::metadata(path).map_or(0, |meta| meta.len());
            if std::fs::remove_file(path).is_ok() {
                swept.files += 1;
                swept.bytes += bytes;
            }
        };
        for file_name in gone.iter().filter(|name| !kept.contains(*name)) {
            delete(&dir.join(file_name));
        }
        // What the cache doesn't index: a download not indexed yet is newer than the grace.
        let old_enough = |meta: &std::fs::Metadata| {
            meta.modified()
                .ok()
                .and_then(|at| SystemTime::now().duration_since(at).ok())
                .is_some_and(|age| age >= UNINDEXED_GRACE)
        };
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let unindexed = !kept.contains(&name) && !gone.contains(&name);
                if unindexed
                    && entry
                        .metadata()
                        .is_ok_and(|meta| meta.is_file() && old_enough(&meta))
                {
                    delete(&entry.path());
                }
            }
        }
        Ok(swept)
    }

    /// [`Core::sweep_attachments`], best effort: a cleanup never fails what it follows.
    pub(crate) fn sweep_attachments_quietly(&self) {
        let _ = self.sweep_attachments();
    }
}

/// The keys of every attachment something kept links (see the module docs).
fn linked_keys(conn: &Connection) -> Result<HashSet<String>> {
    let followed: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM followed_pull_requests")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut texts: Vec<String> = store::bodies(conn, &followed)?
        .into_iter()
        .map(|(_, body)| body)
        .collect();
    for sql in [
        "SELECT body FROM drafts",
        "SELECT body FROM outbox_items WHERE body IS NOT NULL",
        "SELECT body FROM adopted_reviews",
    ] {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for row in rows {
            texts.push(row?);
        }
    }
    let mut keys = HashSet::new();
    for text in &texts {
        keys.extend(attachment_keys(text));
        keys.extend(local_keys(text));
    }
    // Files put into comment boxes of followed PRs, and GitHub's copies of them.
    let mut stmt = conn.prepare(
        "SELECT l.key, l.uploaded_url FROM local_attachments l
           JOIN followed_pull_requests f
             ON f.repository_id = l.repository_id AND f.number = l.pr_number",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    for row in rows {
        let (key, uploaded) = row?;
        keys.insert(key);
        keys.extend(uploaded.as_deref().map(attachment_keys).unwrap_or_default());
    }
    Ok(keys)
}
