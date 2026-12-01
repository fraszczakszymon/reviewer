//! Updates: Reviewer checks the latest release in its GitHub repository for a newer version and
//! installs it, with the updater plugin. The release's `latest.json` (written by
//! `scripts/release.sh`) names the version, its notes, and `Reviewer.app.tar.gz` with its
//! signature. Before it replaces the app, the plugin checks that signature against the public key
//! in `tauri.conf.json`, and checks that it was made for the version `latest.json` announces.
//!
//! The check is the one request to GitHub that isn't a catalog operation: an anonymous download
//! of a file from Reviewer's own public repository. It goes without the user's token or `gh`,
//! and says nothing about them beyond the app's version.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reviewer_core::ErrorMessage;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::state::AppState;

/// Emitted with an [`UpdateProgress`] as an update downloads, installs and restarts the app.
pub const UPDATE_EVENT: &str = "update-progress";

/// How long a check may take: it's one small file.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// How long the download may take in all: the app is tens of megabytes.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// How often the download's progress is reported.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// The update the last check found, for [`install`]. Managed by the app.
#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
}

impl Updates {
    fn found(&self) -> MutexGuard<'_, Option<Update>> {
        // Plain data, consistent at every step.
        self.found
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A newer version of Reviewer, as the UI shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    /// The version running now.
    pub current_version: String,
    /// What's new: its section of CHANGELOG.md (markdown).
    pub notes: Option<String>,
    /// When it was released (RFC 3339).
    pub date: Option<String>,
}

/// How installing an update goes.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum UpdateProgress {
    /// Bytes so far, out of `total` when the server said.
    Downloading { downloaded: u64, total: Option<u64> },
    /// Checking the signature and replacing the app.
    Installing,
    /// Waiting for a sync, publish or "Send now" that's running to finish, then restarting.
    Restarting,
}

/// Asks the latest release whether there's a newer version. `None`: this is the newest.
pub async fn check(app: &AppHandle) -> Result<Option<AvailableUpdate>, ErrorMessage> {
    let found = updater(app)?
        .check()
        .await
        .map_err(|error| failure("update_check", "Couldn't check for updates", error))?;
    let available = found.as_ref().map(|update| AvailableUpdate {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
        // As `latest.json` has it: RFC 3339.
        date: update
            .raw_json
            .get("pub_date")
            .and_then(|date| date.as_str())
            .map(str::to_owned),
    });
    *app.state::<Updates>().found() = found;
    Ok(available)
}

/// Downloads the update the last check found, replaces the app with it, and restarts. Only
/// returns on failure, with the running app as it was.
pub async fn install(app: AppHandle) -> Result<(), ErrorMessage> {
    ensure_installed_app()?;
    let mut update = app.state::<Updates>().found().clone().ok_or_else(|| {
        ErrorMessage::new(
            "update_gone",
            "There's no update to install. Check for updates again.",
        )
    })?;
    update.timeout = Some(DOWNLOAD_TIMEOUT);

    let mut downloaded = 0u64;
    let mut reported = Instant::now() - PROGRESS_INTERVAL;
    let emitter = app.clone();
    update
        .download_and_install(
            |chunk, total| {
                downloaded += chunk as u64;
                let done = total.is_some_and(|total| downloaded >= total);
                if done || reported.elapsed() >= PROGRESS_INTERVAL {
                    reported = Instant::now();
                    let progress = UpdateProgress::Downloading { downloaded, total };
                    let _ = emitter.emit(UPDATE_EVENT, progress);
                }
            },
            || {
                let _ = emitter.emit(UPDATE_EVENT, UpdateProgress::Installing);
            },
        )
        .await
        .map_err(|error| failure("update_install", "Couldn't install the update", error))?;

    let _ = app.emit(UPDATE_EVENT, UpdateProgress::Restarting);
    // The new app is in place. Restart once nothing is half-written, holding writes off so none
    // starts meanwhile (see `reviewer_core::quitting`).
    tauri::async_runtime::spawn_blocking(move || {
        let core = app.state::<AppState>().core();
        let _held = core.as_ref().map(|core| core.hold_writes());
        app.restart();
    })
    .await
    .map_err(|error| {
        ErrorMessage::new(
            "update_restart",
            format!("The update is installed, but Reviewer couldn't restart: {error}. Quit and open it again."),
        )
    })
}

fn updater(app: &AppHandle) -> Result<Updater, ErrorMessage> {
    let builder = app.updater_builder().timeout(CHECK_TIMEOUT);
    // Development builds can check a local `latest.json` instead, to try the whole flow.
    #[cfg(debug_assertions)]
    let builder = match std::env::var("REVIEWER_UPDATE_ENDPOINT") {
        Ok(endpoint) => {
            let endpoint = endpoint.parse().map_err(|error| {
                ErrorMessage::new(
                    "update_check",
                    format!("REVIEWER_UPDATE_ENDPOINT isn't a URL: {error}"),
                )
            })?;
            builder
                .endpoints(vec![endpoint])
                .map_err(|error| failure("update_check", "Couldn't check for updates", error))?
        }
        Err(_) => builder,
    };
    builder
        .build()
        .map_err(|error| failure("update_check", "Couldn't check for updates", error))
}

/// Refuses to install over anything but an installed Reviewer.app: the plugin replaces the
/// folder the executable is in, which in a development build is `target/debug`.
fn ensure_installed_app() -> Result<(), ErrorMessage> {
    let executable = std::env::current_exe().map_err(|error| {
        ErrorMessage::new(
            "update_install",
            format!("Couldn't find where Reviewer is installed: {error}"),
        )
    })?;
    if !is_in_app_bundle(&executable) {
        return Err(ErrorMessage::new(
            "update_not_installed",
            "This copy of Reviewer isn't an installed app (it's a development build), so it can't update itself.",
        ));
    }
    let path = executable.to_string_lossy();
    if path.starts_with("/Volumes/") || path.contains("/AppTranslocation/") {
        return Err(ErrorMessage::new(
            "update_not_installed",
            "Reviewer is running from its disk image or the Downloads folder, where it can't update itself. Move it to Applications, open it from there, and update again.",
        ));
    }
    Ok(())
}

/// `…/Reviewer.app/Contents/MacOS/<executable>`.
fn is_in_app_bundle(executable: &Path) -> bool {
    let mut folders = executable.ancestors().skip(1);
    let macos = folders.next().and_then(Path::file_name);
    let contents = folders.next().and_then(Path::file_name);
    let bundle = folders.next().and_then(Path::extension);
    macos.is_some_and(|name| name == "MacOS")
        && contents.is_some_and(|name| name == "Contents")
        && bundle.is_some_and(|extension| extension == "app")
}

fn failure(code: &str, what: &str, error: tauri_plugin_updater::Error) -> ErrorMessage {
    use tauri_plugin_updater::Error;
    let message = match error {
        Error::Reqwest(_) | Error::Network(_) => {
            format!("{what}: GitHub couldn't be reached. Check your connection and try again.")
        }
        // GitHub answered, but not with a `latest.json` (the latest release has none).
        Error::ReleaseNotFound => {
            format!("{what}: the latest release on GitHub has no update information.")
        }
        Error::Minisign(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => {
            format!(
                "{what}: the download isn't signed by Reviewer's release key, so it wasn't installed."
            )
        }
        error => format!("{what}: {error}"),
    };
    ErrorMessage::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_app_bundle_is_installed_over() {
        assert!(is_in_app_bundle(Path::new(
            "/Applications/Reviewer.app/Contents/MacOS/reviewer"
        )));
        assert!(!is_in_app_bundle(Path::new(
            "/Users/me/reviewer/target/debug/reviewer"
        )));
        assert!(!is_in_app_bundle(Path::new(
            "/Applications/Contents/MacOS/reviewer"
        )));
        assert!(!is_in_app_bundle(Path::new("reviewer")));
    }
}
