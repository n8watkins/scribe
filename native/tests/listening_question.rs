//! Listening's question on the screen as a person meets it: the words and the
//! answers of each, beside the mark and clear of the pill, a click that
//! answers what it was on and nothing else, a question answered elsewhere,
//! the next one following directly, a full-screen app, and the mark switched
//! off. Its own test binary with one test, as the mark's
//! (`tests/listening_mark.rs`); the Windows proof does it with a real mouse
//! (`scripts/dictation.ps1`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_core::{
    ambient::{
        pages::{About, audio::Time},
        shown::{self, Asking, Main, Mark, Shown},
    },
    app_state::{AppStateSnapshot, AppStatus},
    core::CoreCell,
    events::CoreEvent,
    settings::AppSettings,
};
use scribe_native::{
    floating::{set_monitors, set_pointer},
    mark_window, pill_window,
    place::Rect,
    question_window::{self, COMES_BACK_AFTER, LOOKS_AGAIN, SETTLES_IN, STAYS_FOR},
    ui::QuestionWindow,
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
const GUEST: About = About::Guest;
const GAP: i32 = 8;

/// As the shell passes them on: the mark first.
fn send(event: CoreEvent) {
    mark_window::with(|mark| mark.on_event(&event)).expect("the mark runs");
    question_window::with(|card| card.on_event(&event)).expect("the card runs");
    advance(Duration::ZERO);
}

/// Listening asks `about`, or nothing.
fn asks(question: Option<(u64, &About)>) {
    shows(question, None);
}

fn shows(question: Option<(u64, &About)>, just_over: Option<u64>) {
    send(CoreEvent::Listening(Some(Shown {
        mark: Mark::Answer,
        main: Main::Answer,
        text: "Needs your answer".into(),
        hears: false,
        asks_when_away: true,
        just_over,
        question: question.map(|(number, about)| Asking {
            number,
            question: shown::question(about, Time(0), |_| "9:02 AM".into()),
        }),
    })));
}

fn settings(change: impl FnOnce(&mut AppSettings)) {
    let mut settings = AppSettings::default();
    change(&mut settings);
    send(CoreEvent::SettingsChanged(settings));
}

fn advance(time: Duration) {
    i_slint_backend_testing::mock_elapsed_time(time);
    slint::platform::update_timers_and_animations();
}

fn is_up() -> bool {
    question_window::with(|card| card.shown()).unwrap()
}

fn bounds() -> Rect {
    question_window::with(|card| card.bounds()).unwrap()
}

fn mark_bounds() -> Rect {
    mark_window::with(|mark| mark.bounds()).unwrap()
}

fn ui() -> QuestionWindow {
    question_window::with(|card| card.window().map(ComponentHandle::clone_strong))
        .flatten()
        .expect("the card's window was made")
}

fn click(answer: &str) {
    ElementHandle::find_by_accessible_label(&ui(), answer)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("no button {answer:?}"))
        .invoke_accessible_default_action();
    advance(Duration::from_millis(1));
}

fn drag_the_mark_to(x: i32, y: i32) {
    let mark = mark_window::with(|mark| mark.window().map(ComponentHandle::clone_strong))
        .flatten()
        .expect("the mark's window was made");
    let from = mark_bounds();
    set_pointer((from.x + 10, from.y + 10));
    mark.invoke_press();
    set_pointer((x + 10, y + 10));
    mark.invoke_drag_moved();
    mark.invoke_release();
    advance(Duration::from_millis(1));
}

fn apart(a: Rect, b: Rect) -> bool {
    a.x + a.w + GAP <= b.x
        || b.x + b.w + GAP <= a.x
        || a.y + a.h + GAP <= b.y
        || b.y + b.h + GAP <= a.y
}

#[test]
fn the_card_asks_what_waits_and_a_click_answers_only_that() {
    i_slint_backend_testing::init_no_event_loop();
    set_monitors(vec![MAIN]);
    let answers: Rc<RefCell<Vec<(u64, bool)>>> = Rc::default();
    let heard = answers.clone();
    let start = AppSettings::default();
    let recording = AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: Default::default(),
    };
    pill_window::start(CoreCell::new(), None, Some(recording));
    mark_window::start(CoreCell::new(), &start, |_| {});
    question_window::start(&start, move |number, yes| {
        heard.borrow_mut().push((number, yes));
    });

    // Nothing is asked: not even a window.
    asks(None);
    assert!(!is_up());
    assert!(question_window::with(|card| card.window().is_none()).unwrap());

    // ---- the three questions ----
    let call = About::Call {
        app: "Discord".into(),
    };
    let still_here = About::StillThere { by_voice: true };
    for (number, about) in [(1, &GUEST), (2, &call), (3, &still_here)] {
        asks(Some((number, about)));
        assert!(is_up());
        let question = shown::question(about, Time(0), |_| "9:02 AM".into());
        let said = format!("{} {}", question.title, question.words);
        let text = ElementHandle::find_by_accessible_label(&ui(), &said)
            .next()
            .expect("the question is there for a screen reader");
        assert_eq!(text.accessible_role(), Some(AccessibleRole::Text));
        assert_eq!(
            text.accessible_live_region(),
            Some(AccessibleLiveness::Polite)
        );
        // Over the mark, their middles in line, and its height is its own.
        let (card, mark) = (bounds(), mark_bounds());
        assert_eq!(card.w, 340);
        assert_eq!(card.h, ui().get_tall().ceil() as i32);
        assert!((100..200).contains(&card.h), "{card:?}");
        assert_eq!(card.x + card.w / 2, mark.x + mark.w / 2);
        assert_eq!(card.y + card.h + GAP, mark.y);
        advance(SETTLES_IN);
        click(question.yes);
        assert!(!is_up(), "it goes with the click");
        assert_eq!(answers.take(), [(number, true)]);
        asks(None);
    }
    let said = shown::question(&still_here, Time(0), |_| "9:02 AM".into()).words;
    assert!(
        said.contains("pauses at 9:02 AM if nobody answers"),
        "{said}"
    );

    // ---- the other answer, once ----
    asks(Some((4, &GUEST)));
    advance(SETTLES_IN);
    let window = ui();
    click("Stay paused");
    // One more on its way when the card went.
    window.invoke_answer(true);
    advance(Duration::from_millis(1));
    assert_eq!(answers.take(), [(4, false)]);
    // The state may change before the answer is taken: it stays away.
    asks(Some((4, &GUEST)));
    assert!(!is_up());
    // Put away, and the key brings it back: a new question.
    asks(None);
    asks(Some((5, &GUEST)));
    assert!(is_up());

    // ---- answered elsewhere ----
    asks(None);
    assert!(!is_up());
    window.invoke_answer(true);
    advance(Duration::from_millis(1));
    assert_eq!(answers.take(), []);

    // ---- the next one follows directly ----
    asks(Some((6, &call)));
    advance(SETTLES_IN);
    asks(Some((7, &GUEST)));
    assert!(is_up());
    // The click was meant for the call.
    click("Everyone said yes");
    assert!(is_up());
    assert_eq!(answers.take(), []);
    advance(SETTLES_IN);
    click("Everyone said yes");
    assert_eq!(answers.take(), [(7, true)]);
    // The same after an answer here: a double click answers one question.
    asks(Some((8, &call)));
    assert!(is_up());
    click("Pause for this call");
    assert_eq!(answers.take(), []);
    advance(SETTLES_IN);
    click("Pause for this call");
    assert_eq!(answers.take(), [(8, false)]);

    // ---- an answer that was not taken ----
    advance(COMES_BACK_AFTER - Duration::from_millis(10));
    assert!(!is_up());
    advance(Duration::from_millis(20));
    assert!(is_up(), "the question still waits");
    asks(None);
    assert!(!is_up());

    // ---- "Are you still here?", answered by touching the PC ----
    // The hand on the mouse is on its way to a button: the card stays.
    let moment = Duration::from_millis(20);
    let touched = |number| {
        asks(Some((number, &still_here)));
        advance(SETTLES_IN);
        set_pointer((5, 5));
        shows(None, Some(number));
        assert!(is_up(), "a touch ended {number}");
    };
    touched(20);
    let place = bounds();
    // Nobody comes: it goes by itself, and doesn't come back.
    advance(STAYS_FOR - moment);
    assert!(is_up());
    advance(2 * moment);
    assert!(!is_up());
    shows(None, Some(20));
    assert!(!is_up());
    // As long as the pointer is on it, it stays where it is.
    touched(21);
    set_pointer((place.x + 20, place.y + 20));
    advance(STAYS_FOR + moment);
    for _ in 0..30 {
        advance(LOOKS_AGAIN);
        assert!(is_up());
    }
    assert_eq!(bounds(), place);
    click("Pause now");
    assert!(!is_up());
    assert_eq!(answers.take(), [(21, false)]);
    asks(None);
    advance(COMES_BACK_AFTER + moment);
    assert!(!is_up());
    // The other button only closes it: the touch has said that already.
    touched(22);
    click("Keep listening");
    assert!(!is_up());
    assert_eq!(answers.take(), []);
    shows(None, Some(22));
    assert!(!is_up());
    // The pointer was on it and leaves.
    touched(23);
    set_pointer((place.x + 20, place.y + 20));
    advance(STAYS_FOR + moment);
    assert!(is_up());
    set_pointer((5, 5));
    advance(LOOKS_AGAIN);
    assert!(!is_up());
    // It goes at once, pointer or not, when something else ends it: an answer
    // elsewhere or a pause, a full-screen app, another question, the end.
    touched(24);
    set_pointer((place.x + 20, place.y + 20));
    asks(None);
    assert!(!is_up());
    touched(25);
    set_pointer((place.x + 20, place.y + 20));
    question_window::app_in_front(true, false);
    assert!(!is_up());
    question_window::app_in_front(false, false);
    assert!(!is_up(), "nothing waits any more");
    touched(26);
    asks(Some((27, &GUEST)));
    assert!(is_up());
    click("Everyone said yes");
    assert_eq!(answers.take(), [], "a click meant for the last question");
    advance(STAYS_FOR + SETTLES_IN);
    assert!(is_up(), "the guest check waits for an answer");
    click("Everyone said yes");
    assert_eq!(answers.take(), [(27, true)]);
    asks(None);
    touched(28);
    send(CoreEvent::Listening(None));
    assert!(!is_up());
    // One that was not on the screen doesn't come up for it.
    question_window::app_in_front(false, false);
    asks(Some((29, &still_here)));
    question_window::app_in_front(true, false);
    shows(None, Some(29));
    question_window::app_in_front(false, false);
    assert!(!is_up());
    advance(STAYS_FOR);
    assert_eq!(answers.take(), []);

    // ---- a full-screen app ----
    asks(Some((30, &GUEST)));
    question_window::app_in_front(true, true);
    assert!(!is_up());
    question_window::app_in_front(false, true);
    assert!(!is_up(), "a look a moment later only ever hides it");
    question_window::app_in_front(false, false);
    assert!(is_up());
    question_window::app_in_front(true, false);
    asks(Some((31, &call)));
    assert!(!is_up(), "a new question brings nothing over a game");
    question_window::app_in_front(false, false);
    assert!(is_up());
    question_window::app_in_front(true, false);
    asks(None);
    question_window::app_in_front(false, false);
    assert!(!is_up(), "it was answered meanwhile");

    // ---- the mark switched off ----
    let small = mark_bounds();
    let look = |change: fn(&mut AppSettings)| {
        settings(|s| {
            s.show_floating_pill = false;
            change(s);
        });
    };
    look(|_| {});
    asks(Some((32, &GUEST)));
    let with_it = bounds();
    look(|s| s.show_listening_mark = false);
    assert!(is_up() && !mark_window::with(|mark| mark.shown()).unwrap());
    assert_eq!(bounds(), with_it, "where the mark would be");
    asks(None);
    asks(Some((33, &GUEST)));
    assert_eq!(bounds(), with_it);
    look(|_| {});
    assert_eq!(mark_bounds(), small);

    // ---- it goes with the mark, and stays on its monitor ----
    set_monitors(vec![MAIN, SECOND]);
    for (x, y) in [
        (0, 0),
        (1888, 0),
        (0, 1048),
        (1888, 1048),
        (-1280, 0),
        (-32, 992),
    ] {
        drag_the_mark_to(x, y);
        let card = bounds();
        let screen = if x < 0 { SECOND } else { MAIN };
        assert!(
            card.x >= screen.x + GAP
                && card.y >= screen.y + GAP
                && card.x + card.w + GAP <= screen.x + screen.w
                && card.y + card.h + GAP <= screen.y + screen.h,
            "the mark at {x},{y}: {card:?}"
        );
        assert!(apart(card, mark_bounds()), "the mark at {x},{y}: {card:?}");
    }
    // That monitor goes.
    set_monitors(vec![MAIN]);
    mark_window::displays_changed();
    question_window::displays_changed();
    assert_eq!(bounds(), with_it);

    // ---- the pill comes up ----
    drag_the_mark_to(944, 1030);
    let alone = bounds();
    let shows_pill = |on| {
        let settings = AppSettings {
            show_floating_pill: on,
            ..AppSettings::default()
        };
        pill_window::with(|pill| pill.on_event(&CoreEvent::SettingsChanged(settings))).unwrap();
        advance(Duration::from_millis(1));
        pill_window::with(|pill| pill.on_screen()).unwrap()
    };
    let pill = shows_pill(true).expect("the pill is up");
    assert!(!apart(alone, pill), "the pill is where the card was");
    assert!(apart(bounds(), pill), "{:?} {pill:?}", bounds());
    assert!(apart(bounds(), mark_bounds()));
    assert_eq!(shows_pill(false), None);
    assert_eq!(bounds(), alone);

    // Not set up any more, and the end.
    send(CoreEvent::Listening(None));
    assert!(!is_up());
    asks(Some((34, &GUEST)));
    question_window::stop();
    assert!(question_window::with(|card| card.shown()).is_none());
    mark_window::stop();
    pill_window::stop();
}
