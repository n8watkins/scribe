//! The pill stays where a person can see it when a monitor goes, or the
//! resolution or the scaling changes, whether it is shown or hidden then,
//! and it goes back to the user's own place when that place is there again.
//! Its own test binary with one test: the testing backend is set up on one
//! thread only. Off Windows only: there the test says which monitors there
//! are (`pill_window::set_monitors`); `pill_resolution.rs` changes a real
//! one on CI's Windows machine.
#![cfg(not(windows))]

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    core::CoreCell,
    events::CoreEvent,
    settings::{AppSettings, PillDisplayMode},
};
use scribe_native::{pill_window, place::Rect};
use slint::{ComponentHandle, platform::WindowEvent};

const MAIN: Rect = Rect {
    x: 0,
    y: 0,
    w: 1920,
    h: 1080,
};
/// To the right of the main one.
const SECOND: Rect = Rect {
    x: 1920,
    y: 0,
    w: 2560,
    h: 1440,
};
/// The main one at a lower resolution.
const SMALL: Rect = Rect {
    x: 0,
    y: 0,
    w: 1280,
    h: 720,
};

fn send(event: CoreEvent) {
    pill_window::with(|pill| pill.on_event(&event)).expect("the pill runs");
}

fn settings(saved: (i32, i32), mode: PillDisplayMode) {
    send(CoreEvent::SettingsChanged(AppSettings {
        show_floating_pill: true,
        pill_display_mode: mode,
        pill_x: Some(saved.0),
        pill_y: Some(saved.1),
        ..AppSettings::default()
    }));
}

fn status(status: AppStatus) {
    send(CoreEvent::AppState(AppStateSnapshot {
        status,
        error: None,
        updated_at: Default::default(),
    }));
}

fn show() {
    status(AppStatus::Recording);
    assert!(pill_window::with(|pill| pill.shown()).unwrap());
}

fn hide() {
    status(AppStatus::Idle);
    assert!(!pill_window::with(|pill| pill.shown()).unwrap());
}

/// The monitors are these now, and Windows says so.
fn monitors(now: &[Rect]) {
    pill_window::set_monitors(now.to_vec());
    pill_window::displays_changed();
}

fn bounds() -> Rect {
    pill_window::with(|pill| {
        let (x, y) = pill.position();
        let size = pill.window().unwrap().window().size();
        Rect {
            x,
            y,
            w: size.width as i32,
            h: size.height as i32,
        }
    })
    .unwrap()
}

fn all_of_it_on(monitor: Rect) {
    let pill = bounds();
    assert!(
        pill.x >= monitor.x
            && pill.y >= monitor.y
            && pill.x + pill.w <= monitor.x + monitor.w
            && pill.y + pill.h <= monitor.y + monitor.h,
        "the pill at {pill:?} is not on {monitor:?}"
    );
}

fn scale(factor: f32) {
    let ui = pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
        .flatten()
        .unwrap();
    ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: factor,
    });
}

#[test]
fn the_pill_stays_visible_and_returns_to_its_own_place() {
    i_slint_backend_testing::init_no_event_loop();
    pill_window::set_monitors(vec![MAIN, SECOND]);
    pill_window::start(CoreCell::new(), None, None);
    settings((3000, 900), PillDisplayMode::Visualizer);

    // Shown on the second monitor, which is unplugged and plugged in again.
    show();
    let own = bounds();
    assert_eq!((own.x, own.y), (3000, 900));
    monitors(&[MAIN]);
    all_of_it_on(MAIN);
    monitors(&[MAIN, SECOND]);
    assert_eq!(bounds(), own, "back in its own place");

    // The same while it is hidden: seen at the next show.
    hide();
    monitors(&[MAIN]);
    show();
    all_of_it_on(MAIN);
    hide();
    monitors(&[MAIN, SECOND]);
    show();
    assert_eq!(bounds(), own, "back in its own place after being hidden");

    // Away and back in the taller text layout: its bottom edge is what
    // stays, so the small layout is where it was after it.
    monitors(&[MAIN]);
    settings((3000, 900), PillDisplayMode::VisualizerWithText);
    monitors(&[MAIN, SECOND]);
    let tall = bounds();
    assert!(tall.h > own.h);
    assert_eq!((tall.x, tall.y + tall.h), (own.x, own.y + own.h));
    settings((3000, 900), PillDisplayMode::Visualizer);
    assert_eq!(bounds(), own);

    // The scaling of its monitor changes: the size follows, the bottom edge
    // stays, and all of it comes back.
    scale(1.5);
    pill_window::displays_changed();
    let scaled = bounds();
    assert_eq!((scaled.w, scaled.h), (own.w * 3 / 2, own.h * 3 / 2));
    assert_eq!((scaled.x, scaled.y + scaled.h), (own.x, own.y + own.h));
    scale(1.0);
    pill_window::displays_changed();
    assert_eq!(bounds(), own);

    // Dragged to the corner of the main monitor, whose resolution drops
    // under it (a game does that) and comes back.
    let ui = pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
        .flatten()
        .unwrap();
    pill_window::set_pointer((3010, 910));
    ui.invoke_press();
    pill_window::set_pointer((1710, 1010));
    ui.invoke_drag_moved();
    // Not moved under the user's hand.
    monitors(&[MAIN]);
    ui.invoke_release();
    let corner = bounds();
    assert_eq!((corner.x, corner.y), (1700, 1000));
    monitors(&[SMALL]);
    all_of_it_on(SMALL);
    monitors(&[MAIN]);
    assert_eq!(bounds(), corner);

    // Only a sliver of it would show: it is moved in, not to another place.
    let short = Rect {
        h: corner.y + 10,
        ..MAIN
    };
    monitors(&[short]);
    all_of_it_on(short);
    assert_eq!(bounds().x, corner.x);
    monitors(&[MAIN]);
    assert_eq!(bounds(), corner);
}
