//! The mark of all-day listening as a person meets it: there only once
//! listening is set up, "Recording room" for ten seconds when the
//! microphone opens, a click that does what the state offers, a drag, a
//! full-screen app, and the switch in the settings. Its own test binary with
//! one test: the testing backend is set up on one thread only. The test says
//! which monitors there are and where the pointer is (`floating`); the
//! Windows proof does it with a real mouse (`scripts/dictation.ps1`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    ambient::shown::{Main, Mark, Shown},
    core::CoreCell,
    events::CoreEvent,
    settings::AppSettings,
};
use scribe_native::{
    floating::{set_monitors, set_pointer},
    made_up,
    mark_window::{self, Clicked, OPENED, OPENED_FOR},
    on_screen::{self, Told},
    place::Rect,
    ui::{MarkShape, MarkWindow},
};
use slint::ComponentHandle;

const MAIN: Rect = Rect {
    x: 0,
    y: 0,
    w: 1920,
    h: 1080,
};
/// To the left of the main one.
const SECOND: Rect = Rect {
    x: -1280,
    y: 0,
    w: 1280,
    h: 1024,
};

fn send(event: CoreEvent) {
    mark_window::with(|mark| mark.on_event(&event)).expect("the mark runs");
}

fn state(mark: Mark, main: Main, text: &str) {
    send(CoreEvent::Listening(Some(Shown {
        mark,
        main,
        text: text.into(),
        hears: mark == Mark::Listening,
        asks_when_away: false,
        question: None,
        just_over: None,
    })));
}

fn listening() {
    state(Mark::Listening, Main::Pause, "Listening since 9:00 AM");
}

fn paused() {
    state(
        Mark::Paused,
        Main::Resume,
        "Paused: you paused it at 9:00 AM",
    );
}

fn settings(change: impl FnOnce(&mut AppSettings)) {
    let mut settings = AppSettings::default();
    change(&mut settings);
    send(CoreEvent::SettingsChanged(settings));
}

fn shown() -> bool {
    mark_window::with(|mark| mark.shown()).unwrap()
}

fn bounds() -> Rect {
    mark_window::with(|mark| mark.bounds()).unwrap()
}

fn ui() -> MarkWindow {
    mark_window::with(|mark| mark.window().map(ComponentHandle::clone_strong))
        .flatten()
        .expect("the mark's window was made")
}

fn advance(time: Duration) {
    i_slint_backend_testing::mock_elapsed_time(time);
    slint::platform::update_timers_and_animations();
}

fn drag(by: (i32, i32)) {
    let from = bounds();
    set_pointer((from.x + 10, from.y + 10));
    ui().invoke_press();
    set_pointer((from.x + 10 + by.0, from.y + 10 + by.1));
    ui().invoke_drag_moved();
    ui().invoke_release();
}

#[test]
fn the_mark_says_what_the_microphone_does_and_stays_out_of_the_way() {
    i_slint_backend_testing::init_no_event_loop();
    set_monitors(vec![MAIN]);
    let clicks: Rc<RefCell<Vec<Clicked>>> = Rc::default();
    let heard = clicks.clone();
    mark_window::start(CoreCell::new(), &AppSettings::default(), move |what| {
        heard.borrow_mut().push(what);
    });

    // Not set up: not even a window.
    send(CoreEvent::Listening(None));
    assert!(!shown());
    assert!(mark_window::with(|mark| mark.window().is_none()).unwrap());

    // Set up, and nothing is heard yet: a small round mark left of the
    // pill, which is 320 by 80 pixels in the middle, 90 above the bottom.
    state(Mark::None, Main::Pause, "Starting to listen");
    let small = Rect {
        x: 800 - 8 - 32,
        y: 1080 - 90 - 80 + 24,
        w: 32,
        h: 32,
    };
    assert!(shown());
    assert_eq!(bounds(), small);
    assert_eq!(ui().get_shape(), MarkShape::None);

    // The microphone opens: the words, to the left, for ten seconds.
    listening();
    assert_eq!(ui().get_words(), OPENED);
    assert_eq!(ui().get_shape(), MarkShape::Listening);
    assert_eq!(ui().get_state(), "Listening since 9:00 AM");
    let wide = bounds();
    assert!((90..160).contains(&wide.w), "{wide:?}");
    assert_eq!((wide.x + wide.w, wide.y), (small.x + 32, small.y));
    advance(OPENED_FOR - Duration::from_millis(100));
    assert_eq!(ui().get_words(), OPENED);
    // The clock in the words changes, the microphone doesn't open again.
    state(Mark::Listening, Main::Pause, "Listening since 9:01 AM");
    advance(Duration::from_millis(200));
    assert_eq!(ui().get_words(), "");
    assert_eq!(bounds(), small);

    // It closes while the words are there: they go at once.
    paused();
    listening();
    assert_eq!(ui().get_words(), OPENED);
    paused();
    assert_eq!(ui().get_words(), "");
    assert_eq!(ui().get_shape(), MarkShape::Paused);
    assert_eq!(ui().get_state(), "Paused: you paused it at 9:00 AM");
    assert_eq!(bounds(), small);

    // A click, and a screen reader's, do what the state offers.
    set_pointer((small.x + 10, small.y + 10));
    ui().invoke_press();
    set_pointer((small.x + 12, small.y + 11));
    ui().invoke_release();
    advance(Duration::from_millis(1));
    assert_eq!(
        clicks.take(),
        [Clicked::Main(on_screen::Main::Listening(Main::Resume))]
    );
    assert_eq!(bounds(), small, "a click moves nothing");
    state(
        Mark::Answer,
        Main::Answer,
        "Needs your answer: paused for a guest",
    );
    ui().invoke_activate();
    advance(Duration::from_millis(1));
    assert_eq!(
        clicks.take(),
        [Clicked::Main(on_screen::Main::Listening(Main::Answer))]
    );

    // A drag moves it, and is no click.
    drag((-400, -300));
    advance(Duration::from_millis(1));
    assert!(clicks.borrow().is_empty());
    let own = Rect {
        x: small.x - 400,
        y: small.y - 300,
        ..small
    };
    assert_eq!(bounds(), own);

    // Dragged while it is wide: the small one is its right end. A state that
    // comes meanwhile shows at once and moves nothing under the hand.
    listening();
    let wide = bounds();
    assert_eq!(wide.x + wide.w, own.x + 32);
    set_pointer((wide.x + 10, wide.y + 10));
    ui().invoke_press();
    set_pointer((wide.x + 60, wide.y + 10));
    ui().invoke_drag_moved();
    paused();
    assert_eq!(ui().get_shape(), MarkShape::Paused);
    assert_eq!(bounds().x, wide.x + 50);
    ui().invoke_release();
    let own = Rect {
        x: own.x + 50,
        ..own
    };
    assert_eq!(bounds(), own);

    // At the left edge the words stay on the screen.
    drag((10 - own.x, 0));
    listening();
    assert_eq!(bounds().x, 0);
    advance(OPENED_FOR + Duration::from_millis(1));
    assert_eq!((bounds().x, bounds().w), (10, 32));

    // Its monitor goes and comes back.
    set_monitors(vec![MAIN, SECOND]);
    drag((-300, 0));
    let own = bounds();
    assert_eq!(own.x, -290);
    set_monitors(vec![MAIN]);
    mark_window::displays_changed();
    assert_eq!(bounds(), small);
    set_monitors(vec![MAIN, SECOND]);
    mark_window::displays_changed();
    assert_eq!(bounds(), own);

    // A full-screen app: gone, also when it only looks so a moment later,
    // and back once another app is in front. What changed meanwhile shows.
    mark_window::app_in_front(false, false);
    assert!(shown());
    mark_window::app_in_front(true, true);
    assert!(!shown());
    paused();
    assert!(!shown(), "a new state brings nothing over a game");
    mark_window::app_in_front(false, true);
    assert!(!shown(), "a look a moment later only ever hides it");
    mark_window::app_in_front(false, false);
    assert!(shown());
    assert_eq!(ui().get_shape(), MarkShape::Paused);

    // "Show the listening mark" off, then on.
    settings(|s| s.show_listening_mark = false);
    assert!(!shown());
    listening();
    assert!(!shown());
    settings(|_| {});
    assert!(shown());

    a_recorded_call(&clicks);
    without_listening(&clicks);

    // Not set up any more.
    send(CoreEvent::Listening(None));
    assert!(!shown());
    mark_window::stop();
}

/// Listening and the calls, one after the other as scribe-core tells them.
fn tell(told: Told) {
    told.events().into_iter().for_each(send);
}

/// All-day listening was never set up: the red mark alone.
fn without_listening(clicks: &RefCell<Vec<Clicked>>) {
    tell(Told::default());
    assert!(!shown());
    let told = |name: &str| made_up::listening(name).expect("a state").told;
    tell(told("call-alone"));
    assert!(!shown(), "nothing is open while it asks");
    tell(told("recording-alone"));
    assert!(shown());
    assert!(ui().get_recording());
    // The microphone hangs after Stop: the mark says so until it is closed.
    let mut stuck = Told::default();
    stuck.calls.problem = Some("Your microphone may still be on.");
    tell(stuck);
    assert!(shown());
    assert_eq!(ui().get_shape(), MarkShape::Problem);
    ui().invoke_activate();
    advance(Duration::from_millis(1));
    assert_eq!(
        clicks.take(),
        [Clicked::Main(on_screen::Main::OpenTimeline)]
    );
    tell(Told::default());
    assert!(!shown());
    paused();
    assert!(shown());
}

/// The red mark: always there, with Stop in one click.
fn a_recorded_call(clicks: &RefCell<Vec<Clicked>>) {
    let shows = |name: &str| {
        tell(made_up::listening(name).expect("a state").told);
    };
    let since = made_up::recorded_since().0;
    let now = |seconds: i64| mark_window::set_now(since + seconds * 1_000_000);
    let over = || {
        send(CoreEvent::Calls(Default::default()));
        paused();
    };
    let stop = || Clicked::Stop {
        call: made_up::CALL,
        app: "Discord".into(),
    };
    paused();
    let small = bounds();
    now(12 * 60 + 4);

    // ---- also with "Show the listening mark" off ----
    settings(|s| s.show_listening_mark = false);
    assert!(!shown());
    shows("recording");
    assert!(shown());
    assert!(ui().get_recording());
    assert_eq!(
        (ui().get_app().as_str(), ui().get_time().as_str()),
        ("Discord", "12:04")
    );
    assert_eq!(ui().get_warns(), "");
    assert_eq!(ui().get_state(), "Recording Discord since 7:32 PM");
    // Its right end is where the small one was.
    let wide = bounds();
    assert!((150..260).contains(&wide.w), "{wide:?}");
    assert_eq!(
        (wide.x + wide.w, wide.y, wide.h),
        (small.x + 32, small.y, 32)
    );

    // ---- the clock ----
    now(12 * 60 + 5);
    advance(Duration::from_secs(1));
    assert_eq!(ui().get_time(), "12:05");
    assert_eq!(bounds(), wide, "nothing moves with the seconds");
    now(3600 + 2 * 60 + 4);
    advance(Duration::from_secs(1));
    assert_eq!(ui().get_time(), "1:02:04");
    assert!(bounds().w > wide.w, "room for the hour");
    now(12 * 60 + 4);

    // ---- what needs a look ----
    shows("recording-my-side");
    assert_eq!(ui().get_warns(), "!");
    assert_eq!(
        ui().get_state(),
        "Recording Discord since 7:32 PM. Your side is not being recorded"
    );
    shows("recording-still-on");
    assert_eq!(ui().get_warns(), "?");
    shows("recording-second");
    assert_eq!(ui().get_warns(), "?");
    shows("recording");
    assert_eq!(ui().get_warns(), "");

    // ---- a click opens it, Stop ends it, once ----
    let at = bounds();
    set_pointer((at.x + 10, at.y + 10));
    ui().invoke_press();
    ui().invoke_release();
    advance(Duration::from_millis(1));
    assert_eq!(clicks.take(), [Clicked::OpenRecording]);
    ui().invoke_stop_pressed();
    advance(Duration::from_millis(1));
    assert_eq!(clicks.take(), [stop()]);

    // ---- over a full-screen app too, where only Stop does something ----
    mark_window::app_in_front(true, false);
    assert!(shown(), "a recording never runs unseen");
    ui().invoke_activate();
    advance(Duration::from_millis(1));
    assert_eq!(clicks.take(), []);
    ui().invoke_stop_pressed();
    advance(Duration::from_millis(1));
    assert_eq!(clicks.take(), [stop()]);

    // ---- it is over: what the settings say counts again ----
    over();
    assert!(!shown());
    mark_window::app_in_front(false, false);
    assert!(!shown());
    settings(|_| {});
    assert!(shown());
    assert!(!ui().get_recording());
    assert_eq!(bounds(), small);

    // ---- it goes along with a drag, and stays on the screen ----
    shows("recording");
    let wide = bounds();
    set_pointer((wide.x + 10, wide.y + 10));
    ui().invoke_press();
    set_pointer((wide.x + 110, wide.y + 10));
    ui().invoke_drag_moved();
    ui().invoke_release();
    advance(Duration::from_millis(1));
    assert_eq!(clicks.take(), [], "a drag is no click");
    assert_eq!(bounds().x, wide.x + 100);
    over();
    assert_eq!(bounds().x, small.x + 100);
}
