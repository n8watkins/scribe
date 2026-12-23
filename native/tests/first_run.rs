//! A new install, on the real engine started headless in a temporary folder
//! and the real window: Home says a speech model is needed, and the Start
//! button opens the Models & language page instead of a recording that could
//! not be transcribed.

use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{app_state::AppStatus, host::Flavor};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    nav::Page,
    shutdown::{EngineShutdown, Outcome},
    state::ShellState,
    window::MainWindow,
};

type Ui = scribe_native::ui::ScribeWindow;

/// Runs what is queued for the interface thread until `done`.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        })
        .unwrap();
        slint::run_event_loop().unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        slint::platform::update_timers_and_animations();
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn button(ui: &Ui, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
}

#[test]
fn a_new_install_is_sent_to_the_models_page() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(ShellState::new());
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            state.clone(),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host.clone()).expect("the engine starts");
    let main = MainWindow::new(true, state, None);
    main.attach(host.cell().clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();

    wait_for("Home's Status card", || {
        button(&ui, "Status: Needs a speech model").is_some()
    });
    assert!(button(&ui, "Status: Ready for dictation").is_none());
    assert!(button(&ui, "Get a model").is_some());

    // Start, from a page other than the one it opens.
    main.navigate(Page::About);
    wait_for("the About page", || ui.get_page_title() == "About");
    button(&ui, "Start")
        .expect("Start")
        .invoke_accessible_default_action();
    wait_for("the Models page", || {
        ui.get_page_title() == "Models & language"
    });
    let snapshot = core.backend().app_state().unwrap().snapshot();
    assert_eq!(snapshot.status, AppStatus::Idle, "nothing was recorded");
    assert!(snapshot.error.is_none());

    let shutdown = EngineShutdown::new(move || core.shutdown());
    assert_eq!(shutdown.run("test"), Outcome::Finished);
}
