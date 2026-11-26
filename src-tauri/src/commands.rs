//! Tauri commands: one per core service method. Each runs the (synchronous) core off the main
//! thread and returns either the result or an [`ErrorMessage`] the UI shows.
//!
//! Keep these one-liners. Argument names are camelCase on the JS side (`src/lib/core.ts`).

use reviewer_core::AttachedFile;
use reviewer_core::CodeAt;
use reviewer_core::EditorLocation;
use reviewer_core::PullRequestThreads;
use reviewer_core::disk_usage::DiskUsage;
use reviewer_core::{AccessMode, ConnectionTest};
use reviewer_core::{AdoptedReview, PendingReviewCheck};
use reviewer_core::{Assignable, AssigneeChange, NoiseFile, NoiseSettings, TestSettings};
use reviewer_core::{AuditEntry, PublishFailure, PublishPreview, PublishProgress};
use reviewer_core::{Avatar, AvatarSource, CachedAttachment, ReviewData, SyncReport};
use reviewer_core::{
    BlockId, CatalogOperation, ContextRequest, Core, DiffCommits, DiffFile, DiffLine, DiffOptions,
    DiffView, Environment, ErrorMessage, FollowedPr, FullFileRequest, GitHubStatus, MatchScope,
    MoveReport, NewerRevision, PrFilter, PullRequestList, Registration, Repository, RepositoryId,
    ReviewProgress, ReviewState, RevisionCommit,
};
use reviewer_core::{Draft, DraftId, NewDraft, PullRequestDrafts};
use reviewer_core::{DraftTriage, TriageAction};
use reviewer_core::{
    FollowUp, FollowUpCostEstimate, FollowUpTarget, OrderingCostEstimate, PrOrdering,
};
use reviewer_core::{LlmSettings, PrLlmCost, UsageReport, UsageRun, llm::PricingView};
use reviewer_core::{
    NewOutboxItem, OutboxEdit, OutboxItem, OutboxItemId, PullRequestOutbox, SentNow,
};
use reviewer_core::{PrStructure, ReadingDirection};
use reviewer_core::{PublishRequest, PublishedReview};
use reviewer_llm::PricingTable;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::editors::{self, Editors};
use crate::github_token::{self, AccessStatus};
use crate::llm_key::{self, KeyStatus, KeyTest};
use crate::shell_path;
use crate::state::AppState;
use crate::sync::{SyncProgress, SyncWorker};
use crate::terminals::{self, Terminals};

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
    Terminal,
    Editor,
}

/// Installed terminal apps and the automatic choice, for Settings and the Open menu.
#[tauri::command]
pub async fn list_terminals() -> Result<Terminals, ErrorMessage> {
    tauri::async_runtime::spawn_blocking(terminals::detect)
        .await
        .map_err(|error| ErrorMessage::new("internal", error.to_string()))
}

/// Installed code editors and the automatic choice, for Settings and the Open menu.
#[tauri::command]
pub async fn list_editors() -> Result<Editors, ErrorMessage> {
    tauri::async_runtime::spawn_blocking(editors::detect)
        .await
        .map_err(|error| ErrorMessage::new("internal", error.to_string()))
}

/// Opens the repository's main clone (or, failing that, its first worktree) in Finder, a
/// terminal or an editor: `choice` is an id from [`list_terminals`] or [`list_editors`], or
/// `None` for the automatic choice.
/// Takes a repository id rather than a path, so the UI can only open registered repositories;
/// `folder` picks one of its worktrees and must be one of them.
#[tauri::command]
pub async fn open_repository(
    app: AppHandle,
    id: RepositoryId,
    target: OpenTarget,
    choice: Option<String>,
    folder: Option<String>,
) -> Result<(), ErrorMessage> {
    let repository = with_core(app, move |core| core.repository(id)).await?;
    let folder = match folder {
        Some(wanted) => repository
            .folders
            .iter()
            .find(|candidate| candidate.path == wanted)
            .map(|candidate| candidate.path.clone()),
        None => repository
            .folders
            .iter()
            .find(|folder| folder.is_main)
            .or_else(|| repository.folders.first())
            .map(|folder| folder.path.clone()),
    }
    .ok_or_else(|| {
        ErrorMessage::new(
            "folder_not_found",
            format!(
                "No local folder of {} was found. Was the clone moved or deleted?",
                repository.full_name
            ),
        )
    })?;
    tauri::async_runtime::spawn_blocking(move || match target {
        OpenTarget::Finder => std::process::Command::new("/usr/bin/open")
            .arg(&folder)
            .status()
            .map_err(|error| error.to_string())
            .and_then(|status| {
                status
                    .success()
                    .then_some(())
                    .ok_or_else(|| format!("Finder couldn't open {folder}."))
            }),
        OpenTarget::Terminal => terminals::open(&folder, choice.as_deref()).map(|_| ()),
        OpenTarget::Editor => editors::open(&folder, choice.as_deref()).map(|_| ()),
    })
    .await
    .map_err(|error| ErrorMessage::new("internal", error.to_string()))?
    .map_err(|message| ErrorMessage::new("open_failed", message))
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
    let list = with_core(app.clone(), move |core| {
        core.refresh_pull_request_list(repository_id, filter)
    })
    .await?;
    // A followed PR moved on GitHub: sync now, so its "New revision" shows without waiting for
    // the background sync (story 204). The sync's events reload the followed PRs.
    if !list.followed_moved.is_empty() {
        app.state::<SyncWorker>().request_fresh();
    }
    Ok(list)
}

// ─── Avatars ────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn cached_avatars(
    app: AppHandle,
    logins: Vec<String>,
) -> Result<Vec<Avatar>, ErrorMessage> {
    with_core(app, move |core| core.cached_avatars(&logins)).await
}

#[tauri::command]
pub async fn download_avatars(
    app: AppHandle,
    sources: Vec<AvatarSource>,
) -> Result<Vec<Avatar>, ErrorMessage> {
    with_core(app, move |core| core.download_avatars(&sources)).await
}

// ─── Disk usage ─────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn disk_usage(app: AppHandle) -> Result<DiskUsage, ErrorMessage> {
    with_core(app, move |core| core.disk_usage()).await
}

#[tauri::command]
pub async fn compact_database(app: AppHandle) -> Result<DiskUsage, ErrorMessage> {
    with_core(app, move |core| core.compact_database()).await
}

/// What this Mac has of attachments (images and videos in comments), by key. The files are
/// served to the webview by the asset protocol, scoped to the attachments folder.
#[tauri::command]
pub async fn cached_attachments(
    app: AppHandle,
    keys: Vec<String>,
) -> Result<Vec<CachedAttachment>, ErrorMessage> {
    with_core(app, move |core| core.cached_attachments(&keys)).await
}

/// Keeps an image or video pasted, dropped or attached into a comment box on PR `x-pr-number`
/// of repository `x-repository-id` on this Mac, until the comment is published (story 194). The
/// file's bytes are the request's raw body, so a video doesn't travel as JSON; its name is the
/// `x-file-name` header, URI-encoded.
#[tauri::command]
pub async fn attach_file(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<AttachedFile, ErrorMessage> {
    let invalid = |message: &str| ErrorMessage::new("invalid_attachment", message);
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(invalid("The file didn't arrive as bytes."));
    };
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let repository_id = header("x-repository-id")
        .and_then(|id| id.parse().ok())
        .map(RepositoryId)
        .ok_or_else(|| invalid("Which repository the file is for is missing."))?;
    let number: u64 = header("x-pr-number")
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| invalid("Which PR the file is for is missing."))?;
    let name = header("x-file-name")
        .and_then(|name| uri_decode(&name))
        .unwrap_or_default();
    let bytes = bytes.clone();
    with_core(app, move |core| {
        core.attach_file(repository_id, number, &name, &bytes)
    })
    .await
}

/// `decodeURIComponent`: `%XX` escapes to UTF-8. `None` when they don't make text.
fn uri_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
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
pub async fn review_data(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<ReviewData, ErrorMessage> {
    with_core(app, move |core| core.review_data(repository_id, number)).await
}

#[tauri::command]
pub async fn clear_review_data(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<ReviewData, ErrorMessage> {
    with_core(app, move |core| {
        core.clear_review_data(repository_id, number)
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

// ─── Conversation ───────────────────────────────────────────────────────────

#[tauri::command]
pub async fn conversation(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<reviewer_core::Conversation, ErrorMessage> {
    with_core(app, move |core| core.conversation(repository_id, number)).await
}

/// Opens a link from the conversation in the default browser (http and https only), so the
/// webview never navigates away from the app.
#[tauri::command]
pub async fn open_url(url: String) -> Result<(), ErrorMessage> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(ErrorMessage::new(
            "invalid_url",
            "Only web links can be opened.".to_string(),
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        std::process::Command::new("/usr/bin/open")
            .arg(&url)
            .status()
            .map_err(|error| error.to_string())
            .and_then(|status| {
                if status.success() {
                    Ok(())
                } else {
                    Err("The browser didn't open the link.".to_string())
                }
            })
    })
    .await
    .map_err(|error| ErrorMessage::new("internal", error.to_string()))?
    .map_err(|message| ErrorMessage::new("open_failed", message))
}

// ─── Diff viewer ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn diff_between(
    app: AppHandle,
    repository: RepositoryId,
    base_ref: String,
    head_ref: String,
    options: Option<DiffOptions>,
) -> Result<DiffView, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_between_with(
            repository,
            &base_ref,
            &head_ref,
            options.unwrap_or_default(),
        )
    })
    .await
}

#[tauri::command]
pub async fn diff_revision(
    app: AppHandle,
    repository: RepositoryId,
    commits: DiffCommits,
    options: Option<DiffOptions>,
) -> Result<DiffView, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_revision_with(
            repository,
            &commits.to_revision()?,
            options.unwrap_or_default(),
        )
    })
    .await
}

#[tauri::command]
pub async fn diff_file(
    app: AppHandle,
    repository: RepositoryId,
    commits: DiffCommits,
    path: String,
    options: Option<DiffOptions>,
) -> Result<DiffFile, ErrorMessage> {
    with_core(app, move |core| {
        core.diff_file_with(
            repository,
            &commits.to_revision()?,
            &path,
            options.unwrap_or_default(),
        )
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

/// The commits of a revision (a followed PR's Commits tab), oldest first. Works offline.
#[tauri::command]
pub async fn revision_commits(
    app: AppHandle,
    repository: RepositoryId,
    commits: DiffCommits,
) -> Result<Vec<RevisionCommit>, ErrorMessage> {
    with_core(app, move |core| {
        core.revision_commits(repository, &commits.to_revision()?)
    })
    .await
}

#[tauri::command]
pub async fn diff_full_file(
    app: AppHandle,
    repository: RepositoryId,
    request: FullFileRequest,
) -> Result<Vec<Vec<DiffLine>>, ErrorMessage> {
    with_core(app, move |core| core.diff_full_file(repository, &request)).await
}

// ─── Sync ───────────────────────────────────────────────────────────────────

/// "Sync now": wakes the background sync (see `crate::sync`) and returns at once. Progress and
/// the result arrive as `sync-progress` events.
#[tauri::command]
pub fn sync_now(app: AppHandle) -> SyncProgress {
    app.state::<SyncWorker>().request()
}

/// Brings one followed PR up to date now (after publishing a review).
#[tauri::command]
pub async fn sync_followed_pull_request(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<SyncReport, ErrorMessage> {
    with_core(app, move |core| {
        core.sync_followed_pull_request(repository_id, number)
    })
    .await
}

/// Queues a reaction to a comment or review of a PR in the outbox (W10 when it's sent), or
/// taking yours back; toggling back a queued one drops it. Returns the comment's reactions as
/// they show now.
#[tauri::command]
pub async fn queue_reaction(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    subject_id: String,
    content: reviewer_core::ReactionContent,
    reacted: bool,
) -> Result<Vec<reviewer_core::Reaction>, ErrorMessage> {
    with_core(app, move |core| {
        core.queue_reaction(repository_id, number, &subject_id, content, reacted)
    })
    .await
}

/// Whether a sync is running, and the last one's result.
#[tauri::command]
pub fn sync_progress(app: AppHandle) -> SyncProgress {
    app.state::<SyncWorker>().progress()
}

/// The "new revision" banner of a followed PR, or `None` when it's on its newest revision.
#[tauri::command]
pub async fn newer_revision(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<NewerRevision>, ErrorMessage> {
    with_core(app, move |core| core.newer_revision(repository_id, number)).await
}

// ─── Review state (applied change blocks) ───────────────────────────────────

#[tauri::command]
pub async fn review_state(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<ReviewState, ErrorMessage> {
    with_core(app, move |core| core.review_state(repository_id, number)).await
}

#[tauri::command]
pub async fn review_progress(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<ReviewProgress, ErrorMessage> {
    with_core(app, move |core| core.review_progress(repository_id, number)).await
}

#[tauri::command]
pub async fn apply_blocks(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    blocks: Vec<BlockId>,
) -> Result<ReviewState, ErrorMessage> {
    with_core(app, move |core| {
        core.apply_blocks(repository_id, number, &blocks)
    })
    .await
}

#[tauri::command]
pub async fn unapply_blocks(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    blocks: Vec<BlockId>,
) -> Result<ReviewState, ErrorMessage> {
    with_core(app, move |core| {
        core.unapply_blocks(repository_id, number, &blocks)
    })
    .await
}

#[tauri::command]
pub async fn noise_settings(
    app: AppHandle,
    repository_id: RepositoryId,
) -> Result<NoiseSettings, ErrorMessage> {
    with_core(app, move |core| core.noise_settings(repository_id)).await
}

#[tauri::command]
pub async fn set_noise_settings(
    app: AppHandle,
    repository_id: RepositoryId,
    settings: NoiseSettings,
) -> Result<NoiseSettings, ErrorMessage> {
    with_core(app, move |core| {
        core.set_noise_settings(repository_id, settings)
    })
    .await
}

#[tauri::command]
pub async fn reset_noise_settings(
    app: AppHandle,
    repository_id: RepositoryId,
) -> Result<NoiseSettings, ErrorMessage> {
    with_core(app, move |core| core.reset_noise_settings(repository_id)).await
}

#[tauri::command]
pub async fn noise_preview(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    settings: Option<NoiseSettings>,
) -> Result<Vec<NoiseFile>, ErrorMessage> {
    with_core(app, move |core| {
        core.noise_preview(repository_id, number, settings)
    })
    .await
}

/// Everyone who can be assigned to the repository's PRs (R12), you first.
#[tauri::command]
pub async fn assignable_users(
    app: AppHandle,
    repository_id: RepositoryId,
    refresh: bool,
) -> Result<Vec<Assignable>, ErrorMessage> {
    with_core(app, move |core| {
        core.assignable_users(repository_id, refresh)
    })
    .await
}

/// Assigns or unassigns someone on a PR (W9); assigning yourself also follows it.
#[tauri::command]
pub async fn set_pull_request_assignee(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    login: String,
    assigned: bool,
) -> Result<AssigneeChange, ErrorMessage> {
    with_core(app, move |core| {
        core.set_pull_request_assignee(repository_id, number, &login, assigned)
    })
    .await
}

#[tauri::command]
pub async fn test_settings(
    app: AppHandle,
    repository_id: RepositoryId,
) -> Result<TestSettings, ErrorMessage> {
    with_core(app, move |core| core.test_settings(repository_id)).await
}

#[tauri::command]
pub async fn set_test_settings(
    app: AppHandle,
    repository_id: RepositoryId,
    globs: Vec<String>,
) -> Result<TestSettings, ErrorMessage> {
    with_core(app, move |core| {
        core.set_test_settings(repository_id, globs)
    })
    .await
}

/// Moves a followed PR's review to its revision `revision` and re-checks applied state.
#[tauri::command]
pub async fn move_to_revision(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    revision: u32,
) -> Result<MoveReport, ErrorMessage> {
    with_core(app, move |core| {
        core.move_to_revision(repository_id, number, revision)
    })
    .await
}

/// Which applied records count in a repository's PRs (repository-wide or the same PR only).
#[tauri::command]
pub async fn applied_match_scope(
    app: AppHandle,
    repository_id: RepositoryId,
) -> Result<MatchScope, ErrorMessage> {
    with_core(app, move |core| core.applied_match_scope(repository_id)).await
}

#[tauri::command]
pub async fn set_applied_match_scope(
    app: AppHandle,
    repository_id: RepositoryId,
    scope: MatchScope,
) -> Result<MatchScope, ErrorMessage> {
    with_core(app, move |core| {
        core.set_applied_match_scope(repository_id, scope)
    })
    .await
}

// ─── Top-to-bottom view (structure) ─────────────────────────────────────────

/// The layers, modules, files and nodes of a followed PR's pinned revision. Works offline.
#[tauri::command]
pub async fn pr_structure(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    direction: Option<ReadingDirection>,
) -> Result<PrStructure, ErrorMessage> {
    with_core(app, move |core| {
        core.pr_structure(repository_id, number, direction.unwrap_or_default())
    })
    .await
}

// ─── Symbol search (⌘O) ─────────────────────────────────────────────────────

// `number`: a followed PR (its pinned head), or `None` for the main clone's checked-out commit.

/// Indexes the definitions of a PR's or the main clone's code (only files not read before). Offline.
#[tauri::command]
pub async fn index_symbols(
    app: AppHandle,
    repository_id: RepositoryId,
    number: Option<u64>,
) -> Result<reviewer_core::SymbolIndexStatus, ErrorMessage> {
    with_core(app, move |core| {
        core.index_symbols(repository_id, CodeAt::from_number(number))
    })
    .await
}

/// Definitions whose name matches `query`, best first. Offline.
#[tauri::command]
pub async fn search_symbols(
    app: AppHandle,
    repository_id: RepositoryId,
    number: Option<u64>,
    query: String,
    limit: Option<u32>,
) -> Result<reviewer_core::SymbolSearch, ErrorMessage> {
    with_core(app, move |core| {
        core.search_symbols(
            repository_id,
            CodeAt::from_number(number),
            &query,
            limit.unwrap_or(200),
        )
    })
    .await
}

/// Lines holding `query` in every file. Offline.
#[tauri::command]
pub async fn search_text(
    app: AppHandle,
    repository_id: RepositoryId,
    number: Option<u64>,
    query: String,
) -> Result<reviewer_core::TextSearch, ErrorMessage> {
    with_core(app, move |core| {
        core.search_text(repository_id, CodeAt::from_number(number), &query)
    })
    .await
}

/// Files whose path matches `query`, best first (⌘⇧O). Offline.
#[tauri::command]
pub async fn search_files(
    app: AppHandle,
    repository_id: RepositoryId,
    number: Option<u64>,
    query: String,
    limit: Option<u32>,
) -> Result<reviewer_core::FileSearch, ErrorMessage> {
    with_core(app, move |core| {
        core.search_files(
            repository_id,
            CodeAt::from_number(number),
            &query,
            limit.unwrap_or(200),
        )
    })
    .await
}

/// A file, for the symbol viewer. Offline.
#[tauri::command]
pub async fn symbol_file(
    app: AppHandle,
    repository_id: RepositoryId,
    number: Option<u64>,
    path: String,
) -> Result<reviewer_core::SymbolFile, ErrorMessage> {
    with_core(app, move |core| {
        core.symbol_file(repository_id, CodeAt::from_number(number), &path)
    })
    .await
}

// ─── Drafts (local review comments) ─────────────────────────────────────────

#[tauri::command]
pub async fn create_draft(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    draft: NewDraft,
) -> Result<Draft, ErrorMessage> {
    with_core(app, move |core| {
        core.create_draft(repository_id, number, &draft)
    })
    .await
}

#[tauri::command]
pub async fn update_draft(
    app: AppHandle,
    id: DraftId,
    body: String,
) -> Result<Draft, ErrorMessage> {
    with_core(app, move |core| core.update_draft(id, &body)).await
}

#[tauri::command]
pub async fn delete_draft(app: AppHandle, id: DraftId) -> Result<(), ErrorMessage> {
    with_core(app, move |core| core.delete_draft(id)).await
}

#[tauri::command]
pub async fn pull_request_drafts(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Vec<Draft>, ErrorMessage> {
    with_core(app, move |core| {
        core.pull_request_drafts(repository_id, number)
    })
    .await
}

#[tauri::command]
pub async fn list_drafts(app: AppHandle) -> Result<Vec<PullRequestDrafts>, ErrorMessage> {
    with_core(app, |core| core.list_drafts()).await
}

// ─── Draft triage (ticket 16) ───────────────────────────────────────────────

#[tauri::command]
pub async fn draft_triage(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<DraftTriage, ErrorMessage> {
    with_core(app, move |core| core.draft_triage(repository_id, number)).await
}

#[tauri::command]
pub async fn resolve_draft(
    app: AppHandle,
    id: DraftId,
    action: TriageAction,
) -> Result<Option<Draft>, ErrorMessage> {
    with_core(app, move |core| core.resolve_draft(id, &action)).await
}

// ─── Editor launcher (ticket 13) ────────────────────────────────────────────

/// Where a file of a followed PR opens: your worktree at the pinned head, or Reviewer's managed
/// worktree (created on demand).
#[tauri::command]
pub async fn editor_location(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    path: String,
    line: Option<u32>,
) -> Result<EditorLocation, ErrorMessage> {
    with_core(app, move |core| {
        core.editor_location(repository_id, number, &path, line)
    })
    .await
}

// ─── Review threads (existing GitHub threads, placed on the pinned revision) ─

#[tauri::command]
pub async fn pull_request_threads(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<PullRequestThreads, ErrorMessage> {
    with_core(app, move |core| {
        core.pull_request_threads(repository_id, number)
    })
    .await
}

/// What "Open in <editor>" did: which editor, and where.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedInEditor {
    /// The editor's name.
    pub editor: String,
    pub location: EditorLocation,
}

/// Opens a file of a followed PR at `line` in the editor `choice` (an id from [`list_editors`],
/// or `None` for the automatic choice), in the folder [`editor_location`] picks.
#[tauri::command]
pub async fn open_in_editor(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    path: String,
    line: Option<u32>,
    choice: Option<String>,
) -> Result<OpenedInEditor, ErrorMessage> {
    let location = with_core(app, move |core| {
        core.editor_location(repository_id, number, &path, line)
    })
    .await?;
    let target = location.clone();
    let editor = tauri::async_runtime::spawn_blocking(move || {
        editors::open_file(
            &target.folder,
            &target.file,
            target.line,
            choice.as_deref(),
            &shell_path::enriched_path(),
        )
    })
    .await
    .map_err(|error| ErrorMessage::new("internal", error.to_string()))?
    .map_err(|message| ErrorMessage::new("open_failed", message))?;
    Ok(OpenedInEditor { editor, location })
}

#[tauri::command]
pub async fn mark_pull_request_opened(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<(), ErrorMessage> {
    with_core(app, move |core| {
        core.mark_pull_request_opened(repository_id, number)
    })
    .await
}

// ─── Adopting a pending review started on github.com (ticket 19) ────────────

/// Your pending review on github.com adopted on a followed PR, as of the last check (works
/// offline).
#[tauri::command]
pub async fn adopted_review(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<AdoptedReview>, ErrorMessage> {
    with_core(app, move |core| core.adopted_review(repository_id, number)).await
}

/// Asks GitHub for your pending review on a followed PR (R10) and imports what's new in it.
#[tauri::command]
pub async fn check_pending_review(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<PendingReviewCheck, ErrorMessage> {
    with_core(app, move |core| {
        core.check_pending_review(repository_id, number)
    })
    .await
}

// ─── Publishing (ticket 17) ─────────────────────────────────────────────────

/// Emitted with a [`PublishProgressEvent`] as each step of a publish starts.
pub const PUBLISH_EVENT: &str = "publish-progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishProgressEvent {
    pub repository_id: RepositoryId,
    pub number: u64,
    pub progress: PublishProgress,
}

/// Exactly what publishing would send (works offline; nothing reaches GitHub).
#[tauri::command]
pub async fn publish_preview(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    request: PublishRequest,
) -> Result<PublishPreview, ErrorMessage> {
    with_core(app, move |core| {
        core.publish_preview(repository_id, number, &request)
    })
    .await
}

/// Publishes a PR's drafts as one review. Progress arrives as `publish-progress` events; a
/// refusal or failure comes back as a [`PublishFailure`]. On success the background sync is
/// woken, so the new threads and the review show.
#[tauri::command]
pub async fn publish_review(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    request: PublishRequest,
) -> Result<PublishedReview, PublishFailure> {
    let handle = app.clone();
    let published = tauri::async_runtime::spawn_blocking(move || {
        let core = handle.state::<AppState>().core()?;
        core.publish_review_with_progress(repository_id, number, &request, &mut |progress| {
            let event = PublishProgressEvent {
                repository_id,
                number,
                progress,
            };
            let _ = handle.emit(PUBLISH_EVENT, event);
        })
        .map_err(PublishFailure::from)
    })
    .await
    .map_err(|error| {
        PublishFailure::from(ErrorMessage::new(
            "internal",
            format!("Publishing stopped unexpectedly: {error}. Your drafts are kept."),
        ))
    })??;
    app.state::<SyncWorker>().request();
    Ok(published)
}

/// The most recent writes to GitHub, newest first (Settings › GitHub access).
#[tauri::command]
pub async fn audit_log(
    app: AppHandle,
    limit: Option<usize>,
) -> Result<Vec<AuditEntry>, ErrorMessage> {
    with_core(app, move |core| core.audit_log(limit.unwrap_or(200))).await
}

// ─── Outbox (ticket 18): queued replies, resolve actions and top-level comments ─

/// Queues a reply, resolve action or top-level comment (works offline).
#[tauri::command]
pub async fn queue_outbox_item(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    item: NewOutboxItem,
) -> Result<OutboxItem, ErrorMessage> {
    with_core(app, move |core| {
        core.queue_outbox_item(repository_id, number, &item)
    })
    .await
}

#[tauri::command]
pub async fn update_outbox_item(
    app: AppHandle,
    id: OutboxItemId,
    edit: OutboxEdit,
) -> Result<OutboxItem, ErrorMessage> {
    with_core(app, move |core| core.update_outbox_item(id, &edit)).await
}

#[tauri::command]
pub async fn delete_outbox_item(app: AppHandle, id: OutboxItemId) -> Result<(), ErrorMessage> {
    with_core(app, move |core| core.delete_outbox_item(id)).await
}

#[tauri::command]
pub async fn pull_request_outbox(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Vec<OutboxItem>, ErrorMessage> {
    with_core(app, move |core| {
        core.pull_request_outbox(repository_id, number)
    })
    .await
}

#[tauri::command]
pub async fn list_outbox(app: AppHandle) -> Result<Vec<PullRequestOutbox>, ErrorMessage> {
    with_core(app, |core| core.list_outbox()).await
}

/// "Send now" for what's in a reply or comment box (or ⌥-click resolve): posted right away,
/// refused while offline.
#[tauri::command]
pub async fn send_now(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    item: NewOutboxItem,
) -> Result<SentNow, ErrorMessage> {
    with_core(app, move |core| core.send_now(repository_id, number, &item)).await
}

/// "Send now" for a queued item; it leaves the outbox once it's on GitHub.
#[tauri::command]
pub async fn send_outbox_item_now(
    app: AppHandle,
    id: OutboxItemId,
) -> Result<SentNow, ErrorMessage> {
    with_core(app, move |core| core.send_outbox_item_now(id)).await
}

// ─── LLM settings, the Anthropic key and the cost ledger (tickets 26 and 30) ────

/// Runs a blocking Keychain call off the main thread.
async fn blocking<T, F>(f: F) -> Result<T, ErrorMessage>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ErrorMessage> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|error| {
            ErrorMessage::new(
                "internal",
                format!("The operation stopped unexpectedly: {error}"),
            )
        })?
}

/// Whether a key is saved in the Keychain, and its last four characters, as recorded: never
/// reads the key, so it never prompts (story 203).
#[tauri::command]
pub async fn llm_key_status(app: AppHandle) -> Result<KeyStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        llm_key::status(&core)
    })
    .await
}

/// Saves the key in the Keychain and rebuilds the LLM provider with it.
#[tauri::command]
pub async fn set_llm_key(app: AppHandle, key: String) -> Result<KeyStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        llm_key::save(&core, &key)
    })
    .await
}

#[tauri::command]
pub async fn delete_llm_key(app: AppHandle) -> Result<KeyStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        llm_key::delete(&core)
    })
    .await
}

/// "Test key": one token-counting request, only when the user clicks it.
#[tauri::command]
pub async fn test_llm_key(app: AppHandle) -> Result<KeyTest, ErrorMessage> {
    blocking(move || {
        let model = app
            .state::<AppState>()
            .core()?
            .llm_settings()
            .map_err(ErrorMessage::from)?
            .model;
        llm_key::test(model.id())
    })
    .await
}

#[tauri::command]
pub async fn llm_settings(app: AppHandle) -> Result<LlmSettings, ErrorMessage> {
    with_core(app, |core| core.llm_settings()).await
}

#[tauri::command]
pub async fn set_llm_settings(
    app: AppHandle,
    settings: LlmSettings,
) -> Result<LlmSettings, ErrorMessage> {
    with_core(app, move |core| {
        core.set_llm_settings(settings)?;
        core.llm_settings()
    })
    .await
}

/// The pricing table in effect, with whether it is the user's override.
#[tauri::command]
pub async fn llm_pricing(app: AppHandle) -> Result<PricingView, ErrorMessage> {
    with_core(app, |core| core.pricing()).await
}

/// Saves edited prices; they apply to later runs only.
#[tauri::command]
pub async fn set_llm_pricing(
    app: AppHandle,
    table: PricingTable,
) -> Result<PricingView, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        let view = core.set_pricing(table).map_err(ErrorMessage::from)?;
        llm_key::apply_to_core(&core)?;
        Ok(view)
    })
    .await
}

#[tauri::command]
pub async fn reset_llm_pricing(app: AppHandle) -> Result<PricingView, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        let view = core.reset_pricing().map_err(ErrorMessage::from)?;
        llm_key::apply_to_core(&core)?;
        Ok(view)
    })
    .await
}

/// What a PR has cost so far (the PR header).
#[tauri::command]
pub async fn pr_llm_cost(
    app: AppHandle,
    repository: String,
    number: u64,
) -> Result<PrLlmCost, ErrorMessage> {
    with_core(app, move |core| core.pr_llm_cost(&repository, number)).await
}

/// Totals and breakdowns for `from_unix <= created < to_unix`; days in the viewer's time zone.
#[tauri::command]
pub async fn usage_report(
    app: AppHandle,
    from_unix: i64,
    to_unix: i64,
    utc_offset_minutes: i32,
) -> Result<UsageReport, ErrorMessage> {
    with_core(app, move |core| {
        core.usage_report(from_unix, to_unix, utc_offset_minutes)
    })
    .await
}

#[tauri::command]
pub async fn usage_runs(
    app: AppHandle,
    limit: u32,
    repository: Option<String>,
    number: Option<u64>,
) -> Result<Vec<UsageRun>, ErrorMessage> {
    with_core(app, move |core| {
        let pr = repository.as_deref().zip(number);
        core.usage_runs(limit, pr)
    })
    .await
}

/// Settings › GitHub access: the mode (`gh` or token), read-only state and the token's last
/// four characters. Never the token.
#[tauri::command]
pub async fn github_access_status(app: AppHandle) -> Result<AccessStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        github_token::status(&core)
    })
    .await
}

/// Switches between the `gh` login and the Keychain token, rebuilding the core's GitHub client.
#[tauri::command]
pub async fn set_github_access_mode(
    app: AppHandle,
    mode: AccessMode,
) -> Result<AccessStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        if mode == AccessMode::Pat && !github_token::token_status()?.set {
            return Err(ErrorMessage::new(
                "invalid_github_token",
                "Paste a GitHub token first, then switch to it.",
            ));
        }
        github_token::apply_to_core(&core, mode)?;
        github_token::status(&core)
    })
    .await
}

/// Saves the token in the Keychain. In token mode the client is rebuilt with it, and read-only
/// mode is cleared (a new token is presumed able to write until "Test connection" or a write
/// says otherwise).
#[tauri::command]
pub async fn save_github_token(
    app: AppHandle,
    token: String,
) -> Result<AccessStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        github_token::save(&token)?;
        core.set_github_read_only(false);
        github_token::apply_stored_mode(&core)?;
        github_token::status(&core)
    })
    .await
}

/// Removes the token from the Keychain; token mode falls back to the `gh` login.
#[tauri::command]
pub async fn delete_github_token(app: AppHandle) -> Result<AccessStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        github_token::delete()?;
        github_token::apply_to_core(&core, AccessMode::Gh)?;
        github_token::status(&core)
    })
    .await
}

/// Marks the credentials read-only (or writable again).
#[tauri::command]
pub async fn set_github_read_only(
    app: AppHandle,
    read_only: bool,
) -> Result<AccessStatus, ErrorMessage> {
    blocking(move || {
        let core = app.state::<AppState>().core()?;
        core.set_github_read_only(read_only);
        github_token::status(&core)
    })
    .await
}

/// "Test connection": every read operation (R1-R11) against one PR. Never writes.
#[tauri::command]
pub async fn test_github_connection(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<ConnectionTest, ErrorMessage> {
    with_core(app, move |core| {
        core.test_github_connection(repository_id, number)
    })
    .await
}

// ─── Ordering runs and follow-up questions (tickets 26–29) ──────────────────────
// Only `run_ordering` and `ask_followup` spend money, and only when the reviewer clicks.

/// The stored ordering for the pinned revision (or the latest one, marked stale). No LLM call.
#[tauri::command]
pub async fn ordering(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<Option<PrOrdering>, ErrorMessage> {
    with_core(app, move |core| core.ordering(repository_id, number)).await
}

/// Token count and estimated cost of an ordering run (token-counting endpoint, free).
#[tauri::command]
pub async fn estimate_ordering(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<OrderingCostEstimate, ErrorMessage> {
    with_core(app, move |core| {
        core.estimate_ordering(repository_id, number)
    })
    .await
}

/// One ordering run of the pinned revision: the reviewer confirmed the estimate.
#[tauri::command]
pub async fn run_ordering(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
) -> Result<PrOrdering, ErrorMessage> {
    with_core(app, move |core| core.run_ordering(repository_id, number)).await
}

#[tauri::command]
pub async fn set_explanation_dismissed(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    ordering_id: i64,
    node_id: String,
    dismissed: bool,
) -> Result<(), ErrorMessage> {
    with_core(app, move |core| {
        core.set_explanation_dismissed(repository_id, number, ordering_id, &node_id, dismissed)
    })
    .await
}

/// What a follow-up would cost (higher when the cached conversation has expired).
#[tauri::command]
pub async fn estimate_followup(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    target: FollowUpTarget,
    question: String,
) -> Result<FollowUpCostEstimate, ErrorMessage> {
    with_core(app, move |core| {
        core.estimate_followup(repository_id, number, &target, &question)
    })
    .await
}

/// A follow-up question, continuing the ordering run's cached conversation.
#[tauri::command]
pub async fn ask_followup(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    target: FollowUpTarget,
    question: String,
) -> Result<FollowUp, ErrorMessage> {
    with_core(app, move |core| {
        core.ask_followup(repository_id, number, &target, &question)
    })
    .await
}

#[tauri::command]
pub async fn delete_followup(
    app: AppHandle,
    repository_id: RepositoryId,
    number: u64,
    ordering_id: i64,
    followup_id: i64,
) -> Result<(), ErrorMessage> {
    with_core(app, move |core| {
        core.delete_followup(repository_id, number, ordering_id, followup_id)
    })
    .await
}

// ─── Find (⌘F across a PR) ──────────────────────────────────────────────────

/// The unchanged lines of a diff's changed files that hold a phrase (`git grep` on the head
/// commit). Works offline.
#[tauri::command]
pub async fn find_in_revision(
    app: AppHandle,
    repository: RepositoryId,
    request: reviewer_core::FindRequest,
) -> Result<reviewer_core::FindResult, ErrorMessage> {
    with_core(app, move |core| core.find_in_revision(repository, &request)).await
}
