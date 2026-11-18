//! Images and videos attached to comments, cached on this machine so they show offline (spec:
//! user story 187; catalog operation R13).
//!
//! In a comment's markdown an attachment is a `github.com/user-attachments/assets/<uuid>` link
//! (see [`reviewer_github::attachments`]). On a private repository that link only opens in a
//! browser logged in to github.com, so the app downloads the files instead:
//!
//! 1. When a PR is followed, and when it's refreshed on its own (its header's Refresh, ⌘R, after
//!    publishing; never in the background sync of every followed PR), once its conversation and
//!    review threads are stored, the cached bodies (the description, reviews, conversation and thread comments) are scanned for
//!    attachment keys (the asset's uuid). Keys already stored, recorded as too large, or that
//!    failed less than a day ago are skipped.
//! 2. For the comments that link the rest, R13 asks GitHub for their rendered bodies, where each
//!    attachment is a signed link valid for about five minutes, in chunks of
//!    [`reviewer_github::queries::MAX_NODES`].
//! 3. Each file is downloaded from its signed link right away, without credentials, through the
//!    injected [`AttachmentFetcher`] (the app's [`HttpAttachmentFetcher`] only contacts
//!    `private-user-images.githubusercontent.com`; tests use a stub). Images up to
//!    [`MAX_IMAGE_BYTES`], videos up to [`MAX_VIDEO_BYTES`]; a bigger file is recorded as too
//!    large and never downloaded again (the UI links to GitHub instead).
//!
//! Files live in `attachments/<key>.<extension>` in the data directory, indexed by the
//! `attachments` table. They're keyed by the asset, not by PR, so the same screenshot in two PRs
//! is downloaded once; once nothing kept links one any more (its PR unfollowed, say), the sweep
//! deletes it ([`Core::sweep_attachments`]).
//!
//! Attachments are best effort: a failure never fails the follow or the refresh. While GitHub or
//! the attachment host can't be reached nothing is recorded, so the next refresh tries again; any
//! other failure is recorded and tried again after [`ATTACHMENT_RETRY_SECONDS`]. [`Core::cached_attachments`]
//! hands the UI what's on this machine.

mod fetch;
mod local;
mod store;
mod sweep;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reviewer_github::{AttachmentLink, attachment_keys, queries::MAX_NODES};
use serde::Serialize;

pub use fetch::{AttachmentFetchError, AttachmentFetcher, HttpAttachmentFetcher};
pub use local::{AttachedFile, LOCAL_LINK, MAX_UPLOAD_IMAGE_BYTES, MAX_UPLOAD_VIDEO_BYTES};
pub use reviewer_github::AttachmentKind;
pub use sweep::AttachmentSweep;

use store::{Row, Status};

use crate::Core;
use crate::error::Result;
use crate::sync::rfc3339;

/// The largest image downloaded.
pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

/// The largest video downloaded.
pub const MAX_VIDEO_BYTES: u64 = 50 * 1024 * 1024;

/// How long a failed download (or a key GitHub gave no link for) waits before it's tried again.
pub const ATTACHMENT_RETRY_SECONDS: u64 = 24 * 60 * 60;

/// Downloads running at once.
const PARALLEL_DOWNLOADS: usize = 4;

/// The largest file of `kind` that's downloaded.
pub fn max_attachment_bytes(kind: AttachmentKind) -> u64 {
    match kind {
        AttachmentKind::Image => MAX_IMAGE_BYTES,
        AttachmentKind::Video => MAX_VIDEO_BYTES,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AttachmentStatus {
    /// On this machine: [`CachedAttachment::path`] is the file.
    Stored,
    /// Bigger than [`max_attachment_bytes`]; never downloaded.
    TooLarge,
    /// The last download failed; it's tried again a day later.
    Failed,
}

/// What this machine knows about one attachment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedAttachment {
    /// The asset's uuid, lower-cased.
    pub key: String,
    pub status: AttachmentStatus,
    /// `None` when GitHub never gave a link for it.
    pub kind: Option<AttachmentKind>,
    /// Stored: the file's media type (`image/png`, `video/mp4`, …).
    pub content_type: Option<String>,
    /// Stored: the file, as an absolute path.
    pub path: Option<String>,
    /// Stored: the file's size. Too large: its size, when the host said.
    pub bytes: Option<u64>,
    /// When it was downloaded, or last tried (RFC 3339 UTC).
    pub fetched_at: String,
}

/// The attachment files and the fetcher that downloads them.
pub(crate) struct AttachmentCache {
    dir: PathBuf,
    fetcher: Arc<dyn AttachmentFetcher>,
    /// The first background sync has swept the cache.
    pub(crate) swept: AtomicBool,
}

impl AttachmentCache {
    pub(crate) fn new(data_dir: &Path, fetcher: Arc<dyn AttachmentFetcher>) -> Self {
        AttachmentCache {
            dir: data_dir.join("attachments"),
            fetcher,
            swept: AtomicBool::new(false),
        }
    }

    /// The stored file of a row, if it's still there.
    fn file(&self, row: &Row) -> Option<PathBuf> {
        let file = self.dir.join(row.file_name.as_ref()?);
        (row.status == Status::Stored && file.is_file()).then_some(file)
    }
}

impl Core {
    /// What this machine has of the attachments `keys` (asset uuids, as the markdown links
    /// them; any case), in the order asked, each once. Keys never seen are left out, as are
    /// stored files that have gone missing (the next sync downloads them again). Works offline.
    pub fn cached_attachments(&self, keys: &[String]) -> Result<Vec<CachedAttachment>> {
        let mut asked: Vec<String> = Vec::new();
        for key in keys {
            let key = key.to_ascii_lowercase();
            if !asked.contains(&key) {
                asked.push(key);
            }
        }
        let rows = self.store.with(|conn| store::rows(conn, &asked))?;
        Ok(asked
            .iter()
            .filter_map(|key| {
                let row = rows.get(key)?;
                let path = match row.status {
                    Status::Stored => Some(self.attachments.file(row)?),
                    Status::TooLarge | Status::Failed => None,
                };
                Some(CachedAttachment {
                    key: row.key.clone(),
                    status: match row.status {
                        Status::Stored => AttachmentStatus::Stored,
                        Status::TooLarge => AttachmentStatus::TooLarge,
                        Status::Failed => AttachmentStatus::Failed,
                    },
                    kind: row.kind,
                    content_type: row.content_type.clone(),
                    path: path.map(|path| path.to_string_lossy().into_owned()),
                    bytes: row.bytes,
                    fetched_at: row.fetched_at.clone(),
                })
            })
            .collect())
    }

    /// Downloads the attachments the cached bodies of `followed_pr_ids` link that aren't on this
    /// machine yet (see the module docs). Called once those PRs are stored and up to date (following
    /// one, refreshing one); only local storage failing makes it fail, and callers ignore that too.
    pub(crate) fn cache_attachments(&self, followed_pr_ids: &[i64], now: SystemTime) -> Result<()> {
        let bodies = self
            .store
            .with(|conn| store::bodies(conn, followed_pr_ids))?;
        // Every key once, with the first comment that links it.
        let mut linked: Vec<(String, String)> = Vec::new();
        for (subject, body) in &bodies {
            for key in attachment_keys(body) {
                if !linked.iter().any(|(known, _)| *known == key) {
                    linked.push((key, subject.clone()));
                }
            }
        }
        if linked.is_empty() {
            return Ok(());
        }
        let keys: Vec<String> = linked.iter().map(|(key, _)| key.clone()).collect();
        let rows = self.store.with(|conn| store::rows(conn, &keys))?;
        let retry_before = rfc3339(
            now.checked_sub(Duration::from_secs(ATTACHMENT_RETRY_SECONDS))
                .unwrap_or(UNIX_EPOCH),
        );
        let wanted: Vec<(String, String)> = linked
            .into_iter()
            .filter(|(key, _)| match rows.get(key) {
                None => true,
                Some(row) => match row.status {
                    Status::Stored => self.attachments.file(row).is_none(),
                    Status::TooLarge => false,
                    Status::Failed => row.fetched_at <= retry_before,
                },
            })
            .collect();
        let mut subjects: Vec<String> = Vec::new();
        for (_, subject) in &wanted {
            if !subjects.contains(subject) {
                subjects.push(subject.clone());
            }
        }

        let now = rfc3339(now);
        // A chunk at a time, downloading its links before asking for the next: they expire
        // within minutes.
        for chunk in subjects.chunks(MAX_NODES) {
            let links = match self.github.attachment_links(chunk) {
                Ok(links) => links,
                // Offline, rate limited, or GitHub having trouble: the next sync asks again.
                Err(error) if error.is_retryable() => return Ok(()),
                // Anything else would fail the same way now; tried again in a day.
                Err(_) => Vec::new(),
            };
            let mut downloads: Vec<&AttachmentLink> = Vec::new();
            for (key, _) in wanted.iter().filter(|(_, subject)| chunk.contains(subject)) {
                match links.iter().find(|link| link.key == *key) {
                    Some(link) => downloads.push(link),
                    // GitHub doesn't render it as an attachment (deleted, or not one at all).
                    None => self.record_attachment(Row::failed(key, None, &now))?,
                }
            }
            if !self.download_attachments(&downloads, &now)? {
                break;
            }
        }
        Ok(())
    }

    /// Downloads `links`, a few at a time, and records each outcome. `false` when the host
    /// couldn't be reached: the rest is left for the next sync.
    fn download_attachments(&self, links: &[&AttachmentLink], now: &str) -> Result<bool> {
        for batch in links.chunks(PARALLEL_DOWNLOADS) {
            let results: Vec<_> = std::thread::scope(|scope| {
                let downloads: Vec<_> = batch
                    .iter()
                    .map(|&link| {
                        let fetcher = &self.attachments.fetcher;
                        scope.spawn(move || {
                            let max = max_attachment_bytes(link.kind);
                            (link, fetcher.fetch(&link.url, link.kind, max))
                        })
                    })
                    .collect();
                downloads
                    .into_iter()
                    .filter_map(|download| download.join().ok())
                    .collect()
            });
            let mut offline = false;
            for (link, result) in results {
                match result {
                    Ok(bytes) => self.store_attachment(link, &bytes, now)?,
                    Err(AttachmentFetchError::Offline(_)) => offline = true,
                    Err(AttachmentFetchError::TooLarge { bytes }) => {
                        self.record_attachment(Row::too_large(link, bytes, now))?
                    }
                    Err(AttachmentFetchError::Failed(_)) => {
                        self.record_attachment(Row::failed(&link.key, Some(link.kind), now))?
                    }
                }
            }
            if offline {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Keeps a downloaded file. One that's too big, isn't the image or video its name says, or
    /// can't be written counts as a failed download.
    fn store_attachment(&self, link: &AttachmentLink, bytes: &[u8], now: &str) -> Result<()> {
        let size = bytes.len() as u64;
        if size > max_attachment_bytes(link.kind) {
            return self.record_attachment(Row::too_large(link, Some(size), now));
        }
        let file_name = format!("{}.{}", link.key, link.extension);
        let content_type = content_type(&link.extension);
        let written = looks_like(&link.extension, bytes)
            && write_atomically(&self.attachments.dir, &file_name, bytes).is_ok();
        let row = match (written, content_type) {
            (true, Some(content_type)) => Row {
                key: link.key.clone(),
                status: Status::Stored,
                kind: Some(link.kind),
                file_name: Some(file_name),
                content_type: Some(content_type.to_owned()),
                bytes: Some(size),
                fetched_at: now.to_owned(),
            },
            _ => Row::failed(&link.key, Some(link.kind), now),
        };
        self.record_attachment(row)
    }

    fn record_attachment(&self, row: Row) -> Result<()> {
        self.store.with(|conn| store::save(conn, &row))
    }
}

impl Row {
    fn failed(key: &str, kind: Option<AttachmentKind>, now: &str) -> Row {
        Row {
            key: key.to_owned(),
            status: Status::Failed,
            kind,
            file_name: None,
            content_type: None,
            bytes: None,
            fetched_at: now.to_owned(),
        }
    }

    fn too_large(link: &AttachmentLink, bytes: Option<u64>, now: &str) -> Row {
        Row {
            key: link.key.clone(),
            status: Status::TooLarge,
            kind: Some(link.kind),
            file_name: None,
            content_type: None,
            bytes,
            fetched_at: now.to_owned(),
        }
    }
}

/// The media type of a file extension R13 reports.
fn content_type(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

/// Whether `bytes` start like a file of `extension` (an error page served as the file doesn't).
fn looks_like(extension: &str, bytes: &[u8]) -> bool {
    match extension {
        "png" => bytes.starts_with(b"\x89PNG"),
        "jpg" | "jpeg" => bytes.starts_with(b"\xFF\xD8\xFF"),
        "gif" => bytes.starts_with(b"GIF8"),
        "webp" => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
        "svg" => bytes.windows(4).take(4096).any(|window| window == b"<svg"),
        // ISO base media files (MP4, QuickTime): a box type at offset 4.
        "mp4" | "mov" => bytes.get(4..8).is_some_and(|box_type| {
            [
                b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot",
            ]
            .iter()
            .any(|known| box_type == *known)
        }),
        "webm" => bytes.starts_with(b"\x1A\x45\xDF\xA3"),
        _ => false,
    }
}

fn write_atomically(dir: &Path, file_name: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("{file_name}.tmp"));
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, dir.join(file_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_checked_against_their_extension() {
        assert!(looks_like("png", b"\x89PNG\r\n\x1a\n"));
        assert!(looks_like("jpeg", b"\xFF\xD8\xFF\xE0"));
        assert!(looks_like("webp", b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(looks_like(
            "svg",
            b"<?xml version=\"1.0\"?>\n<svg xmlns=\"\">"
        ));
        assert!(looks_like("mp4", b"\0\0\0\x20ftypisom"));
        assert!(looks_like("mov", b"\0\0\0\x08wide\0\0"));
        assert!(looks_like("webm", b"\x1A\x45\xDF\xA3\x9f"));
        assert!(!looks_like("png", b"<!DOCTYPE html>"));
        assert!(!looks_like("mp4", b"<html>"));
        assert!(!looks_like("zip", b"PK\x03\x04"));
    }

    #[test]
    fn every_kind_has_a_limit_and_every_extension_a_type() {
        assert_eq!(
            max_attachment_bytes(AttachmentKind::Image),
            10 * 1024 * 1024
        );
        assert_eq!(
            max_attachment_bytes(AttachmentKind::Video),
            50 * 1024 * 1024
        );
        for extension in [
            "png", "jpg", "jpeg", "gif", "webp", "svg", "mp4", "mov", "webm",
        ] {
            assert!(content_type(extension).is_some(), "{extension}");
            assert!(
                AttachmentKind::of_extension(extension).is_some(),
                "{extension}"
            );
        }
    }
}
