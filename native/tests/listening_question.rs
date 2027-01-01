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
        Answered,
        on_calls::Choice,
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
    made_up, mark_window,
    on_screen::{NoticeKind, Pick, Told},
    pill_window,
    place::Rect,
    question_window::{
        self, COMES_BACK_AFTER, LOOKS_AGAIN, RECORD_COMES_BACK_AFTER, SETTLES_IN, STAYS_FOR, Said,
        WARNS_AFTER,
    },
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
            question: question_about(about),
        }),
    })));
}

fn question_about(about: &About) -> shown::Question {
    shown::question(about, Time(0), |_| "9:02 AM".into())
}

fn yes(number: u64) -> Said {
    let pick = Pick::Listening(true);
    Said::Answer { number, pick }
}

fn no(number: u64) -> Said {
    let pick = Pick::Listening(false);
    Said::Answer { number, pick }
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
    let answers: Rc<RefCell<Vec<Said>>> = Rc::default();
    let heard = answers.clone();
    let start = AppSettings::default();
    let recording = AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: Default::default(),
    };
    pill_window::start(CoreCell::new(), None, Some(recording));
    mark_window::start(CoreCell::new(), &start, |_| {});
    question_window::start(&start, move |said| {
        heard.borrow_mut().push(said);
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
        let question = question_about(about);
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
        assert_eq!(answers.take(), [yes(number)]);
        asks(None);
    }
    let said = question_about(&still_here).words;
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
    window.invoke_answer(1);
    advance(Duration::from_millis(1));
    assert_eq!(answers.take(), [no(4)]);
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
    window.invoke_answer(1);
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
    assert_eq!(answers.take(), [yes(7)]);
    // The same after an answer here: a double click answers one question.
    asks(Some((8, &call)));
    assert!(is_up());
    click("Pause for this call");
    assert_eq!(answers.take(), []);
    advance(SETTLES_IN);
    click("Pause for this call");
    assert_eq!(answers.take(), [no(8)]);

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
    assert_eq!(answers.take(), [no(21)]);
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
    assert_eq!(answers.take(), [yes(27)]);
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

    asks(None);
    a_call_to_record(&answers);
    a_recorded_call(&answers);

    // Not set up any more, and the end.
    nothing();
    assert!(!is_up());
    asks(Some((34, &GUEST)));
    question_window::stop();
    assert!(question_window::with(|card| card.shown()).is_none());
    mark_window::stop();
    pill_window::stop();
}

/// One of the made-up states, with the number of its question.
fn made_up(name: &str, number: u64) -> Told {
    let mut told = made_up::listening(name).expect("a state").told;
    if let Some(asked) = &mut told.calls.question {
        asked.number = number;
    }
    told
}

/// Listening and the calls, one after the other as scribe-core tells them.
fn tell(told: Told) {
    told.events().into_iter().for_each(send);
}

/// Listening is not set up, and no call is there.
fn nothing() {
    tell(Told::default());
}

/// The card is as high as what is on it, whatever was on it before: looking
/// for an element has Slint make every row, and the height is right after it.
/// The card stays up in between, because Slint's own `show` makes the rows
/// too, and on Windows the card is shown without it (`win::show_on_top`).
fn is_as_high_as_its_answers(before: &str, name: &str) {
    nothing();
    tell(made_up(before, 900));
    assert!(is_up());
    tell(made_up(name, 901));
    let given = bounds().h;
    let _ = ElementHandle::find_by_accessible_label(&ui(), "Yes, record this call").next();
    let needed = ui().get_tall().ceil() as i32;
    assert_eq!(given, needed, "{name} after {before}");
    nothing();
}

/// The card that explains what each answer does.
fn a_call_to_record(answers: &RefCell<Vec<Said>>) {
    let asks = |name, number| tell(made_up(name, number));
    let says = |number, choice| {
        let pick = Pick::Call(choice);
        Said::Answer { number, pick }
    };
    let button = |text: &str| ElementHandle::find_by_accessible_label(&ui(), text).next();

    for (before, name) in [
        ("recording-silent", "call-records"),
        ("call-records", "call-browser"),
        ("call-browser", "call-alone"),
        ("call-alone", "recording-second"),
    ] {
        is_as_high_as_its_answers(before, name);
    }

    asks("call-records", 40);
    assert!(is_up());
    for (text, does) in [
        ("Yes, record this call", "You and Discord, no other app"),
        ("Yes, keep listening", "Only what your microphone hears"),
        ("Pause for this call", "Nothing is saved"),
    ] {
        let button = button(text).unwrap_or_else(|| panic!("no button {text:?}"));
        assert_eq!(button.accessible_description().unwrap(), does);
    }
    let card = bounds();
    assert_eq!(card.h, ui().get_tall().ceil() as i32);
    assert!((250..400).contains(&card.h), "{card:?}");

    // It came up under the mouse: that click was for something else.
    click("Yes, record this call");
    assert_eq!(answers.take(), []);
    assert!(is_up());
    advance(SETTLES_IN);
    click("Yes, record this call");
    assert_eq!(answers.take(), [says(40, Choice::Record)]);
    assert!(!is_up());

    // It did not work: the question is back, and says what that means.
    question_window::answered(40, Answered::Failed);
    advance(Duration::ZERO);
    assert!(is_up());
    let failed = "That didn't work, so nothing is recorded. Try again.";
    assert_eq!(ui().get_failed(), failed);
    advance(SETTLES_IN);
    click("Yes, record this call");
    assert_eq!(answers.take(), [says(40, Choice::Record)]);
    // Two devices take a while to open; then it was lost after all.
    advance(COMES_BACK_AFTER + Duration::from_millis(10));
    assert!(!is_up());
    advance(RECORD_COMES_BACK_AFTER);
    assert!(is_up());
    assert_eq!(ui().get_failed(), "", "nothing is known to have failed");
    tell(made_up("recording-starts", 0));
    assert!(!is_up(), "the red mark takes over");

    // Another app in a browser, and with all-day listening off.
    asks("call-browser", 41);
    let browser = button("Yes, record this call").unwrap();
    let does = browser.accessible_description().unwrap();
    assert!(does.contains("other tabs that play sound"), "{does}");
    asks("call-alone", 42);
    assert!(button("Yes, keep listening").is_none());
    advance(SETTLES_IN);
    click("Not this call");
    assert_eq!(answers.take(), [says(42, Choice::NotThisCall)]);

    // During a recorded call nothing else can be recorded.
    asks("recording-second", 43);
    assert!(is_up());
    assert!(button("Yes, record this call").is_none());
    nothing();
    assert!(!is_up());
}

/// What is wrong with the call, one card at a time.
fn a_recorded_call(answers: &RefCell<Vec<Said>>) {
    let shows = |name| tell(made_up(name, 50));
    let title = || ui().get_question().to_string();
    let over = nothing;
    let moment = Duration::from_millis(20);

    shows("recording");
    assert!(!is_up(), "all is well");

    // ---- put away for the whole call ----
    for name in ["recording-silent", "recording-everything"] {
        shows(name);
        assert!(is_up(), "{name}");
        advance(SETTLES_IN);
        click("OK");
        assert!(!is_up());
        // It is over and comes again.
        shows("recording");
        shows(name);
        assert!(!is_up(), "{name} was read");
        over();
    }
    assert_eq!(answers.take(), []);
    shows("recording-silent");
    assert!(is_up(), "another call");
    over();

    // ---- a side that is missing ----
    shows("recording-my-side");
    assert!(!is_up(), "it may be a headset that is plugged in");
    advance(WARNS_AFTER - moment);
    shows("recording");
    advance(2 * moment);
    assert!(!is_up(), "and it was");
    shows("recording-my-side");
    advance(WARNS_AFTER + moment);
    assert!(is_up());
    assert_eq!(title(), "Your side is not being recorded");
    advance(SETTLES_IN);
    click("OK");
    assert!(!is_up());
    // Once more, later in the call.
    shows("recording");
    shows("recording-my-side");
    advance(WARNS_AFTER + moment);
    assert!(is_up());
    over();
    assert!(!is_up());

    // ---- nothing can be saved ----
    shows("recording-not-saved");
    assert!(is_up());
    over();

    // ---- "Still on the call?" ----
    shows("recording-still-on");
    assert_eq!(title(), "Still on the call?");
    advance(SETTLES_IN);
    click("Still on the call");
    assert_eq!(answers.take(), [Said::StillOn(made_up::CALL)]);
    assert!(!is_up());
    advance(COMES_BACK_AFTER + moment);
    assert!(is_up(), "it was not heard");
    shows("recording");
    assert!(!is_up());

    // ---- "Stop" failed ----
    question_window::not_stopped("Discord");
    advance(Duration::ZERO);
    assert!(is_up());
    let said = format!("{} {}", title(), ui().get_words());
    assert!(said.contains("may still be open"), "{said}");
    // Also when nothing is recorded any more.
    over();
    assert!(is_up());
    advance(SETTLES_IN);
    click("OK");
    assert!(!is_up());
    let still_on = made_up("recording-still-on", 0).calls.recording.unwrap();
    assert_eq!(still_on.notices[0].kind, NoticeKind::StillOnTheCall);
}
