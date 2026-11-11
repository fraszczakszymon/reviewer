//! Tauri commands: one per core service method. Each runs the (synchronous) core off the main
//! thread and returns either the result or an [`ErrorMessage`] the UI shows.
//!
//! Keep these one-liners. Argument names are camelCase on the JS side (`src/lib/core.ts`).

use reviewer_core::{
    CatalogOperation, ContextRequest, Core, DiffCommits, DiffFile, DiffLine, DiffView, Environment,
    ErrorMessage, FullFileRequest, GitHubStatus, Registration, Repository, RepositoryId,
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

#[tauri::command]
pub async fn remove_repository(app: AppHandle, id: RepositoryId) -> Result<(), ErrorMessage> {
    with_core(app, move |core| core.remove_repository(id)).await
}

// ─── Diff viewer ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn diff_between(
    app: AppHandle,
    repository: RepositoryId,
    base_ref: String,
    head_ref: String,
) -> Result<DiffView, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_between(repository, &base_ref, &head_ref)
    })
    .await
}

#[tauri::command]
pub async fn diff_revision(
    app: AppHandle,
    repository: RepositoryId,
    commits: DiffCommits,
) -> Result<DiffView, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_revision(repository, &commits.to_revision()?)
    })
    .await
}

#[tauri::command]
pub async fn diff_file(
    app: AppHandle,
    repository: RepositoryId,
    commits: DiffCommits,
    path: String,
) -> Result<DiffFile, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_file(repository, &commits.to_revision()?, &path)
    })
    .await
}

#[tauri::command]
pub async fn diff_context(
    app: AppHandle,
    repository: RepositoryId,
    request: ContextRequest,
) -> Result<Vec<DiffLine>, ErrorMessage> {
    with_core(app, move |core| core.diff_context(repository, &request)).await
}

#[tauri::command]
pub async fn diff_full_file(
    app: AppHandle,
    repository: RepositoryId,
    request: FullFileRequest,
) -> Result<Vec<Vec<DiffLine>>, ErrorMessage> {
    with_core(app, move |core| core.diff_full_file(repository, &request)).await
}
