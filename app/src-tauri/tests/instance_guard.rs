//! The single-copy guard against a real (mock-runtime) Tauri app: Tauri ends
//! the process with `process::exit`, so the guard is released by the app's
//! exit clean-up, which a restart after an update runs before it starts the
//! new copy.

use app_lib::instance_guard::hold_until_cleanup;
use scribe_desktop::instance::{acquire, Acquired};
use tauri::test::{mock_builder, mock_context, noop_assets};

/// A name no other test or copy of Scribe uses.
fn test_identifier() -> String {
    format!("com.scribetest.restart{}", std::process::id())
}

#[test]
fn the_cleanup_a_restart_runs_frees_the_guard_for_the_new_copy() {
    let identifier = test_identifier();
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let Acquired::First(guard) = acquire(&identifier, |_| {}) else {
        panic!("the first copy did not become the first copy");
    };
    if !guard.is_locked() {
        // No session bus (Linux without dbus-run-session): the guard holds
        // nothing, so there is nothing to release.
        eprintln!("skipped: the guard could not take its lock here");
        return;
    }
    hold_until_cleanup(app.handle(), guard);

    // While the app runs, a new copy hands its launch over and exits.
    assert!(matches!(acquire(&identifier, |_| {}), Acquired::Forwarded));

    // `restart` runs this clean-up and only then starts the new copy.
    app.handle().cleanup_before_exit();
    let started_after = acquire(&identifier, |_| {});
    assert!(
        matches!(started_after, Acquired::First(_)),
        "the new copy found the old one's lock still held and would have exited"
    );
}
