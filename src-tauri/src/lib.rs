//! The Tauri shell. Deliberately thin: it captures the user's shell PATH, opens the core service
//! with the app's Application Support directory, and exposes core methods as Tauri commands.
//! No business logic lives here (see `reviewer-core`).

mod apps;
mod commands;
mod editors;
mod github_token;
mod llm_key;
mod shell_path;
mod state;
mod sync;
mod terminals;

use tauri::Manager;

use state::AppState;
use sync::SyncWorker;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // `~/Library/Application Support/io.fraszczakszymon.reviewer`.
            let data_dir = app.path().app_data_dir().map_err(|e| e.to_string());
            app.manage(AppState::new(data_dir));

            // Capturing the shell PATH and opening the database takes a moment; start it now, off
            // the main thread, so the first command finds the core ready.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let _ = handle.state::<AppState>().core();
            });

            // Followed PRs sync in the background while the app runs (ticket 10).
            app.manage(SyncWorker::new());
            sync::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::environment,
            commands::github_status,
            commands::github_access_status,
            commands::set_github_access_mode,
            commands::save_github_token,
            commands::delete_github_token,
            commands::set_github_read_only,
            commands::test_github_connection,
            commands::refresh_repository_details,
            commands::operation_catalog,
            commands::list_repositories,
            commands::register_repository,
            commands::remove_repository,
            commands::open_repository,
            commands::list_terminals,
            commands::list_editors,
            commands::pull_request_list,
            commands::refresh_pull_request_list,
            commands::cached_avatars,
            commands::download_avatars,
            commands::disk_usage,
            commands::compact_database,
            commands::cached_attachments,
            commands::attach_file,
            commands::follow_pull_request,
            commands::unfollow_pull_request,
            commands::review_data,
            commands::clear_review_data,
            commands::list_followed_pull_requests,
            commands::followed_pull_request,
            commands::conversation,
            commands::open_url,
            commands::diff_between,
            commands::diff_revision,
            commands::diff_file,
            commands::diff_context,
            commands::diff_full_file,
            commands::revision_commits,
            commands::sync_now,
            commands::sync_followed_pull_request,
            commands::queue_reaction,
            commands::sync_progress,
            commands::newer_revision,
            commands::review_state,
            commands::review_progress,
            commands::apply_blocks,
            commands::unapply_blocks,
            commands::noise_settings,
            commands::set_noise_settings,
            commands::reset_noise_settings,
            commands::noise_preview,
            commands::test_settings,
            commands::assignable_users,
            commands::set_pull_request_assignee,
            commands::set_test_settings,
            commands::move_to_revision,
            commands::applied_match_scope,
            commands::set_applied_match_scope,
            commands::pr_structure,
            commands::index_symbols,
            commands::search_symbols,
            commands::search_text,
            commands::search_files,
            commands::symbol_file,
            commands::create_draft,
            commands::update_draft,
            commands::delete_draft,
            commands::pull_request_drafts,
            commands::list_drafts,
            commands::draft_triage,
            commands::resolve_draft,
            commands::editor_location,
            commands::open_in_editor,
            commands::pull_request_threads,
            commands::mark_pull_request_opened,
            commands::publish_preview,
            commands::publish_review,
            commands::audit_log,
            commands::adopted_review,
            commands::check_pending_review,
            commands::queue_outbox_item,
            commands::update_outbox_item,
            commands::delete_outbox_item,
            commands::pull_request_outbox,
            commands::list_outbox,
            commands::send_now,
            commands::send_outbox_item_now,
            commands::llm_key_status,
            commands::set_llm_key,
            commands::delete_llm_key,
            commands::test_llm_key,
            commands::llm_settings,
            commands::set_llm_settings,
            commands::llm_pricing,
            commands::set_llm_pricing,
            commands::reset_llm_pricing,
            commands::pr_llm_cost,
            commands::usage_report,
            commands::usage_runs,
            commands::ordering,
            commands::estimate_ordering,
            commands::run_ordering,
            commands::set_explanation_dismissed,
            commands::estimate_followup,
            commands::ask_followup,
            commands::delete_followup,
            commands::find_in_revision,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Reviewer");
}
