//! The background sync loop: one thread syncs followed PRs when the app starts, then every
//! [`SYNC_INTERVAL`] while it runs, and right away when "Sync now" asks. Only this thread syncs,
//! so two syncs never run at once. It emits [`SYNC_EVENT`] when a sync starts and when it
//! finishes, so the UI can show it and reload.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reviewer_core::{ErrorMessage, SyncReport};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

/// How often followed PRs sync in the background (the spec allows 2–5 minutes).
pub const SYNC_INTERVAL: Duration = Duration::from_secs(3 * 60);

/// Emitted with the [`SyncProgress`] when a sync starts and when it finishes.
pub const SYNC_EVENT: &str = "sync-progress";

/// What the UI shows about syncing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgress {
    pub syncing: bool,
    /// The last finished sync; `None` until the first one finishes.
    pub last: Option<SyncReport>,
    /// Set when the last sync couldn't run at all (the core didn't open, or local storage
    /// failed). Being offline isn't an error: it's in `last`.
    pub error: Option<ErrorMessage>,
}

pub struct SyncWorker {
    state: Mutex<WorkerState>,
    wake: Condvar,
}

struct WorkerState {
    requested: bool,
    syncing: bool,
    last: Option<SyncReport>,
    error: Option<ErrorMessage>,
}

impl Default for SyncWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncWorker {
    /// A worker whose first sync runs as soon as its thread starts.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(WorkerState {
                requested: true,
                syncing: false,
                last: None,
                error: None,
            }),
            wake: Condvar::new(),
        }
    }

    pub fn progress(&self) -> SyncProgress {
        let state = self.lock();
        SyncProgress {
            syncing: state.syncing || state.requested,
            last: state.last.clone(),
            error: state.error.clone(),
        }
    }

    /// "Sync now". While a sync runs, this does nothing: that sync's result is just as fresh.
    pub fn request(&self) -> SyncProgress {
        {
            let mut state = self.lock();
            if !state.syncing {
                state.requested = true;
                self.wake.notify_one();
            }
        }
        self.progress()
    }

    /// A sync that sees what GitHub shows now: the PR list just saw a followed PR move
    /// (`PullRequestList::followed_moved`). Unlike [`Self::request`], a running sync doesn't
    /// stand in for it (it may have polled before the push), so another one follows it.
    pub fn request_fresh(&self) {
        let mut state = self.lock();
        state.requested = true;
        self.wake.notify_one();
    }

    /// Blocks until a sync is requested or the interval has passed, then marks one as running.
    fn wait_for_turn(&self) {
        let deadline = Instant::now() + SYNC_INTERVAL;
        let mut state = self.lock();
        while !state.requested {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            state = self
                .wake
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        state.requested = false;
        state.syncing = true;
    }

    fn finish(&self, outcome: Result<SyncReport, ErrorMessage>) {
        let mut state = self.lock();
        state.syncing = false;
        match outcome {
            Ok(report) => {
                state.last = Some(report);
                state.error = None;
            }
            Err(error) => state.error = Some(error),
        }
    }

    fn lock(&self) -> MutexGuard<'_, WorkerState> {
        // The state is plain data, consistent at every step.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Starts the sync thread. The [`SyncWorker`] must already be managed by the app.
pub fn start(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("reviewer-sync".into())
        .spawn(move || run(&app));
    // Without the thread the app still works; "Sync now" just won't do anything.
    drop(spawned);
}

fn run(app: &AppHandle) {
    let worker = app.state::<SyncWorker>();
    loop {
        worker.wait_for_turn();
        let _ = app.emit(SYNC_EVENT, worker.progress());
        let outcome = app.state::<AppState>().core().and_then(|core| {
            core.sync_followed_pull_requests()
                .map_err(ErrorMessage::from)
        });
        worker.finish(outcome);
        let _ = app.emit(SYNC_EVENT, worker.progress());
    }
}
