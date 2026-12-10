//! A drag on the pill moves it by exactly how far the pointer went since
//! the button went down, even when the press is handled after the pointer
//! has already moved on, and it ends where the button was released even
//! when the last moves never reached the pill. Its own test binary with one
//! test: the testing backend is set up on one thread only. Off Windows only:
//! there the pill is told where the pointer is (`pill_window::set_pointer`);
//! on Windows the proofs do it with a real mouse.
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

fn position() -> (i32, i32) {
    pill_window::with(|pill| pill.position()).unwrap()
}

/// Presses at (900, 950), hands the pill the moves in `seen` (the ones that
/// reached it), releases at `released` and says how far the pill went.
fn drag(ui: &PillWindow, seen: &[(i32, i32)], released: (i32, i32)) -> (i32, i32) {
    let start = position();
    pill_window::set_pointer((900, 950));
    ui.invoke_press();
    for &at in seen {
        pill_window::set_pointer(at);
        ui.invoke_drag_moved();
    }
    pill_window::set_pointer(released);
    ui.invoke_release();
    let end = position();
    (end.0 - start.0, end.1 - start.1)
}

/// Twelve steps of (10, 5) up and to the left from (900, 950).
fn steps(n: i32) -> Vec<(i32, i32)> {
    (1..=n).map(|i| (900 - 10 * i, 950 - 5 * i)).collect()
}

#[test]
fn a_drag_moves_the_pill_to_where_the_button_was_released() {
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

    // Every move reached the pill. The pill is told where each event took
    // place, not where the cursor is by the time it is handled (which can
    // be a step further on), so the drag measures from the press.
    assert_eq!(
        drag(&ui, &steps(12), (780, 890)),
        (-120, -60),
        "the pill moved as far as the pointer"
    );

    // The pill follows the pointer, so after each move the pointer sits at
    // the same spot inside it. A move Windows delivers before the one it
    // makes for the pill's own move is then at the spot inside the pill
    // winit saw last, and winit drops it as spurious (its `WM_MOUSEMOVE`).
    // When that is the last move before the button goes up, the pill must
    // still end where the button was released.
    assert_eq!(
        drag(&ui, &steps(11), (780, 890)),
        (-120, -60),
        "the pill ended where the button was released, the last move lost"
    );

    // Every move lost: a release past the drag threshold is still a drag
    // (it moves the pill), not a click.
    assert_eq!(
        drag(&ui, &[], (860, 930)),
        (-40, -20),
        "a release past the threshold with no move seen moved the pill"
    );

    // A release inside the threshold is a click: the pill stays.
    assert_eq!(
        drag(&ui, &[], (901, 950)),
        (0, 0),
        "a click does not move the pill"
    );
}
