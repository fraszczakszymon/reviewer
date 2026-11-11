//! Avatars of the people the PR list shows (authors and assignees), cached on this machine.
//!
//! The avatar URLs come with the PR list (R3 asks for `avatarUrl(size: 64)`).
//! [`Core::download_avatars`] downloads the images into `avatars/` in the data directory, at most
//! once a day per login, and [`Core::cached_avatars`] hands them to the UI as `data:` URLs, so
//! they show offline too. The images come from GitHub's public avatar host
//! (`avatars.githubusercontent.com`) without credentials; that's not an API call, so it isn't in
//! the operation catalog, and no other host is ever contacted.
//!
//! Downloads go through an injected [`AvatarFetcher`] (see [`crate::CoreConfig::avatar_fetcher`]):
//! the app uses [`HttpAvatarFetcher`], tests a stub, so they never reach the network.

mod fetch;
mod store;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use fetch::{AvatarFetcher, FetchError, HttpAvatarFetcher};

use crate::Core;
use crate::error::Result;

/// How long a downloaded avatar (or a failed download) is kept before it's downloaded again.
pub const AVATAR_REFRESH_SECONDS: u64 = 24 * 60 * 60;

/// Images larger than this aren't avatars at the size the list asks for; they're refused.
pub const MAX_AVATAR_BYTES: usize = 512 * 1024;

/// Downloads running at once.
const PARALLEL_DOWNLOADS: usize = 6;

/// Where a login's avatar can be downloaded from, as the PR list reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarSource {
    pub login: String,
    /// `None` when GitHub didn't report one; only a cached avatar can show then.
    pub url: Option<String>,
}

impl AvatarSource {
    pub fn new(login: impl Into<String>, url: impl Into<String>) -> Self {
        AvatarSource {
            login: login.into(),
            url: Some(url.into()),
        }
    }
}

/// A cached avatar, ready for an `<img src>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Avatar {
    /// As it was asked for.
    pub login: String,
    /// `data:image/png;base64,…`.
    pub data_url: String,
}

/// The avatar files and the fetcher that downloads them.
pub(crate) struct AvatarCache {
    dir: PathBuf,
    fetcher: Arc<dyn AvatarFetcher>,
}

impl AvatarCache {
    pub(crate) fn new(data_dir: &Path, fetcher: Arc<dyn AvatarFetcher>) -> Self {
        AvatarCache {
            dir: data_dir.join("avatars"),
            fetcher,
        }
    }
}

impl Core {
    /// The cached avatars of `logins`, however old (works offline). Logins with none cached are
    /// left out; the UI shows their initial instead.
    pub fn cached_avatars(&self, logins: &[String]) -> Result<Vec<Avatar>> {
        let mut seen = std::collections::HashSet::new();
        let logins: Vec<&String> = logins
            .iter()
            .filter(|login| seen.insert(login.to_lowercase()))
            .collect();
        let files = self.store.with(|conn| {
            logins
                .iter()
                .map(|login| Ok((*login, store::cached_file(conn, login)?)))
                .collect::<Result<Vec<_>>>()
        })?;
        Ok(files
            .into_iter()
            .filter_map(|(login, file)| {
                let (file_name, content_type) = file?;
                let bytes = std::fs::read(self.avatars.dir.join(file_name)).ok()?;
                Some(Avatar {
                    login: login.clone(),
                    data_url: data_url(&content_type, &bytes),
                })
            })
            .collect())
    }

    /// Downloads the avatars of `sources` that aren't cached or are more than a day old, then
    /// returns every cached one of them, as [`Core::cached_avatars`] does. A login is tried at
    /// most once a day, whether the download worked or not; while GitHub's avatar host can't be
    /// reached nothing is recorded, so the next call tries again. Never fails for network
    /// reasons: the avatars already cached are returned.
    pub fn download_avatars(&self, sources: &[AvatarSource]) -> Result<Vec<Avatar>> {
        self.download_avatars_at(sources, SystemTime::now())
    }

    /// [`Core::download_avatars`] as if it were `now`.
    pub fn download_avatars_at(
        &self,
        sources: &[AvatarSource],
        now: SystemTime,
    ) -> Result<Vec<Avatar>> {
        let now = now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        let fresh_after = now - AVATAR_REFRESH_SECONDS as i64;

        // One download per login: the first source with a usable URL.
        let mut due: Vec<(&str, &str)> = Vec::new();
        self.store.with(|conn| {
            for source in sources {
                let Some(url) = source.url.as_deref().filter(|url| is_avatar_url(url)) else {
                    continue;
                };
                if due
                    .iter()
                    .any(|(login, _)| login.eq_ignore_ascii_case(&source.login))
                {
                    continue;
                }
                let checked = store::checked_at(conn, &source.login)?;
                if checked.is_none_or(|checked| checked <= fresh_after) {
                    due.push((&source.login, url));
                }
            }
            Ok(())
        })?;

        for batch in due.chunks(PARALLEL_DOWNLOADS) {
            let results: Vec<_> = std::thread::scope(|scope| {
                let downloads: Vec<_> = batch
                    .iter()
                    .map(|&(login, url)| {
                        let fetcher = &self.avatars.fetcher;
                        scope.spawn(move || (login, url, fetcher.fetch(url)))
                    })
                    .collect();
                downloads
                    .into_iter()
                    .filter_map(|download| download.join().ok())
                    .collect()
            });
            let mut offline = false;
            for (login, url, result) in results {
                match result {
                    Ok(bytes) => self.store_avatar(login, url, &bytes, now)?,
                    Err(FetchError::Offline(_)) => offline = true,
                    Err(FetchError::Failed(_)) => {
                        self.store
                            .with(|conn| store::save_attempt(conn, login, now))?;
                    }
                }
            }
            // The rest would fail the same way; they're tried on the next call.
            if offline {
                break;
            }
        }

        let logins: Vec<String> = sources.iter().map(|source| source.login.clone()).collect();
        self.cached_avatars(&logins)
    }

    /// Keeps a downloaded image. One that isn't a PNG, JPEG, GIF or WebP image (or is too big)
    /// counts as a failed download, as does one that can't be written.
    fn store_avatar(&self, login: &str, url: &str, bytes: &[u8], now: i64) -> Result<()> {
        let Some(content_type) = image_type(bytes).filter(|_| bytes.len() <= MAX_AVATAR_BYTES)
        else {
            return self
                .store
                .with(|conn| store::save_attempt(conn, login, now));
        };
        let file_name = file_name(login);
        if write_atomically(&self.avatars.dir, &file_name, bytes).is_err() {
            return self
                .store
                .with(|conn| store::save_attempt(conn, login, now));
        }
        self.store
            .with(|conn| store::save_download(conn, login, &file_name, content_type, url, now))
    }
}

/// Only GitHub's avatar host, over HTTPS: the URLs come from GitHub, but the UI passes them
/// back, so anything else is refused rather than fetched.
fn is_avatar_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.eq_ignore_ascii_case("avatars.githubusercontent.com")
}

/// The media type of an image, from its first bytes.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// Logins are case-insensitive on GitHub; the file is named by a hash of the lower-cased login.
fn file_name(login: &str) -> String {
    hex::encode(Sha256::digest(login.to_lowercase().as_bytes()))
}

fn write_atomically(dir: &Path, file_name: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("{file_name}.tmp"));
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, dir.join(file_name))
}

fn data_url(content_type: &str, bytes: &[u8]) -> String {
    format!(
        "data:{content_type};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_avatar_urls_are_downloaded() {
        assert!(is_avatar_url(
            "https://avatars.githubusercontent.com/u/1?s=64&v=4"
        ));
        assert!(is_avatar_url(
            "https://avatars.githubusercontent.com/in/29110?s=64"
        ));
        assert!(!is_avatar_url("http://avatars.githubusercontent.com/u/1"));
        assert!(!is_avatar_url("https://example.com/u/1"));
        assert!(!is_avatar_url(
            "https://avatars.githubusercontent.com.example.com/u/1"
        ));
        assert!(!is_avatar_url(
            "https://user@avatars.githubusercontent.com/u/1"
        ));
        assert!(!is_avatar_url("file:///etc/passwd"));
    }

    #[test]
    fn images_are_recognised_by_their_first_bytes() {
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(image_type(b"\xFF\xD8\xFF\xE0...."), Some("image/jpeg"));
        assert_eq!(image_type(b"GIF89a...."), Some("image/gif"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"<svg xmlns=...>"), None);
        assert_eq!(image_type(b""), None);
    }

    #[test]
    fn file_names_ignore_the_login_case() {
        assert_eq!(file_name("Octo-Cat"), file_name("octo-cat"));
        assert_ne!(file_name("octo-cat"), file_name("octo-dog"));
    }
}
