//! A drag on the pill moves it by exactly how far the pointer went since
//! the button went down, even when the press is handled after the pointer
//! has already moved on. Its own test binary: the testing backend is set up
//! on one thread only. Off Windows only: there the pill is told where the
//! pointer is (`pill_window::set_pointer`); on Windows the proofs do it with
//! a real mouse.
#![cfg(not(windows))]

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    core::CoreCell,
    events::CoreEvent,
    settings::AppSettings,
};
use scribe_native::{pill_window, ui::PillWindow};
use slint::ComponentHandle;

fn ui() -> PillWindow {
    pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
        .flatten()
        .expect("the pill's window was made")
}

fn send(event: CoreEvent) {
    pill_window::with(|pill| pill.on_event(&event)).expect("the pill runs");
}

#[test]
fn a_drag_moves_the_pill_as_far_as_the_pointer_went() {
    i_slint_backend_testing::init_no_event_loop();
    pill_window::start(CoreCell::new(), None, None);
    send(CoreEvent::SettingsChanged(AppSettings {
        show_floating_pill: true,
        ..AppSettings::default()
    }));
    send(CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: Default::default(),
    }));
    let ui = ui();
    let start = pill_window::with(|pill| pill.position()).unwrap();

    // The press happened at (900, 950). The pill is told where each event
    // took place, not where the cursor is by the time it is handled (which
    // can be a step further on), so the drag measures from the press.
    pill_window::set_pointer((900, 950));
    ui.invoke_press();
    for step in 1..=12 {
        pill_window::set_pointer((900 - 10 * step, 950 - 5 * step));
        ui.invoke_drag_moved();
    }
    ui.invoke_release();

    let end = pill_window::with(|pill| pill.position()).unwrap();
    assert_eq!(
        (end.0 - start.0, end.1 - start.1),
        (-120, -60),
        "the pill moved as far as the pointer"
    );
}
