//! Quitting without cutting anything off (the app restarts this way to finish an update):
//! [`Core::hold_writes`] waits for the writes that take more than one step to finish (a sync, a
//! follow or unfollow, a publish or "Send now"), then keeps new ones from starting while its
//! guard lives. The app quits while holding it, so it never leaves a review half-published on
//! GitHub or a PR's refs half-written. Everything else is a single SQLite transaction, which a
//! quit can't split.

use std::sync::{Mutex, MutexGuard};

use crate::Core;

/// While it lives, no sync, follow, unfollow, publish or "Send now" runs; ones that start wait.
pub struct WritesHeld<'a> {
    _sync: MutexGuard<'a, ()>,
    _publish: MutexGuard<'a, ()>,
    _follow: MutexGuard<'a, ()>,
}

impl Core {
    /// Blocks until the running sync, follow, unfollow, publish or "Send now" (if any) finishes,
    /// then holds them all off until the guard drops. See the module docs.
    pub fn hold_writes(&self) -> WritesHeld<'_> {
        // In the order the core nests them (a sync takes the follow lock while it records a
        // revision), so this can't deadlock with an operation that's running.
        WritesHeld {
            _sync: lock(&self.sync_lock),
            _publish: lock(&self.publish_lock),
            _follow: self.follow_guard(),
        }
    }
}

/// The locks guard no data, so a poisoned one is as good as any.
fn lock(mutex: &Mutex<()>) -> MutexGuard<'_, ()> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
