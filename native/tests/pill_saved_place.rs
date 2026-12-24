//! A pill dragged past an edge of the screen is there again after a restart,
//! or just inside that edge when only a sliver of it showed. On the real
//! engine in a temporary folder, whose stored settings the next start reads.
//! Its own test binary with one test: the testing backend is set up on one
//! thread only. Off Windows only: there the test says which monitors there
//! are and where the pointer is.
#![cfg(not(windows))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    core::{Core, CoreCell},
    host::Flavor,
    settings::PillDisplayMode,
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pill::PillSettings,
    pill_window,
    place::Rect,
    state::ShellState,
};
use slint::ComponentHandle;

const MONITOR: Rect = Rect {
    x: 0,
    y: 0,
    w: 1920,
    h: 1080,
};

fn stored(core: &Core) -> PillSettings {
    let settings = core.backend().db().and_then(|db| db.get_settings());
    PillSettings::from(&settings.expect("the settings are read"))
}

/// The pill as a start of Scribe shows it, while recording.
fn start(core: &Core, cell: &CoreCell) -> (i32, i32) {
    let mut settings = stored(core);
    settings.show = true;
    // 158 by 56 pixels.
    settings.mode = PillDisplayMode::Visualizer;
    let recording = AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: Default::default(),
    };
    pill_window::start(cell.clone(), Some(settings), Some(recording));
    assert!(pill_window::with(|pill| pill.shown()).unwrap());
    position()
}

fn position() -> (i32, i32) {
    pill_window::with(|pill| pill.position()).unwrap()
}

/// Drags the pill to `to`, as the user's hand does, and lets the save run.
fn drag_to(to: (i32, i32)) {
    let from = position();
    let ui = pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
        .flatten()
        .unwrap();
    pill_window::set_pointer((from.0 + 5, from.1 + 5));
    ui.invoke_press();
    pill_window::set_pointer((to.0 + 5, to.1 + 5));
    ui.invoke_release();
    assert_eq!(position(), to, "where the button was released");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
    slint::platform::update_timers_and_animations();
}

/// Waits for the save, which runs on a thread of its own.
fn saved(core: &Core, wanted: (i32, i32)) {
    let start = Instant::now();
    while stored(core).saved != Some(wanted) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?} is stored, not {wanted:?}",
            stored(core).saved
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_pill_dragged_past_an_edge_is_there_after_a_restart() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let host = NativeHost::new(
        Folders::under(dir.path()).paths(),
        Flavor::Dev,
        Arc::new(ShellState::new()),
        Box::new(NoWindow),
        false,
    );
    let core = engine::start(Arc::new(host.unwrap())).expect("the engine starts");
    let cell = CoreCell::new();
    cell.fill(&core);
    pill_window::set_monitors(vec![MONITOR]);

    start(&core, &cell);
    for (dragged, kept) in [
        // A little past the left and the top edge: the very same place.
        ((-20, 500), (-20, 500)),
        ((600, -10), (600, -10)),
        // Only a sliver shows: just inside.
        ((-120, 400), (0, 400)),
        ((-120, -40), (0, 0)),
    ] {
        drag_to(dragged);
        saved(&core, kept);
        assert_eq!(start(&core, &cell), kept, "after a restart");
    }

    // Off every monitor: not a place to come back to.
    drag_to((-5_000, 400));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(stored(&core).saved, Some((0, 0)));
}
