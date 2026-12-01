//! Holding writes off so the app can quit (to finish an update) without cutting one off,
//! driven through the core service API.

mod support;

use std::sync::mpsc;
use std::time::Duration;

use support::Sandbox;

/// A sync that starts while writes are held waits for them to be let go, then runs.
#[test]
fn a_sync_waits_while_writes_are_held() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();
    let core = &core;
    let (done, finished) = mpsc::channel();

    std::thread::scope(|scope| {
        let held = core.hold_writes();
        scope.spawn(move || {
            let synced = core.sync_followed_pull_requests().is_ok();
            let _ = done.send(synced);
        });

        assert!(
            finished.recv_timeout(Duration::from_millis(300)).is_err(),
            "the sync ran while writes were held"
        );
        drop(held);
        assert_eq!(finished.recv_timeout(Duration::from_secs(30)), Ok(true));
    });
}
