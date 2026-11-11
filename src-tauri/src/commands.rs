//! Tauri commands: one per core service method. Each runs the (synchronous) core off the main
//! thread and returns either the result or an [`ErrorMessage`] the UI shows.
//!
//! Keep these one-liners. Argument names are camelCase on the JS side (`src/lib/core.ts`).

use reviewer_core::{
    CatalogOperation, Core, Environment, ErrorMessage, FollowedPr, GitHubStatus, PrFilter,
    PullRequestList, Registration, Repository, RepositoryId,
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

// ─── PR list ────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn pull_request_list(
    app: AppHandle,
    repository_id: RepositoryId,
    filter: PrFilter,
) -> Result<PullRequestList, ErrorMessage> {
    with_core(app, move |core| {
        core.pull_request_list(repository_id, filter)
    })
    .await
}

#[tauri::command]
pub async fn refresh_pull_request_list(
    app: AppHandle,
    repository_id: RepositoryId,
    filter: PrFilter,
) -> Result<PullRequestList, ErrorMessage> {
    with_core(app, move |core| {
        core.refresh_pull_request_list(repository_id, filter)
    })
    .await
}

// ─── Followed PRs ───────────────────────────────────────────────────────────

#[tauri::command]
pub async fn follow_pull_request(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<FollowedPr, ErrorMessage> {
    with_core(app, move |core| {
        core.follow_pull_request(repository_id, number)
    })
    .await
}

#[tauri::command]
pub async fn unfollow_pull_request(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<(), ErrorMessage> {
    with_core(app, move |core| {
        core.unfollow_pull_request(repository_id, number)
    })
    .await
}

#[tauri::command]
pub async fn list_followed_pull_requests(app: AppHandle) -> Result<Vec<FollowedPr>, ErrorMessage> {
    with_core(app, |core| core.list_followed_pull_requests()).await
}

#[tauri::command]
pub async fn followed_pull_request(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<FollowedPr, ErrorMessage> {
    with_core(app, move |core| {
        core.followed_pull_request(repository_id, number)
    })
    .await
}
