//! The main window's notices on Slint's headless platform, fed engine
//! events through the shell's state as the host feeds them: each event's
//! notice appears with today's words and is said as a live region, the
//! "Notifications" setting turns off what it turns off today, at most two
//! show, each goes after its time (the clock is driven, never slept on),
//! "Transcribe anyway" works by keyboard, by mouse and by a screen reader, a
//! page's own notice can offer "Undo" for 10 seconds,
//! Escape dismisses, Ctrl+K works from a notice's button, a notice never
//! takes the focus from what the user is typing in and never leaves it on
//! nothing, and a window opened again does not say its notices twice. One
//! test, so the testing backend is set up once.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_core::{
    error::CommandError, events::CoreEvent, mic_check::MicOff, models::ModelStatus,
    settings::AppSettings,
};
use scribe_native::{
    state::ShellState,
    toasts::{
        Toasts,
        fixtures::{self as f, FixtureToasts},
        model::{Tone, Transcribed},
    },
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

fn advance(by: Duration) {
    i_slint_backend_testing::mock_elapsed_time(by);
    slint::platform::update_timers_and_animations();
}

/// Lets "Transcribe anyway" finish on its thread, then runs what it queued
/// for the interface thread, as the event loop would.
fn pump(toasts: &Toasts) {
    toasts.wait_idle();
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    slint::platform::update_timers_and_animations();
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn with_modifier(ui: &Ui, modifier: Key, text: impl Into<slint::SharedString>) {
    let held: slint::SharedString = modifier.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: held.clone() });
    press(ui, text);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: held });
    slint::platform::update_timers_and_animations();
}

/// Shift+Tab as Windows sends it: Tab with Shift held.
fn shift_tab(ui: &Ui) {
    with_modifier(ui, Key::Shift, Key::Tab);
}

fn type_text(ui: &Ui, text: &str) {
    for letter in text.chars() {
        press(ui, letter.to_string());
    }
}

/// The notice saying `message`, as a screen reader finds it.
fn notice(ui: &Ui, message: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, message)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn shows(ui: &Ui, message: &str) -> bool {
    notice(ui, message).is_some()
}

fn button(ui: &Ui, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
}

fn search_value(ui: &Ui) -> String {
    ElementHandle::find_by_accessible_label(ui, "Search settings")
        .next()
        .and_then(|field| field.accessible_value())
        .unwrap_or_default()
        .to_string()
}

fn clear(toasts: &Toasts) {
    for toast in toasts.toasts() {
        toasts.dismiss(toast.id);
    }
    slint::platform::update_timers_and_animations();
}

#[test]
fn the_notices_follow_the_engine_and_never_take_the_focus() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let toasts = main.toasts();
    let engine = Arc::new(FixtureToasts::new());
    toasts.use_engine(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().expect("the window is open");
    slint::platform::update_timers_and_animations();
    let send = |event: CoreEvent| {
        state.apply(&event);
        slint::platform::update_timers_and_animations();
    };

    // ---- nothing shows until there is something to say ----
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Notices")
            .next()
            .is_none(),
        "an empty stack is not in the tree"
    );

    // ---- "Notifications" is off until the settings say otherwise ----
    send(f::transcribed("hello"));
    assert!(!shows(&ui, "Transcript ready."));
    send(f::settings(true, true));

    // ---- every event's notice, said as a live region ----
    let cases: Vec<(CoreEvent, &str, AccessibleLiveness)> = vec![
        (
            f::recording_started("USB Mic", false),
            "Recording with USB Mic.",
            AccessibleLiveness::Polite,
        ),
        (
            f::recording_started("Laptop Mic", true),
            "Your chosen microphone isn't connected, so Scribe is using Laptop Mic.",
            AccessibleLiveness::Polite,
        ),
        (
            f::recording_stopped("too_short", None),
            "Recording was too short. Hold the hotkey longer and try again.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::recording_error("recording_failed", "Recording failed."),
            "Recording failed.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::transcribed("hello"),
            "Transcript ready.",
            AccessibleLiveness::Polite,
        ),
        (
            f::model_progress(ModelStatus::Downloaded),
            "Model downloaded.",
            AccessibleLiveness::Polite,
        ),
        (
            f::output("completed", "Pasted into the active app."),
            "Pasted into the active app.",
            AccessibleLiveness::Polite,
        ),
        (
            f::output("paste_skipped", "Copied. Paste skipped."),
            "Copied. Paste skipped.",
            AccessibleLiveness::Polite,
        ),
        (
            f::save_failed("The dictation could not be saved."),
            "The dictation could not be saved.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::nothing_heard("Nothing heard.", false),
            "Nothing heard.",
            AccessibleLiveness::Polite,
        ),
        (
            f::microphone_off(MicOff::Muted, "Your microphone is muted."),
            "Your microphone is muted.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::output_failed("Paste failed."),
            "Paste failed.",
            AccessibleLiveness::Assertive,
        ),
        (
            CoreEvent::SelectionTransformed("x".into()),
            "Selection transformed.",
            AccessibleLiveness::Polite,
        ),
        (
            CoreEvent::SelectionTransformFailed(String::new()),
            "Couldn't transform the selection.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::hotkeys_failed(&[("Ctrl+Backquote", "Taken.")]),
            "Hotkey(s) failed to register: Ctrl + ~ (tilde): Taken.",
            AccessibleLiveness::Assertive,
        ),
        (
            f::update("0.17.0", true, true),
            "Scribe 0.17.0 is available. Open General to install it.",
            AccessibleLiveness::Polite,
        ),
    ];
    for (event, message, live) in cases {
        send(event);
        let shown = notice(&ui, message).unwrap_or_else(|| panic!("no notice says {message:?}"));
        assert_eq!(shown.accessible_live_region(), Some(live), "{message}");
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Notices")
                .any(|e| e.accessible_role() == Some(AccessibleRole::Groupbox)),
            "the stack is a region named Notices"
        );
        clear(&toasts);
        assert!(
            !shows(&ui, message),
            "{message} stayed after it was dismissed"
        );
    }

    // ---- with the setting off, only what is always said ----
    send(f::settings(false, true));
    send(f::transcribed("hello"));
    send(f::output_failed("Paste failed."));
    assert!(!shows(&ui, "Transcript ready.") && !shows(&ui, "Paste failed."));
    send(f::save_failed("Not saved."));
    assert!(shows(&ui, "Not saved."));
    clear(&toasts);
    send(f::settings(true, true));

    // ---- at most two: the oldest goes ----
    send(f::output("completed", "One."));
    send(f::output("completed", "Two."));
    send(f::output("completed", "Three."));
    assert!(!shows(&ui, "One.") && shows(&ui, "Two.") && shows(&ui, "Three."));
    assert_eq!(toasts.toasts().len(), 2);
    clear(&toasts);

    // ---- each goes after its time; an offer stays ----
    send(f::output("completed", "Pasted."));
    advance(Duration::from_millis(4_900));
    assert!(shows(&ui, "Pasted."), "gone before five seconds");
    advance(Duration::from_millis(200));
    assert!(!shows(&ui, "Pasted."), "still there after five seconds");
    send(f::output_failed("Paste failed."));
    advance(Duration::from_millis(8_900));
    assert!(
        shows(&ui, "Paste failed."),
        "an error went before nine seconds"
    );
    advance(Duration::from_millis(200));
    assert!(
        !shows(&ui, "Paste failed."),
        "an error stayed past nine seconds"
    );
    send(f::nothing_heard("Nothing heard. Kept.", true));
    advance(Duration::from_secs(60));
    assert!(
        shows(&ui, "Nothing heard. Kept."),
        "the offer went on its own"
    );
    // A plain notice after it pushes nothing out but itself.
    send(f::output("completed", "A."));
    send(f::output("completed", "B."));
    assert!(shows(&ui, "Nothing heard. Kept.") && shows(&ui, "B.") && !shows(&ui, "A."));
    clear(&toasts);

    // ---- the quiet spell after a lost microphone ends on its own ----
    send(f::microphone_off(MicOff::Lost, "The microphone went away."));
    send(f::transcribed("salvaged"));
    assert!(
        !shows(&ui, "Transcript ready."),
        "the salvage's notice was not quieted"
    );
    advance(Duration::from_millis(8_100));
    send(f::transcribed("later"));
    assert!(
        shows(&ui, "Transcript ready."),
        "the quiet spell never ended"
    );
    clear(&toasts);

    // ---- "Transcribe anyway" by keyboard: the last Tab stops ----
    let offer = "Nothing heard. The recording was kept.";
    send(f::nothing_heard(offer, true));
    assert!(button(&ui, "Transcribe anyway").is_some() && button(&ui, "Dismiss").is_some());
    // Shift+Tab from the window goes round to the last stop: Dismiss.
    shift_tab(&ui);
    press(&ui, " ");
    assert!(!shows(&ui, offer), "Space on Dismiss did not dismiss");
    assert_eq!(engine.calls(), 0, "Dismiss transcribed");

    send(f::nothing_heard(offer, true));
    shift_tab(&ui);
    press(&ui, Key::Escape);
    assert!(!shows(&ui, offer), "Escape did not dismiss");
    assert_eq!(engine.calls(), 0);

    send(f::nothing_heard(offer, true));
    shift_tab(&ui);
    shift_tab(&ui);
    press(&ui, Key::Return);
    assert!(!shows(&ui, offer), "the offer stayed after its button");
    pump(&toasts);
    assert_eq!(engine.calls(), 1);
    assert!(shows(&ui, "Still nothing heard in that recording."));
    clear(&toasts);
    // The window has the focus back: Ctrl+K reaches the search.
    with_modifier(&ui, Key::Control, "k");
    type_text(&ui, "z");
    assert_eq!(search_value(&ui), "z", "the focus was lost with the notice");
    press(&ui, Key::Escape);

    // ---- by mouse, with History off ----
    send(f::settings(true, false));
    engine.answer(Ok(Transcribed::Text {
        text: "quiet words".into(),
        note: false,
    }));
    send(f::nothing_heard(offer, true));
    button(&ui, "Transcribe anyway")
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    pump(&toasts);
    assert_eq!(engine.calls(), 2);
    assert!(shows(
        &ui,
        "History is off, so it is not saved there. Paste last has it: \u{201c}quiet words\u{201d}"
    ));
    clear(&toasts);
    send(f::nothing_heard(offer, true));
    button(&ui, "Dismiss")
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    assert!(!shows(&ui, offer));

    // ---- by a screen reader, and a refusal is said as an error ----
    send(f::settings(true, true));
    engine.answer(Err(CommandError::new(
        "nothing_heard_missing",
        "There is no recording to transcribe.",
    )));
    send(f::nothing_heard(offer, true));
    button(&ui, "Transcribe anyway")
        .unwrap()
        .invoke_accessible_default_action();
    pump(&toasts);
    assert_eq!(engine.calls(), 3);
    let refused = notice(&ui, "There is no recording to transcribe.").expect("the refusal");
    assert_eq!(
        refused.accessible_live_region(),
        Some(AccessibleLiveness::Assertive)
    );
    clear(&toasts);

    // ---- a notice never takes the focus from what the user types in ----
    with_modifier(&ui, Key::Control, "k");
    type_text(&ui, "mi");
    send(f::output("completed", "Pasted."));
    send(f::nothing_heard(offer, true));
    type_text(&ui, "c");
    assert_eq!(search_value(&ui), "mic", "a notice took the focus");
    assert!(shows(&ui, "Pasted.") && shows(&ui, offer));
    assert_eq!(engine.calls(), 3, "typing reached the offer's button");
    // And it goes on its time while the user types.
    advance(Duration::from_millis(5_100));
    type_text(&ui, "r");
    assert_eq!(search_value(&ui), "micr");
    assert!(!shows(&ui, "Pasted.") && shows(&ui, offer));
    press(&ui, Key::Escape);
    clear(&toasts);

    // ---- Ctrl+K from a notice's button reaches the search ----
    send(f::nothing_heard(offer, true));
    shift_tab(&ui);
    with_modifier(&ui, Key::Control, "k");
    type_text(&ui, "w");
    assert_eq!(search_value(&ui), "w", "Ctrl+K on a notice's button");
    assert!(shows(&ui, offer), "Ctrl+K dismissed the notice");
    assert_eq!(engine.calls(), 3);
    press(&ui, Key::Escape);
    clear(&toasts);

    // ---- a newer offer replaces the one whose button had the focus: the
    // window takes the focus back, so Ctrl+K still works ----
    for presses in [1, 2] {
        send(f::nothing_heard(offer, true));
        for _ in 0..presses {
            shift_tab(&ui);
        }
        send(f::nothing_heard("Nothing heard again.", true));
        assert!(!shows(&ui, offer) && shows(&ui, "Nothing heard again."));
        with_modifier(&ui, Key::Control, "k");
        type_text(&ui, "x");
        assert_eq!(
            search_value(&ui),
            "x",
            "the focus was lost with the replaced notice ({presses} Shift+Tab)"
        );
        press(&ui, Key::Escape);
        clear(&toasts);
    }
    assert_eq!(engine.calls(), 3, "the replacement ran the button");

    // ---- a page's own notices: words alone, and "Undo" for 10 seconds,
    // which runs once ----
    toasts.say(Tone::Error, "The note could not be saved.");
    slint::platform::update_timers_and_animations();
    assert!(shows(&ui, "The note could not be saved."));
    assert!(button(&ui, "Undo").is_none());
    clear(&toasts);
    let undone = Rc::new(RefCell::new(Vec::new()));
    let offer_undo = |name: &'static str| {
        let undone = undone.clone();
        toasts.offer_undo(format!("{name} deleted."), move || {
            undone.borrow_mut().push(name);
        });
        slint::platform::update_timers_and_animations();
    };
    offer_undo("One");
    assert_eq!(
        notice(&ui, "One deleted.")
            .unwrap()
            .accessible_live_region(),
        Some(AccessibleLiveness::Polite)
    );
    advance(Duration::from_millis(9_500));
    assert!(shows(&ui, "One deleted."), "Undo went before its time");
    // By keyboard: past Dismiss to the button.
    shift_tab(&ui);
    shift_tab(&ui);
    press(&ui, Key::Return);
    assert_eq!(*undone.borrow(), ["One"]);
    assert!(!shows(&ui, "One deleted."), "the used notice stayed");
    // Not used: it goes, and nothing is undone.
    offer_undo("Two");
    advance(Duration::from_millis(10_100));
    assert!(!shows(&ui, "Two deleted."), "Undo stayed past its time");
    // Two deletes, each with its own Undo.
    offer_undo("Three");
    offer_undo("Four");
    let first = toasts.toasts()[0].id;
    toasts.act(first);
    toasts.act(first);
    assert_eq!(*undone.borrow(), ["One", "Three"]);
    assert!(shows(&ui, "Four deleted."));
    clear(&toasts);
    assert_eq!(*undone.borrow(), ["One", "Three"], "a dismissed Undo ran");
    assert_eq!(engine.calls(), 3, "Undo ran the other button");

    // ---- closed and opened again: the notices on screen are shown but not
    // said again; a new one is ----
    main.apply_settings(&AppSettings {
        minimize_to_tray: true,
        notifications_enabled: true,
        ..AppSettings::default()
    });
    send(f::save_failed("Not saved."));
    assert_eq!(
        notice(&ui, "Not saved.").unwrap().accessible_live_region(),
        Some(AccessibleLiveness::Assertive)
    );
    ui.window()
        .dispatch_event_with_result(WindowEvent::CloseRequested)
        .unwrap();
    advance(Duration::from_millis(50));
    assert!(!main.is_open(), "the window closed to the tray");
    drop(ui);
    // One arrives while the window is closed: kept, to be shown.
    send(f::recording_error(
        "recording_failed",
        "Closed-window error.",
    ));
    main.open_without_focus().unwrap();
    let ui = main.window().expect("the window opened again");
    slint::platform::update_timers_and_animations();
    assert_eq!(
        notice(&ui, "Not saved.").unwrap().accessible_live_region(),
        Some(AccessibleLiveness::Off),
        "a notice already said is said again"
    );
    assert_eq!(
        notice(&ui, "Closed-window error.")
            .unwrap()
            .accessible_live_region(),
        Some(AccessibleLiveness::Off),
        "a notice kept while the window was closed is read out on opening"
    );
    send(f::output_failed("Paste failed."));
    assert_eq!(
        notice(&ui, "Paste failed.")
            .unwrap()
            .accessible_live_region(),
        Some(AccessibleLiveness::Assertive)
    );
    // It still goes on its time.
    advance(Duration::from_secs(10));
    assert!(!shows(&ui, "Not saved.") && !shows(&ui, "Paste failed."));
}
