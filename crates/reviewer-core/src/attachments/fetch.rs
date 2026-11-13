//! Downloading attachments: the [`AttachmentFetcher`] seam and the app's HTTP implementation.

use std::io::Read as _;
use std::sync::OnceLock;
use std::time::Duration;

use reviewer_github::{ATTACHMENT_HOST, AttachmentKind};

/// Downloads an attachment from its signed link. The core only passes
/// `https://private-user-images.githubusercontent.com/…` links that R13 just handed out.
pub trait AttachmentFetcher: Send + Sync {
    /// The file's bytes, or [`AttachmentFetchError::TooLarge`] beyond `max_bytes`. `kind` lets
    /// a video take longer than an image.
    fn fetch(
        &self,
        url: &str,
        kind: AttachmentKind,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentFetchError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentFetchError {
    /// The host can't be reached (no network, DNS, a connection timeout): nothing is recorded,
    /// so the next sync tries again.
    Offline(String),
    /// Bigger than allowed. Recorded and never downloaded again; the UI links to GitHub instead.
    /// `bytes` is the file's size when the host said.
    TooLarge { bytes: Option<u64> },
    /// Anything else (an HTTP error such as an expired link, a broken body): tried again after a
    /// day.
    Failed(String),
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(60);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Downloads over HTTPS with a blocking client, without credentials (the link's signature is
/// the only authorisation), following redirects only on [`ATTACHMENT_HOST`]. The client is
/// built on first use, which is always off the UI thread.
#[derive(Default)]
pub struct HttpAttachmentFetcher {
    client: OnceLock<Result<reqwest::blocking::Client, String>>,
}

impl HttpAttachmentFetcher {
    pub fn new() -> Self {
        Self::default()
    }

    fn client(&self) -> Result<&reqwest::blocking::Client, AttachmentFetchError> {
        self.client
            .get_or_init(|| {
                reqwest::blocking::Client::builder()
                    .connect_timeout(CONNECT_TIMEOUT)
                    .user_agent("Reviewer")
                    .redirect(reqwest::redirect::Policy::custom(|attempt| {
                        if is_attachment_url(attempt.url().as_str()) && attempt.previous().len() < 3
                        {
                            attempt.follow()
                        } else {
                            attempt.stop()
                        }
                    }))
                    .build()
                    .map_err(|error| error.to_string())
            })
            .as_ref()
            .map_err(|error| AttachmentFetchError::Failed(error.clone()))
    }
}

impl AttachmentFetcher for HttpAttachmentFetcher {
    fn fetch(
        &self,
        url: &str,
        kind: AttachmentKind,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentFetchError> {
        if !is_attachment_url(url) {
            return Err(AttachmentFetchError::Failed(
                "not a GitHub attachment link".into(),
            ));
        }
        let timeout = match kind {
            AttachmentKind::Image => IMAGE_TIMEOUT,
            AttachmentKind::Video => VIDEO_TIMEOUT,
        };
        let response = self
            .client()?
            .get(url)
            .timeout(timeout)
            .send()
            .map_err(classify)?;
        let status = response.status();
        if !status.is_success() {
            return Err(AttachmentFetchError::Failed(format!("HTTP {status}")));
        }
        if let Some(length) = response
            .content_length()
            .filter(|length| *length > max_bytes)
        {
            return Err(AttachmentFetchError::TooLarge {
                bytes: Some(length),
            });
        }
        let mut bytes = Vec::new();
        response
            .take(max_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| AttachmentFetchError::Failed(error.to_string()))?;
        if bytes.len() as u64 > max_bytes {
            return Err(AttachmentFetchError::TooLarge { bytes: None });
        }
        Ok(bytes)
    }
}

/// Only signed links on GitHub's attachment host, over HTTPS.
pub(super) fn is_attachment_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.eq_ignore_ascii_case(ATTACHMENT_HOST)
}

/// Connection problems and timeouts before an answer mean "offline"; the URL (with its
/// signature) is left out of the message.
fn classify(error: reqwest::Error) -> AttachmentFetchError {
    let offline = error.is_connect() || error.is_timeout();
    let message = error.without_url().to_string();
    if offline {
        AttachmentFetchError::Offline(message)
    } else {
        AttachmentFetchError::Failed(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signed_attachment_links_are_downloaded() {
        assert!(is_attachment_url(
            "https://private-user-images.githubusercontent.com/1/7-a.png?jwt=x"
        ));
        assert!(!is_attachment_url(
            "http://private-user-images.githubusercontent.com/1/7-a.png"
        ));
        assert!(!is_attachment_url(
            "https://github.com/user-attachments/assets/0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
        ));
        assert!(!is_attachment_url(
            "https://private-user-images.githubusercontent.com.example.com/1/7-a.png"
        ));
        assert!(!is_attachment_url(
            "https://user@private-user-images.githubusercontent.com/1/7-a.png"
        ));
        assert!(!is_attachment_url("file:///etc/passwd"));
    }
}
