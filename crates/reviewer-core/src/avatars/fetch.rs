//! Downloading avatar images: the [`AvatarFetcher`] seam and the app's HTTP implementation.

use std::io::Read as _;
use std::sync::OnceLock;
use std::time::Duration;

use super::MAX_AVATAR_BYTES;

/// Downloads an image. The core only passes `https://avatars.githubusercontent.com/…` URLs.
pub trait AvatarFetcher: Send + Sync {
    /// The image's bytes.
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The host can't be reached (no network, DNS, timeout): nothing is recorded, so the next
    /// call tries again.
    Offline(String),
    /// Anything else (an HTTP error, a broken body): not tried again for a day.
    Failed(String),
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Downloads over HTTPS with a blocking client, following redirects only on GitHub's avatar host.
/// The client is built on first use, which is always off the UI thread.
#[derive(Default)]
pub struct HttpAvatarFetcher {
    client: OnceLock<Result<reqwest::blocking::Client, String>>,
}

impl HttpAvatarFetcher {
    pub fn new() -> Self {
        Self::default()
    }

    fn client(&self) -> Result<&reqwest::blocking::Client, FetchError> {
        self.client
            .get_or_init(|| {
                reqwest::blocking::Client::builder()
                    .connect_timeout(CONNECT_TIMEOUT)
                    .timeout(REQUEST_TIMEOUT)
                    .user_agent("Reviewer")
                    .redirect(reqwest::redirect::Policy::custom(|attempt| {
                        let allowed = attempt.url().scheme() == "https"
                            && attempt.url().host_str() == Some("avatars.githubusercontent.com");
                        if allowed && attempt.previous().len() < 3 {
                            attempt.follow()
                        } else {
                            attempt.stop()
                        }
                    }))
                    .build()
                    .map_err(|error| error.to_string())
            })
            .as_ref()
            .map_err(|error| FetchError::Failed(error.clone()))
    }
}

impl AvatarFetcher for HttpAvatarFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let response = self.client()?.get(url).send().map_err(classify)?;
        let status = response.status();
        if !status.is_success() {
            return Err(FetchError::Failed(format!("HTTP {status}")));
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_AVATAR_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| FetchError::Failed(error.to_string()))?;
        if bytes.len() > MAX_AVATAR_BYTES {
            return Err(FetchError::Failed("the image is too large".into()));
        }
        Ok(bytes)
    }
}

/// Connection problems and timeouts mean "offline"; the URL is left out of the message.
fn classify(error: reqwest::Error) -> FetchError {
    let offline = error.is_connect() || error.is_timeout();
    let message = error.without_url().to_string();
    if offline {
        FetchError::Offline(message)
    } else {
        FetchError::Failed(message)
    }
}
