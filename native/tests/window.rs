//! The Stage 1a window on Slint's headless platform: what the shell knows of
//! the engine is what the window says. One test, so the testing backend is
//! set up on one thread only.

use i_slint_backend_testing::ElementHandle;
use scribe_core::app_state::AppStatus;
use scribe_native::{
    host::WindowPort,
    state::ShellState,
    window::{About, MainWindow, apply_view},
};
use slint::ComponentHandle;

/// Whether the window has an element a screen reader would read as `text`.
fn says(ui: &scribe_native::ui::StatusWindow, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .next()
        .is_some()
}

#[test]
fn the_window_shows_the_engines_state() {
    i_slint_backend_testing::init_no_event_loop();

    let ui = scribe_native::ui::StatusWindow::new().unwrap();
    let state = ShellState::new();
    state.set_status(&AppStatus::Transcribing);
    state.set_engine_summary("Whisper Small · loaded · 0.5 GB".into());
    state.set_last_transcript("The quick brown fox.".into());
    apply_view(&ui, &state.view());
    ui.set_app_name("Scribe Dev".into());
    ui.set_version("0.16.4-57".into());
    ui.set_data_folder("/tmp/own".into());
    ui.show().unwrap();

    for expected in [
        "Scribe Dev 0.16.4-57",
        "Status",
        "Transcribing",
        "Whisper Small · loaded · 0.5 GB",
        "The quick brown fox.",
        "/tmp/own",
    ] {
        assert!(says(&ui, expected), "the window does not say {expected:?}");
    }
    // No error and nothing being heard: those lines are not there at all.
    assert!(!says(&ui, "Error") && !says(&ui, "Hearing"));
    // Until there is one.
    state.apply(&scribe_core::events::CoreEvent::AppState(
        scribe_core::app_state::AppStateSnapshot {
            status: AppStatus::Error,
            error: Some(scribe_core::app_state::AppErrorInfo {
                code: scribe_core::app_state::AppErrorCode::RecordingFailed,
                message: "The microphone stopped.".into(),
            }),
            updated_at: Default::default(),
        },
    ));
    apply_view(&ui, &state.view());
    assert!(says(&ui, "Error") && says(&ui, "The microphone stopped."));

    // The window through the shell's own type: built, followed, reachable.
    let main_window = MainWindow::new(&About {
        app_name: "Scribe Dev",
        version: "0.16.4-57",
        data_folder: "/tmp/own",
    })
    .unwrap();
    let port = main_window.port();
    assert_eq!(port.logical_size(), None, "not shown yet");
    main_window.show_without_focus().unwrap();
    let (width, height) = port.logical_size().expect("a shown window has a size");
    assert!(width >= 360 && height >= 260, "{width}x{height}");
}
