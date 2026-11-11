//! Avatars: downloaded through a stubbed fetcher (no network), cached on disk, refreshed at most
//! once a day per login, and served offline.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reviewer_core::{Avatar, AvatarFetcher, AvatarSource, Core, CoreConfig, FetchError};
use reviewer_github::fake;
use support::Sandbox;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake png";
const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0fake jpeg";

/// Answers from a table of URL → result; records every URL it was asked for.
#[derive(Default)]
struct StubFetcher {
    answers: Mutex<HashMap<String, Result<Vec<u8>, FetchError>>>,
    offline: Mutex<bool>,
    requested: Mutex<Vec<String>>,
}

impl StubFetcher {
    fn answer(&self, url: &str, result: Result<&[u8], FetchError>) {
        self.answers
            .lock()
            .unwrap()
            .insert(url.to_owned(), result.map(<[u8]>::to_vec));
    }

    fn set_offline(&self, offline: bool) {
        *self.offline.lock().unwrap() = offline;
    }

    /// The URLs fetched since the last call.
    fn take_requests(&self) -> Vec<String> {
        let mut requested = std::mem::take(&mut *self.requested.lock().unwrap());
        requested.sort();
        requested
    }
}

impl AvatarFetcher for StubFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        self.requested.lock().unwrap().push(url.to_owned());
        if *self.offline.lock().unwrap() {
            return Err(FetchError::Offline("could not resolve host".into()));
        }
        self.answers
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .unwrap_or_else(|| Err(FetchError::Failed("HTTP 404 Not Found".into())))
    }
}

fn open_core(sandbox: &Sandbox, fetcher: &Arc<StubFetcher>) -> Core {
    let config = CoreConfig::new(sandbox.data_dir())
        .tools(sandbox.tools())
        .github(Arc::new(sandbox.github.clone()))
        .avatar_fetcher(fetcher.clone());
    Core::open(config).expect("open core")
}

/// 2026-01-01T00:00:00Z plus `hours`.
fn hour(hours: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_767_225_600 + hours * 3600)
}

fn source(login: &str) -> AvatarSource {
    AvatarSource::new(login, fake::avatar_url(login))
}

fn logins(avatars: &[Avatar]) -> Vec<&str> {
    avatars.iter().map(|a| a.login.as_str()).collect()
}

fn data_url(bytes: &[u8], content_type: &str) -> String {
    use base64::Engine as _;
    format!(
        "data:{content_type};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[test]
fn downloads_once_a_day_per_login_and_serves_the_cache_offline() {
    let sandbox = Sandbox::new();
    let fetcher = Arc::new(StubFetcher::default());
    fetcher.answer(&fake::avatar_url("alice"), Ok(PNG));
    fetcher.answer(&fake::avatar_url("bob"), Ok(JPEG));
    let core = open_core(&sandbox, &fetcher);

    // Nothing cached yet.
    assert!(core.cached_avatars(&["alice".into()]).unwrap().is_empty());

    let avatars = core
        .download_avatars_at(&[source("alice"), source("bob"), source("alice")], hour(0))
        .unwrap();
    assert_eq!(
        fetcher.take_requests(),
        [fake::avatar_url("alice"), fake::avatar_url("bob")]
    );
    assert_eq!(logins(&avatars), ["alice", "bob"]);
    assert_eq!(avatars[0].data_url, data_url(PNG, "image/png"));
    assert_eq!(avatars[1].data_url, data_url(JPEG, "image/jpeg"));

    // Within a day: served from the cache, nothing downloaded.
    let again = core
        .download_avatars_at(&[source("alice"), source("bob")], hour(23))
        .unwrap();
    assert!(fetcher.take_requests().is_empty());
    assert_eq!(again, avatars);

    // Offline, and after a restart: still there.
    fetcher.set_offline(true);
    drop(core);
    let core = open_core(&sandbox, &fetcher);
    assert_eq!(
        core.cached_avatars(&["alice".into(), "bob".into(), "carol".into()])
            .unwrap(),
        avatars
    );

    // A day later it's downloaded again; offline, the cached image stays and the next call
    // tries again.
    let offline = core
        .download_avatars_at(&[source("alice")], hour(25))
        .unwrap();
    assert_eq!(fetcher.take_requests(), [fake::avatar_url("alice")]);
    assert_eq!(offline, avatars[..1]);
    fetcher.set_offline(false);
    fetcher.answer(&fake::avatar_url("alice"), Ok(JPEG));
    let refreshed = core
        .download_avatars_at(&[source("alice")], hour(26))
        .unwrap();
    assert_eq!(fetcher.take_requests(), [fake::avatar_url("alice")]);
    assert_eq!(refreshed[0].data_url, data_url(JPEG, "image/jpeg"));
}

#[test]
fn a_failed_download_waits_a_day_and_keeps_the_cached_image() {
    let sandbox = Sandbox::new();
    let fetcher = Arc::new(StubFetcher::default());
    fetcher.answer(&fake::avatar_url("alice"), Ok(PNG));
    let core = open_core(&sandbox, &fetcher);
    let cached = core
        .download_avatars_at(&[source("alice")], hour(0))
        .unwrap();
    assert_eq!(fetcher.take_requests(), [fake::avatar_url("alice")]);

    // Gone from GitHub (or not an image): not retried for a day; the old image stays.
    fetcher.answer(
        &fake::avatar_url("alice"),
        Err(FetchError::Failed("HTTP 404".into())),
    );
    fetcher.answer(&fake::avatar_url("bob"), Ok(b"<html>not an image</html>"));
    let avatars = core
        .download_avatars_at(&[source("alice"), source("bob")], hour(30))
        .unwrap();
    assert_eq!(
        fetcher.take_requests(),
        [fake::avatar_url("alice"), fake::avatar_url("bob")]
    );
    assert_eq!(avatars, cached);

    core.download_avatars_at(&[source("alice"), source("bob")], hour(40))
        .unwrap();
    assert!(fetcher.take_requests().is_empty());
}

#[test]
fn logins_are_case_insensitive() {
    let sandbox = Sandbox::new();
    let fetcher = Arc::new(StubFetcher::default());
    fetcher.answer(&fake::avatar_url("Alice"), Ok(PNG));
    let core = open_core(&sandbox, &fetcher);

    core.download_avatars_at(&[source("Alice")], hour(0))
        .unwrap();
    core.download_avatars_at(&[source("alice")], hour(1))
        .unwrap();

    assert_eq!(fetcher.take_requests(), [fake::avatar_url("Alice")]);
    let avatars = core.cached_avatars(&["ALICE".into()]).unwrap();
    assert_eq!(logins(&avatars), ["ALICE"]);
    assert_eq!(avatars[0].data_url, data_url(PNG, "image/png"));
}

#[test]
fn only_github_avatar_urls_are_downloaded() {
    let sandbox = Sandbox::new();
    let fetcher = Arc::new(StubFetcher::default());
    let core = open_core(&sandbox, &fetcher);

    let avatars = core
        .download_avatars_at(
            &[
                AvatarSource::new("eve", "https://example.com/eve.png"),
                AvatarSource::new("mallory", "http://avatars.githubusercontent.com/u/1"),
                AvatarSource::new("trudy", "file:///etc/hosts"),
                AvatarSource {
                    login: "nobody".into(),
                    url: None,
                },
            ],
            hour(0),
        )
        .unwrap();

    assert!(fetcher.take_requests().is_empty());
    assert!(avatars.is_empty());
}
