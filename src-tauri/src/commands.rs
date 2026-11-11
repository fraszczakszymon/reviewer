//! Tauri commands: one per core service method. Each runs the (synchronous) core off the main
//! thread and returns either the result or an [`ErrorMessage`] the UI shows.
//!
//! Keep these one-liners. Argument names are camelCase on the JS side (`src/lib/core.ts`).

use reviewer_core::{
    CatalogOperation, Core, Environment, ErrorMessage, GitHubStatus, Registration, Repository,
    RepositoryId,
};
use tauri::{AppHandle, Manager};

use crate::state::AppState;

async fn with_core<T, F>(app: AppHandle, f: F) -> Result<T, ErrorMessage>
where
    T: Send + 'static,
    F: FnOnce(&Core) -> reviewer_core::Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let core = app.state::<AppState>().core()?;
        f(&core).map_err(ErrorMessage::from)
    })
    .await
    .map_err(|error| {
        ErrorMessage::new(
            "internal",
            format!("The operation stopped unexpectedly: {error}"),
        )
    })?
}

#[tauri::command]
pub async fn environment(app: AppHandle) -> Result<Environment, ErrorMessage> {
    with_core(app, |core| Ok(core.environment())).await
}

#[tauri::command]
pub async fn github_status(app: AppHandle) -> Result<GitHubStatus, ErrorMessage> {
    with_core(app, |core| Ok(core.github_status())).await
}

#[tauri::command]
pub async fn refresh_repository_details(app: AppHandle) -> Result<Vec<Repository>, ErrorMessage> {
    with_core(app, |core| core.refresh_repository_details()).await
}

#[tauri::command]
pub async fn operation_catalog(app: AppHandle) -> Result<Vec<CatalogOperation>, ErrorMessage> {
    with_core(app, |core| Ok(core.operation_catalog())).await
}

#[tauri::command]
pub async fn list_repositories(app: AppHandle) -> Result<Vec<Repository>, ErrorMessage> {
    with_core(app, |core| core.list_repositories()).await
}

#[tauri::command]
pub async fn register_repository(
    app: AppHandle,
    path: String,
) -> Result<Registration, ErrorMessage> {
    with_core(app, move |core| core.register_repository(&path)).await
}

/// Where "Open" sends a repository's folder.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenTarget {
    Finder,
    /// Terminal.app. A choice of terminal can come with the editor setting (ticket 13).
    Terminal,
}

impl OpenTarget {
    fn label(self) -> &'static str {
        match self {
            OpenTarget::Finder => "Finder",
            OpenTarget::Terminal => "Terminal",
        }
    }
}

/// Opens the repository's main clone (or, failing that, its first worktree) in Finder or
/// Terminal. Takes an id rather than a path, so the UI can only open folders of registered
/// repositories.
#[tauri::command]
pub async fn open_repository(
    app: AppHandle,
    id: RepositoryId,
    target: OpenTarget,
) -> Result<(), ErrorMessage> {
    let repository = with_core(app, move |core| core.repository(id)).await?;
    let folder = repository
        .folders
        .iter()
        .find(|folder| folder.is_main)
        .or_else(|| repository.folders.first())
        .ok_or_else(|| {
            ErrorMessage::new(
                "folder_not_found",
                format!(
                    "No local folder of {} was found. Was the clone moved or deleted?",
                    repository.full_name
                ),
            )
        })?;
    let mut open = std::process::Command::new("/usr/bin/open");
    if let OpenTarget::Terminal = target {
        open.args(["-a", "Terminal"]);
    }
    let status = open.arg(&folder.path).status().map_err(|error| {
        ErrorMessage::new(
            "open_failed",
            format!("Couldn't open {}: {error}", target.label()),
        )
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(ErrorMessage::new(
            "open_failed",
            format!("{} couldn't open {}.", target.label(), folder.path),
        ))
    }
}

#[tauri::command]
pub async fn remove_repository(app: AppHandle, id: RepositoryId) -> Result<(), ErrorMessage> {
    with_core(app, move |core| core.remove_repository(id)).await
}
