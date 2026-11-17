//! Images and videos in the comments you write (spec: user story 194; catalog operation W11).
//!
//! **Attaching** ([`Core::attach_file`]) works offline: a file pasted, dropped or picked in a
//! comment box (a draft, a reply, a comment, the review summary) is checked (an image — PNG,
//! JPEG, GIF, WebP, SVG — up to [`MAX_UPLOAD_IMAGE_BYTES`], or a video — MP4, MOV, WebM — up to
//! [`MAX_UPLOAD_VIDEO_BYTES`], whose bytes look like what its name says) and kept on this Mac:
//! written to `attachments/<key>.<extension>` under a fresh key, indexed by the attachment cache
//! like a downloaded file (so comments show it the same way), and recorded in
//! `local_attachments` (migration 0026) with the PR it's for. The box gets the markdown that
//! shows it, linking [`LOCAL_LINK`]`<key>`: `![name](https://attachments.reviewer.invalid/<key>)`,
//! or a video's link on a line of its own (how GitHub embeds one). `.invalid` never resolves, so
//! a link that left this Mac by mistake leads nowhere.
//!
//! **Uploading** waits until a comment that links one goes to GitHub: publishing (threads,
//! queued replies, the summary, queued comments) or Send now. Before anything else is written,
//! [`Core::upload_local_attachments`] uploads each file linked from what's sent (R2 for the
//! repository's numeric id and your permission — GitHub takes uploads only from people who can
//! write to the repository — then W11) and replaces its links with GitHub's
//! `https://github.com/user-attachments/assets/<uuid>`. Each file is uploaded once: GitHub's link
//! is recorded, so a publish that fails later reuses it. The file is indexed under GitHub's key
//! too, so the published comment shows it from this Mac without downloading it. A link whose
//! file isn't on this Mac refuses the send, with nothing written.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reviewer_github::{
    AttachmentKind, Error as GitHubError, Permission, RepoRef, UploadAttachment, attachment_keys,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::store::{self, Row, Status};
use super::{content_type, looks_like, write_atomically};
use crate::Core;
use crate::access::AccessMode;
use crate::error::{CoreError, Result};
use crate::github::github_failure;
use crate::registry::{Repository, RepositoryId};
use crate::sync::rfc3339;

/// The largest image GitHub takes in a comment.
pub const MAX_UPLOAD_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

/// The largest video GitHub takes in a comment (on a paid plan; a free one stops at 10 MB, and
/// GitHub says so).
pub const MAX_UPLOAD_VIDEO_BYTES: u64 = 100 * 1024 * 1024;

/// How a comment links a file waiting on this Mac: this, then its key.
pub const LOCAL_LINK: &str = "https://attachments.reviewer.invalid/";

/// A file put into a comment box, kept on this Mac until the comment is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedFile {
    /// Its key in the attachment cache (a uuid, lower-cased).
    pub key: String,
    pub kind: AttachmentKind,
    /// What shows it in a comment: `![name](https://attachments.reviewer.invalid/<key>)` for an
    /// image; for a video, the link alone (on a line of its own, it embeds).
    pub markdown: String,
}

impl Core {
    /// Keeps a file put into a comment box on PR `number` (see the module docs). Works offline.
    /// `file_name` is the file's name (its extension says what it is).
    pub fn attach_file(
        &self,
        repository_id: RepositoryId,
        number: u64,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<AttachedFile> {
        let name = clean_name(file_name);
        let (extension, kind) = check(&name, bytes)?;
        // The repository has to be one Reviewer knows.
        self.repository(repository_id)?;
        let key = fresh_key(bytes);
        let file_name = format!("{key}.{extension}");
        write_atomically(&self.attachments.dir, &file_name, bytes).map_err(|error| {
            CoreError::InvalidAttachment {
                message: format!("Reviewer couldn't keep {name} on this Mac: {error}."),
            }
        })?;
        let now = rfc3339(SystemTime::now());
        let row = Row {
            key: key.clone(),
            status: Status::Stored,
            kind: Some(kind),
            file_name: Some(file_name),
            content_type: content_type(&extension).map(str::to_owned),
            bytes: Some(bytes.len() as u64),
            fetched_at: now.clone(),
        };
        self.store.with(|conn| {
            let tx = conn.transaction()?;
            store::save(&tx, &row)?;
            store::save_local(&tx, &key, repository_id.0, number, &name, &now)?;
            tx.commit()?;
            Ok(())
        })?;
        let link = format!("{LOCAL_LINK}{key}");
        let markdown = match kind {
            AttachmentKind::Image => format!("![{}]({link})", alt_text(&name)),
            AttachmentKind::Video => link,
        };
        Ok(AttachedFile {
            key,
            kind,
            markdown,
        })
    }

    /// Uploads the files `bodies` link that wait on this Mac (W11, once each) and puts GitHub's
    /// links in their place (see the module docs). Returns how many were uploaded now. Called
    /// before anything else is written, inside the caller's audit scope.
    pub(crate) fn upload_local_attachments(
        &self,
        repository: &Repository,
        bodies: &mut [&mut String],
    ) -> Result<usize> {
        let mut keys: Vec<String> = Vec::new();
        for body in bodies.iter() {
            for key in local_keys(body) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        if keys.is_empty() {
            return Ok(0);
        }
        let locals = self.store.with(|conn| store::locals(conn, &keys))?;
        let mut links: HashMap<String, String> = HashMap::new();
        let mut database_id: Option<u64> = None;
        let mut uploaded = 0;
        for key in &keys {
            let missing = || {
                CoreError::InvalidAttachment {
                message: "An image or video in what you're sending isn't on this Mac any more. Remove its link from the comment (or paste the file again), then try again. Nothing was sent.".into(),
            }
            };
            let local = locals.get(key).ok_or_else(missing)?;
            if let Some(url) = &local.uploaded_url {
                links.insert(key.clone(), url.clone());
                continue;
            }
            let file_name = local.file_name.as_deref().ok_or_else(missing)?;
            let bytes =
                std::fs::read(self.attachments.dir.join(file_name)).map_err(|_| missing())?;
            let action = format!("upload {}", local.name);
            let database_id = match database_id {
                Some(id) => id,
                None => *database_id.insert(self.upload_target(repository, &action)?),
            };
            let content_type = local
                .content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into());
            let url = self
                .github
                .upload_attachment(
                    &UploadAttachment {
                        repository_database_id: database_id,
                        name: local.name.clone(),
                        content_type: content_type.clone(),
                        bytes: bytes.len() as u64,
                    },
                    &bytes,
                )
                .map_err(|error| self.upload_failure(&action, &repository.full_name, &error))?
                .url;
            uploaded += 1;
            let now = rfc3339(SystemTime::now());
            self.store
                .with(|conn| store::set_uploaded(conn, key, &url, &now))?;
            // The published comment shows it from this Mac too (best effort: otherwise the next
            // refresh downloads it).
            if let Some(remote) = attachment_keys(&url).into_iter().next() {
                let _ = self.keep_as(local, file_name, &remote, &content_type, bytes.len(), &now);
            }
            links.insert(key.clone(), url);
        }
        for body in bodies.iter_mut() {
            for (key, url) in &links {
                let link = format!("{LOCAL_LINK}{key}");
                if body.contains(&link) {
                    **body = body.replace(&link, url);
                }
            }
        }
        Ok(uploaded)
    }

    /// R2: the repository's numeric id, once it's clear GitHub would take an upload.
    fn upload_target(&self, repository: &Repository, action: &str) -> Result<u64> {
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let info = self
            .github
            .repository(&repo)
            .map_err(|error| github_failure(action, &error))?;
        if let Some(permission) = info.viewer_permission
            && !matches!(
                permission,
                Permission::Admin | Permission::Maintain | Permission::Write
            )
        {
            return Err(CoreError::GitHub {
                message: format!(
                    "Reviewer couldn't {action}: GitHub only takes images and videos from people who can write to {}. Nothing was sent.",
                    repository.full_name
                ),
            });
        }
        info.database_id.ok_or_else(|| CoreError::GitHub {
            message: format!(
                "Reviewer couldn't {action}: GitHub didn't say which repository {} is. Nothing was sent.",
                repository.full_name
            ),
        })
    }

    /// Indexes an uploaded file under GitHub's key too, sharing the file when it can.
    fn keep_as(
        &self,
        local: &store::Local,
        file_name: &str,
        remote: &str,
        content_type: &str,
        bytes: usize,
        now: &str,
    ) -> Result<()> {
        let extension = file_name.rsplit_once('.').map_or("", |(_, e)| e);
        let remote_name = format!("{remote}.{extension}");
        let dir = &self.attachments.dir;
        let target = dir.join(&remote_name);
        if !target.is_file() {
            std::fs::hard_link(dir.join(file_name), &target)
                .or_else(|_| std::fs::copy(dir.join(file_name), &target).map(|_| ()))
                .map_err(|error| CoreError::InvalidAttachment {
                    message: error.to_string(),
                })?;
        }
        self.store.with(|conn| {
            store::save(
                conn,
                &Row {
                    key: remote.to_owned(),
                    status: Status::Stored,
                    kind: local.kind,
                    file_name: Some(remote_name),
                    content_type: Some(content_type.to_owned()),
                    bytes: Some(bytes as u64),
                    fetched_at: now.to_owned(),
                },
            )
        })
    }

    fn upload_failure(&self, action: &str, full_name: &str, error: &GitHubError) -> CoreError {
        match error {
            // The upload host answers "not found" to anyone who can't write to the repository,
            // and to a login it doesn't take uploads from.
            GitHubError::NotFound { .. } | GitHubError::Forbidden { .. } => {
                let login = match self.github_access().mode {
                    AccessMode::Pat => {
                        "GitHub may not take uploads from a personal access token: sign in with the GitHub CLI (Settings › GitHub access) and try again."
                    }
                    _ => {
                        "Check that you can write to it, and that `gh` is authorized for its organization."
                    }
                };
                CoreError::GitHub {
                    message: format!(
                        "Reviewer couldn't {action}: GitHub refused the upload to {full_name}. {login} Nothing was sent."
                    ),
                }
            }
            GitHubError::Http {
                status: 422,
                message,
            } if !message.trim().is_empty() => CoreError::GitHub {
                message: format!(
                    "Reviewer couldn't {action}: GitHub says “{}”. Nothing was sent.",
                    message.trim()
                ),
            },
            error => github_failure(action, error),
        }
    }
}

/// The keys of the local links in `body`, each once, lower-cased.
pub(crate) fn local_keys(body: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find(LOCAL_LINK) {
        rest = &rest[at + LOCAL_LINK.len()..];
        let key: String = rest
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if key.len() == 36 && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// A new uuid (version 4 layout) from the file, the time and a counter.
fn fresh_key(bytes: &[u8]) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hash = Sha256::new();
    hash.update(bytes);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    hash.update(nanos.to_le_bytes());
    hash.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hash.update(std::process::id().to_le_bytes());
    let mut id: [u8; 16] = hash.finalize()[..16].try_into().unwrap_or([0; 16]);
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The file's own name, without any folders; `attachment…` when there's nothing left.
fn clean_name(file_name: &str) -> String {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    if base.is_empty() || base.starts_with('.') {
        format!("attachment{base}")
    } else {
        base
    }
}

/// The file's extension (lower-cased) and kind, once it passes what GitHub would check.
fn check(name: &str, bytes: &[u8]) -> Result<(String, AttachmentKind)> {
    let invalid = |message: String| CoreError::InvalidAttachment { message };
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    let kind = AttachmentKind::of_extension(&extension).ok_or_else(|| {
        invalid(format!(
            "{name} can't be attached: only images (PNG, JPEG, GIF, WebP, SVG) and videos (MP4, MOV, WebM) can."
        ))
    })?;
    let size = bytes.len() as u64;
    let (limit, what) = match kind {
        AttachmentKind::Image => (MAX_UPLOAD_IMAGE_BYTES, "images"),
        AttachmentKind::Video => (MAX_UPLOAD_VIDEO_BYTES, "videos"),
    };
    if size == 0 {
        return Err(invalid(format!("{name} is empty.")));
    }
    if size > limit {
        return Err(invalid(format!(
            "{name} is {}; GitHub takes {what} up to {}.",
            megabytes(size),
            megabytes(limit)
        )));
    }
    if !looks_like(&extension, bytes) {
        let kind = match kind {
            AttachmentKind::Image => "image",
            AttachmentKind::Video => "video",
        };
        return Err(invalid(format!(
            "{name} isn't the {kind} its name says ({}).",
            extension.to_ascii_uppercase()
        )));
    }
    Ok((extension, kind))
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 10.0 || mb.fract() < 0.05 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

/// An image's alt text: its name without the extension, with nothing that would end the
/// markdown's brackets.
fn alt_text(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.chars()
        .map(|c| if matches!(c, '[' | ']') { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_their_folders_and_alt_text_its_extension() {
        assert_eq!(clean_name("/Users/me/Desktop/Shot 1.png"), "Shot 1.png");
        assert_eq!(clean_name(".png"), "attachment.png");
        assert_eq!(clean_name(""), "attachment");
        assert_eq!(alt_text("Shot [1].png"), "Shot  1");
        assert_eq!(megabytes(12 * 1024 * 1024), "12 MB");
        assert_eq!(megabytes(1536 * 1024), "1.5 MB");
    }

    #[test]
    fn keys_are_fresh_uuids_and_links_are_found_by_them() {
        let a = fresh_key(b"same");
        let b = fresh_key(b"same");
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        let body = format!("![x]({LOCAL_LINK}{a})\n\n{LOCAL_LINK}{b}\n![again]({LOCAL_LINK}{a})");
        assert_eq!(local_keys(&body), vec![a, b]);
        assert!(local_keys(&format!("{LOCAL_LINK}not-a-key")).is_empty());
    }
}
