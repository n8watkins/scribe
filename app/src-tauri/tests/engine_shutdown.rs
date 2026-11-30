//! The engine's shutdown on the exits that send no `RunEvent::Exit`, against
//! a real (mock-runtime) Tauri app.
//!
//! An in-app update ends Scribe through tauri-plugin-updater's
//! `on_before_exit` hook, `AppHandle::cleanup_before_exit`, and then
//! `std::process::exit(0)`. These tests call that same cleanup.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use app_lib::engine_shutdown::{shut_down_on_cleanup, EngineShutdown, Outcome};
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};

fn app() -> tauri::App<MockRuntime> {
    mock_builder().build(mock_context(noop_assets())).unwrap()
}

/// A shutdown that counts how often it ran.
fn counted() -> (EngineShutdown, Arc<AtomicUsize>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = runs.clone();
    let shutdown = EngineShutdown::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    (shutdown, runs)
}

#[test]
fn the_cleanup_an_update_runs_shuts_the_engine_down() {
    let app = app();
    let (shutdown, runs) = counted();
    shut_down_on_cleanup(app.handle(), shutdown);
    assert_eq!(runs.load(Ordering::SeqCst), 0, "ran before any exit");
    app.handle().cleanup_before_exit();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn a_normal_quit_then_the_cleanup_shuts_down_once() {
    let app = app();
    let (shutdown, runs) = counted();
    shut_down_on_cleanup(app.handle(), shutdown.clone());
    assert_eq!(shutdown.run("Scribe is quitting"), Outcome::Finished);
    app.handle().cleanup_before_exit();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(shutdown.run("again"), Outcome::AlreadyRun);
}

#[test]
fn a_stuck_shutdown_does_not_hold_up_the_exit() {
    let shutdown = EngineShutdown::with_timeout(Duration::from_millis(100), || {
        std::thread::sleep(Duration::from_secs(5));
    });
    let started = Instant::now();
    assert_eq!(shutdown.run("an update"), Outcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_shutdown_that_panics_is_reported() {
    let shutdown = EngineShutdown::new(|| panic!("a part failed"));
    assert_eq!(shutdown.run("an update"), Outcome::Failed);
}
