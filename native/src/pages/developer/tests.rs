use std::sync::Arc;
use std::time::{Duration, Instant};

use scribe_core::error::CommandError;

use super::DeveloperController;
use super::fixtures::FixtureDeveloper;
use super::model::{DeveloperModel, LOADED, Notice, error_text, unregistered_text};

/// Waits for `done`, with a deadline.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn done(text: &str) -> Option<Notice> {
    Some(Notice::Done(text.to_string()))
}

fn failed(text: &str) -> Option<Notice> {
    Some(Notice::Failed(text.to_string()))
}

#[test]
fn a_load_waits_while_it_runs_and_says_how_it_went() {
    let mut model = DeveloperModel {
        dev_flavor: true,
        ..DeveloperModel::default()
    };
    assert!(model.load());
    assert!(model.loading);
    // One at a time, as today's disabled button.
    assert!(!model.load());
    model.loaded(Ok(0));
    assert!(!model.loading);
    assert_eq!(model.notice, done(LOADED));
    // The next load clears the line until its answer.
    assert!(model.load());
    assert_eq!(model.notice, None);
    model.loaded(Err(CommandError::new(
        "duplicate_hotkey",
        "Ctrl+Alt+V is already assigned to PasteLastTranscript. Choose a different hotkey.",
    )));
    assert_eq!(
        model.notice,
        failed("Ctrl+Alt+V is already assigned to PasteLastTranscript. Choose a different hotkey.")
    );
}

#[test]
fn binds_that_could_not_be_registered_are_not_called_loaded() {
    let mut model = DeveloperModel {
        dev_flavor: true,
        ..DeveloperModel::default()
    };
    assert!(model.load());
    model.loaded(Ok(1));
    assert_eq!(
        model.notice,
        done(
            "Saved your production binds, but 1 bind could not be registered. The Hotkeys page says why."
        )
    );
    assert!(unregistered_text(4).contains("4 binds could not"));
}

#[test]
fn a_stable_build_has_no_load() {
    let mut model = DeveloperModel::default();
    assert!(!model.load());
    assert!(!model.loading);
}

#[test]
fn a_copy_without_hotkeys_has_no_load() {
    let mut model = DeveloperModel {
        dev_flavor: true,
        hotkeys_off: true,
        ..DeveloperModel::default()
    };
    assert!(!model.load());
    assert!(!model.loading);
    assert_eq!(model.notice, None);
}

#[test]
fn the_refusal_reads_as_todays_command_error_message() {
    // A code today's `friendlyCommandErrorMessage` knows: its sentence.
    assert_eq!(
        error_text(&CommandError::new("app_database_error", "disk I/O error")),
        "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder."
    );
    // Any other: the message, else the code.
    assert_eq!(
        error_text(&CommandError::new("x", "Said why.")),
        "Said why."
    );
    assert_eq!(error_text(&CommandError::new("bare_code", "")), "bare_code");
}

#[test]
fn the_controller_reads_the_flavor_and_loads_through_the_engine() {
    let engine = Arc::new(FixtureDeveloper::new(None));
    let page = DeveloperController::new(engine.clone());
    assert!(!page.model().dev_flavor, "unknown until the engine says");
    page.start();
    page.wait_idle();
    assert!(page.model().dev_flavor);
    assert!(!page.model().hotkeys_off);

    page.load_production_defaults();
    page.wait_idle();
    assert_eq!(
        engine.calls(),
        ["flavor", "hotkeys enabled", "load production defaults"]
    );
    assert_eq!(page.model().notice, done(LOADED));

    engine.fail_next("The settings could not be saved.");
    page.load_production_defaults();
    page.wait_idle();
    assert!(!page.model().loading);
    assert_eq!(
        page.model().notice,
        failed("The settings could not be saved.")
    );
}

#[test]
fn a_stable_build_never_reaches_the_engine() {
    let engine = Arc::new(FixtureDeveloper::new(None));
    engine.set_dev(false);
    let page = DeveloperController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.load_production_defaults();
    page.wait_idle();
    assert_eq!(engine.calls(), ["flavor", "hotkeys enabled"]);
}

#[test]
fn a_copy_without_hotkeys_never_loads() {
    let engine = Arc::new(FixtureDeveloper::new(None));
    engine.set_hotkeys(false);
    let page = DeveloperController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert!(page.model().hotkeys_off);
    page.load_production_defaults();
    page.wait_idle();
    assert_eq!(engine.calls(), ["flavor", "hotkeys enabled"]);
    assert_eq!(page.model().notice, None);
}

#[test]
fn a_load_asked_for_reaches_the_engine_after_the_page_closed() {
    let engine = Arc::new(FixtureDeveloper::new(None));
    let page = DeveloperController::new(engine.clone());
    page.start();
    page.wait_idle();
    engine.hold();
    page.load_production_defaults();
    assert!(page.model().loading);
    // The page closes while the load waits its turn.
    drop(page);
    engine.release();
    wait_for("the load", || {
        engine
            .calls()
            .iter()
            .any(|c| c == "load production defaults")
    });
}

/// An engine whose first load panics; every later one loads.
struct PanicsOnce(std::sync::atomic::AtomicBool);

impl super::engine::DeveloperEngine for PanicsOnce {
    fn dev_flavor(&self) -> bool {
        true
    }
    fn hotkeys_enabled(&self) -> bool {
        true
    }
    fn load_production_defaults(&self) -> Result<usize, CommandError> {
        if !self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            panic!("an invented failure inside the load");
        }
        Ok(0)
    }
}

#[test]
fn a_load_that_panics_ends_its_wait_and_the_page_goes_on() {
    let page = DeveloperController::new(Arc::new(PanicsOnce(Default::default())));
    page.start();
    wait_for("the flavor", || page.model().dev_flavor);
    page.load_production_defaults();
    // The button does not say "Loading..." for good: the load failed.
    wait_for("the panicked load to end", || !page.model().loading);
    assert!(
        matches!(page.model().notice, Some(Notice::Failed(_))),
        "{:?}",
        page.model().notice
    );
    // The page's thread lives on: the next load runs and says so.
    page.load_production_defaults();
    wait_for("the next load", || page.model().notice == done(LOADED));
}
