//! Attaching an image or video to a comment you write (spec: user story 194; catalog operation
//! W11), the way github.com does it when you paste or drop a file into a comment box: the file is
//! uploaded right away, and the box gets the markdown that shows it.
//!
//! 1. The file is checked here first: an image (PNG, JPEG, GIF, WebP, SVG) up to
//!    [`MAX_UPLOAD_IMAGE_BYTES`] or a video (MP4, MOV, WebM) up to [`MAX_UPLOAD_VIDEO_BYTES`],
//!    whose bytes look like what its name says.
//! 2. R2 gives the repository's numeric id (uploads belong to a repository: on a private one
//!    only people who can see it can open them) and your permission: GitHub takes uploads only
//!    from people who can write to the repository.
//! 3. W11 uploads it and answers with `https://github.com/user-attachments/assets/<uuid>`.
//! 4. The file is kept in the attachment cache under that uuid, so the comment's preview (and
//!    the published comment, later) shows it from this Mac, offline and on a private repository
//!    too, without downloading it again.
//!
//! An upload nothing links stays on GitHub, unseen, like one github.com makes when you paste a
//! file and then delete it from the box.

use reviewer_github::{
    AttachmentKind, Error as GitHubError, Permission, RepoRef, UploadAttachment, attachment_keys,
};
use serde::Serialize;

use super::store::{self, Row, Status};
use super::{content_type, looks_like, write_atomically};
use crate::Core;
use crate::access::AccessMode;
use crate::audit;
use crate::error::{CoreError, Result};
use crate::github::github_failure;
use crate::registry::RepositoryId;
use crate::sync::rfc3339;

/// The largest image GitHub takes in a comment.
pub const MAX_UPLOAD_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

/// The largest video GitHub takes in a comment (on a paid plan; a free one stops at 10 MB, and
/// GitHub says so).
pub const MAX_UPLOAD_VIDEO_BYTES: u64 = 100 * 1024 * 1024;

/// An uploaded image or video, ready to go into a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedAttachment {
    /// `https://github.com/user-attachments/assets/<uuid>`.
    pub url: String,
    /// The asset's uuid, lower-cased: the attachment cache's key. `None` if GitHub's link
    /// doesn't have one (the comment then links to GitHub, like a file not downloaded yet).
    pub key: Option<String>,
    pub kind: AttachmentKind,
    /// What shows it in a comment: `![name](url)` for an image; for a video, the link on a line
    /// of its own (how GitHub embeds one).
    pub markdown: String,
}

impl Core {
    /// Uploads an image or video for a comment on PR `number` (see the module docs). `file_name`
    /// is the file's name (its extension says what it is); a pasted screenshot can be named
    /// anything that ends in `.png`.
    pub fn upload_attachment(
        &self,
        repository_id: RepositoryId,
        number: u64,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<UploadedAttachment> {
        self.ensure_writable()?;
        let name = clean_name(file_name);
        let (extension, kind) = check(&name, bytes)?;
        let repository = self.repository(repository_id)?;
        let action = format!("attach {name}");
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let info = self
            .github
            .repository(&repo)
            .map_err(|error| github_failure(&action, &error))?;
        if let Some(permission) = info.viewer_permission
            && !matches!(
                permission,
                Permission::Admin | Permission::Maintain | Permission::Write
            )
        {
            return Err(CoreError::GitHub {
                message: format!(
                    "Reviewer couldn't {action}: GitHub only takes images and videos from people who can write to {}.",
                    repository.full_name
                ),
            });
        }
        let database_id = info.database_id.ok_or_else(|| CoreError::GitHub {
            message: format!(
                "Reviewer couldn't {action}: GitHub didn't say which repository {} is.",
                repository.full_name
            ),
        })?;
        let content_type = content_type(&extension).unwrap_or("application/octet-stream");
        let uploaded = {
            let _audit = audit::scope(&repository.full_name, number);
            self.github
                .upload_attachment(
                    &UploadAttachment {
                        repository_database_id: database_id,
                        name: name.clone(),
                        content_type: content_type.to_owned(),
                        bytes: bytes.len() as u64,
                    },
                    bytes,
                )
                .map_err(|error| self.upload_failure(&action, &repository.full_name, &error))?
        };
        let key = attachment_keys(&uploaded.url).into_iter().next();
        if let Some(key) = &key {
            // Best effort: without it the comment links to GitHub until the next refresh
            // downloads the file.
            let file_name = format!("{key}.{extension}");
            if write_atomically(&self.attachments.dir, &file_name, bytes).is_ok() {
                let row = Row {
                    key: key.clone(),
                    status: Status::Stored,
                    kind: Some(kind),
                    file_name: Some(file_name),
                    content_type: Some(content_type.to_owned()),
                    bytes: Some(bytes.len() as u64),
                    fetched_at: rfc3339(std::time::SystemTime::now()),
                };
                let _ = self.store.with(|conn| store::save(conn, &row));
            }
        }
        let markdown = match kind {
            AttachmentKind::Image => format!("![{}]({})", alt_text(&name), uploaded.url),
            AttachmentKind::Video => uploaded.url.clone(),
        };
        Ok(UploadedAttachment {
            url: uploaded.url,
            key,
            kind,
            markdown,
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
                        "Reviewer couldn't {action}: GitHub refused the upload to {full_name}. {login}"
                    ),
                }
            }
            GitHubError::Http {
                status: 422,
                message,
            } if !message.trim().is_empty() => CoreError::GitHub {
                message: format!(
                    "Reviewer couldn't {action}: GitHub says “{}”",
                    message.trim()
                ),
            },
            error => github_failure(action, error),
        }
    }
}

/// The file's own name, without any folders; `pasted.png`-like when there's nothing left.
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
}
