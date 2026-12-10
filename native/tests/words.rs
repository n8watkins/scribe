//! The Words page in the main window on Slint's headless platform, on the
//! fixture engine: every control of the three cards by mouse (clicks), by
//! keyboard (keys sent to the window) and through the accessibility tree,
//! each reaching the engine with the right command; a refused save; the
//! engine's events (replacements.txt edited elsewhere, the model changed);
//! the format guide's dialog; and the page's state going, with what was
//! typed saved, when the page closes. The same with real keys and mouse on a
//! real window is `scripts/words.ps1`, on a Windows runner. One test, so the
//! testing backend (with its event loop) is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::events::CoreEvent;
use scribe_native::{
    nav::Page,
    pages::words::fixtures::{self, FixtureWords},
    state::ShellState,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread (the redraws), as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.words() {
            page.wait_idle();
        }
        slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        })
        .unwrap();
        slint::run_event_loop().unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        slint::platform::update_timers_and_animations();
    }
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn field(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::TextInput).unwrap_or_else(|| panic!("the {label} field"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn click(e: &ElementHandle) {
    // Apart from the click before it, so two clicks are never one double
    // click.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(800));
    e.mock_single_click(PointerEventButton::Left);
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

/// Types `text` into the field that has the focus, key by key.
fn type_keys(ui: &Ui, text: &str) {
    for c in text.chars() {
        press(ui, c.to_string());
    }
}

/// Clicks into `label`'s field, selects what it holds and types `text`.
fn retype(ui: &Ui, label: &str, text: &str) {
    click(&field(ui, label));
    // Select all, then the typed text replaces it.
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press(ui, "a");
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    press(ui, Key::Backspace);
    type_keys(ui, text);
}

fn heard(engine: &FixtureWords, call: &str) -> bool {
    engine.calls().iter().any(|c| c == call)
}

#[test]
fn the_words_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureWords::new(None));
    main.use_words(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    // Standard's size, so the whole page is in view.
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.words().is_none(), "no page state before Words opens");
    main.navigate(Page::Words);
    pump(&main);
    assert!(main.words().is_some());
    assert_eq!(ui.get_page_title(), "Words");
    assert!(heard(&engine, "settings") && heard(&engine, "replacements"));

    // ---- the three cards ----
    for card in ["Custom words", "Filler words", "Replacements"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert!(says(&ui, "56 / 450"));
    assert!(says(&ui, "6 replacements in replacements.txt"));
    assert_eq!(
        with_role(&ui, "Replacements", AccessibleRole::List)
            .and_then(|l| l.accessible_item_count()),
        Some(6)
    );

    // ---- custom words: typed, the counter follows, saved when left ----
    retype(&ui, "Custom words", "Tauri, Claude");
    pump(&main);
    assert!(says(&ui, "13 / 450"), "the counter follows the keys");
    assert!(
        !heard(&engine, "set vocabularyPrompt=\"Tauri, Claude\""),
        "nothing saved while typing"
    );
    press(&ui, Key::Tab);
    pump(&main);
    assert!(
        heard(&engine, "set vocabularyPrompt=\"Tauri, Claude\""),
        "{:?}",
        engine.calls()
    );
    // Write it as a sentence, by mouse.
    click(&button(&ui, "Write it as a sentence"));
    pump(&main);
    assert_eq!(
        engine.stored().vocabulary,
        "My notes mention Tauri and Claude."
    );
    assert!(
        with_role(&ui, "Write it as a sentence", AccessibleRole::Button).is_none(),
        "a sentence offers no rewrite"
    );
    // Over the limit: the warning, Keep what fits by keyboard.
    field(&ui, "Custom words").set_accessible_value(fixtures::LONG_HINT);
    pump(&main);
    let length = fixtures::LONG_HINT.len();
    assert!(says(&ui, &format!("{length} / 450")));
    assert!(says(
        &ui,
        &format!(
            "Over by {} characters. Whisper won't see the end. Move words it keeps getting wrong to Replacements.",
            length - 450
        )
    ));
    let keep = button(&ui, "Keep what fits");
    keep.invoke_accessible_default_action();
    pump(&main);
    assert!(engine.stored().vocabulary.len() <= 450);
    assert!(fixtures::LONG_HINT.starts_with(&engine.stored().vocabulary));

    // ---- filler words ----
    let switch = with_role(&ui, "Remove filler words", AccessibleRole::Switch).unwrap();
    assert_eq!(switch.accessible_checked(), Some(false));
    click(&switch);
    pump(&main);
    assert!(heard(&engine, "set fillerSuppressionEnabled=true"));
    // Space flips it back, from the keyboard.
    press(&ui, " ");
    pump(&main);
    assert!(
        heard(&engine, "set fillerSuppressionEnabled=false"),
        "{:?}",
        engine.calls()
    );
    // More (named as today's, "More about <setting>") shows the rest of the
    // sentence, and only its own row's.
    click(&button(&ui, "More about Remove filler words"));
    pump(&main);
    let row = with_role(&ui, "Remove filler words", AccessibleRole::Groupbox).unwrap();
    assert_eq!(
        row.accessible_description().as_deref(),
        Some(
            "Remove \"um\" and \"uh\" when you pause around them. Fluent uses such as \"oh no\" or \"like this\" stay. Runs on this computer."
        )
    );
    assert!(
        with_role(
            &ui,
            "More about Remove filler words",
            AccessibleRole::Button
        )
        .is_none()
    );
    assert!(with_role(&ui, "More about Filler words", AccessibleRole::Button).is_some());
    // The list, saved when left.
    retype(&ui, "Filler words, comma-separated", "um uh Like");
    press(&ui, Key::Tab);
    pump(&main);
    assert_eq!(engine.stored().filler_words, ["um", "uh", "like"]);
    assert_eq!(
        field(&ui, "Filler words, comma-separated")
            .accessible_value()
            .as_deref(),
        Some("um, uh, like")
    );
    // Advanced, by mouse: the pause, off while removal is off.
    assert!(
        with_role(
            &ui,
            "Pause length before removing a filler, in milliseconds",
            AccessibleRole::TextInput
        )
        .is_none()
    );
    click(&button(&ui, "Advanced"));
    pump(&main);
    // With removal off the pause field is disabled and the row says what
    // turns it off; with removal on, neither.
    const BLOCKED: &str = "Off because Remove filler words is off.";
    let pause_field = || {
        field(
            &ui,
            "Pause length before removing a filler, in milliseconds",
        )
    };
    assert_eq!(pause_field().accessible_enabled(), Some(false));
    assert!(says(&ui, BLOCKED), "the note shows while removal is off");
    switch.invoke_accessible_default_action();
    pump(&main);
    assert_eq!(pause_field().accessible_enabled(), Some(true));
    assert!(!says(&ui, BLOCKED), "the note goes when removal is on");
    retype(
        &ui,
        "Pause length before removing a filler, in milliseconds",
        "2x000",
    );
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        heard(&engine, "set fillerPauseThresholdMs=1500"),
        "{:?}",
        engine.calls()
    );
    assert_eq!(
        field(
            &ui,
            "Pause length before removing a filler, in milliseconds"
        )
        .accessible_value()
        .as_deref(),
        Some("1500")
    );

    // ---- a refused save: the value goes back, the line says why ----
    engine.fail_next("The settings could not be saved.");
    let switch = with_role(&ui, "Remove filler words", AccessibleRole::Switch).unwrap();
    switch.invoke_accessible_default_action();
    pump(&main);
    assert_eq!(switch.accessible_checked(), Some(true), "back on");
    assert!(says(&ui, "The settings could not be saved."));
    // Said at once: the line's message is in an assertive live region.
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "The settings could not be saved.").any(|e| {
            e.accessible_live_region()
                == Some(i_slint_backend_testing::AccessibleLiveness::Assertive)
        }),
        "the refused save is announced"
    );
    let reads = engine.calls().iter().filter(|c| *c == "settings").count();
    button(&ui, "Refresh").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        engine.calls().iter().filter(|c| *c == "settings").count(),
        reads + 1
    );

    // ---- replacements: add by keyboard ----
    retype(&ui, "Heard", "get hub");
    retype(&ui, "Written", "GitHub");
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        heard(&engine, "add get hub -> GitHub"),
        "{:?}",
        engine.calls()
    );
    assert!(says(&ui, "Added 1."));
    assert!(says(&ui, "7 replacements in replacements.txt"));
    assert_eq!(field(&ui, "Heard").accessible_value().as_deref(), Some(""));
    // The same heard phrase again, by mouse: a duplicate.
    retype(&ui, "Heard", "Get Hub");
    retype(&ui, "Written", "GitHub");
    pump(&main);
    click(&button(&ui, "Add"));
    pump(&main);
    assert!(
        says(&ui, "Added 0; 1 you already had."),
        "{:?} heard {:?} written {:?}",
        engine.calls(),
        field(&ui, "Heard").accessible_value(),
        field(&ui, "Written").accessible_value()
    );
    // Find filters; none says so.
    retype(&ui, "Find a replacement", "claude");
    pump(&main);
    let list = || with_role(&ui, "Replacements", AccessibleRole::List).unwrap();
    assert_eq!(list().accessible_item_count(), Some(1));
    retype(&ui, "Find a replacement", "nothing like this");
    pump(&main);
    assert!(with_role(&ui, "No match.", AccessibleRole::ListItem).is_some());
    retype(&ui, "Find a replacement", "");
    pump(&main);
    // A mouse click in Find places the caret where it lands (the click area
    // around the text does not take it): a key then goes in mid-text.
    let long = "abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnop";
    retype(&ui, "Find a replacement", long);
    click(&field(&ui, "Find a replacement"));
    type_keys(&ui, "X");
    let value = field(&ui, "Find a replacement")
        .accessible_value()
        .unwrap_or_default();
    assert!(
        value.contains('X') && !value.ends_with('X'),
        "the click placed the caret mid-text: {value}"
    );
    retype(&ui, "Find a replacement", "");
    pump(&main);
    // Remove, by mouse.
    click(&button(&ui, "Remove clawed"));
    pump(&main);
    assert!(heard(&engine, "remove clawed -> Claude"));
    assert!(says(&ui, "6 replacements in replacements.txt"));
    // The file changes under the list (the watcher) between its drawing and
    // a click: the click removes the row it was on, not what moved there.
    let under_mouse = button(&ui, "Remove super base");
    let page = main.words().unwrap();
    let mut info = engine.info();
    info.rows.remove(0);
    engine.set_info(info.clone());
    page.on_event(&CoreEvent::ReplacementsChanged(info));
    click(&under_mouse);
    pump(&main);
    assert!(
        heard(&engine, "remove super base -> Supabase"),
        "{:?}",
        engine.calls()
    );
    assert!(says(&ui, "4 replacements in replacements.txt"));
    // Copy all: Copied for a moment.
    click(&button(&ui, "Copy all"));
    pump(&main);
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("copy t hub -> T-Hub | scribe app -> Scribe | "))
    );
    assert!(with_role(&ui, "Copied", AccessibleRole::Button).is_some());
    std::thread::sleep(scribe_native::pages::words::COPIED_FOR + Duration::from_millis(200));
    pump(&main);
    assert!(with_role(&ui, "Copy all", AccessibleRole::Button).is_some());
    // Open file goes through the engine's opener.
    button(&ui, "Open file").invoke_accessible_default_action();
    pump(&main);
    assert!(heard(&engine, "open-file"));

    // ---- the format guide ----
    let back = ui.global::<scribe_native::ui::FocusReturn>();
    click(&button(&ui, "Format"));
    pump(&main);
    assert!(with_role(&ui, "How to write replacements", AccessibleRole::Groupbox).is_some());
    // Its `init` kept the clicked Format button as the overlay's opener.
    let format = back.get_opener_overlay();
    assert!(format >= 0, "the guide kept its opener");
    click(&button(&ui, "Full guide"));
    pump(&main);
    assert!(heard(
        &engine,
        &format!("open {}", scribe_native::pages::words::engine::GUIDE_URL)
    ));
    // Close has the focus first; Escape closes, and the page's overlays
    // give Format the focus back, with the ring (closed with a key).
    press(&ui, Key::Escape);
    pump(&main);
    assert!(with_role(&ui, "How to write replacements", AccessibleRole::Groupbox).is_none());
    assert_eq!(back.get_given(), format, "Format has the focus back");
    assert!(back.get_returned_ring(), "closed with Escape: the ring");
    // It is the real focus: Enter opens the guide again. A click on the
    // scrim closes it, and Format gets the focus back with no ring.
    press(&ui, Key::Return);
    pump(&main);
    assert!(with_role(&ui, "How to write replacements", AccessibleRole::Groupbox).is_some());
    let corner = slint::LogicalPosition::new(4.0, 700.0);
    let button_left = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: corner });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: corner,
        button: button_left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: corner,
        button: button_left,
    });
    pump(&main);
    assert!(with_role(&ui, "How to write replacements", AccessibleRole::Groupbox).is_none());
    assert_eq!(
        back.get_given(),
        format,
        "a click on the scrim: back on Format"
    );
    assert!(!back.get_returned_ring(), "closed with a click: no ring");

    // ---- paste a list ----
    click(&button(&ui, "Paste a list"));
    pump(&main);
    field(&ui, "Replacements to add, one per line").set_accessible_value(fixtures::PASTE);
    pump(&main);
    // "get hub" was added and "nate builds" removed above: two new.
    assert!(says(&ui, "2 new, 1 already there, 1 not understood"));
    click(&button(&ui, "Add 2"));
    pump(&main);
    assert!(
        heard(&engine, "add nate builds -> n8builds | view ex -> Vue X"),
        "{:?}",
        engine.calls()
    );
    assert!(
        with_role(&ui, "Paste a list", AccessibleRole::Button).is_some(),
        "the box closed"
    );
    // Import file: the picked file's text in the box; Cancel closes it.
    click(&button(&ui, "Import file"));
    pump(&main);
    assert_eq!(
        field(&ui, "Replacements to add, one per line")
            .accessible_value()
            .as_deref(),
        Some(fixtures::PICKED_FILE)
    );
    click(&button(&ui, "Cancel"));
    pump(&main);
    assert!(
        with_role(
            &ui,
            "Replacements to add, one per line",
            AccessibleRole::TextInput
        )
        .is_none()
    );

    // ---- the engine's events ----
    let page = main.words().unwrap();
    let mut info = engine.info();
    info.skipped_lines = vec![4, 11];
    page.on_event(&CoreEvent::ReplacementsChanged(info));
    pump(&main);
    assert!(says(
        &ui,
        "2 lines skipped: 4, 11. Each needs \"heard -> written\"."
    ));
    let mut parakeet = engine.stored();
    parakeet.parakeet = true;
    page.on_event(&CoreEvent::SettingsChanged(fixtures::app_settings(
        &parakeet,
    )));
    pump(&main);
    assert!(says(
        &ui,
        "Not used by Parakeet. Kept for Whisper models. Replacements work with every model."
    ));
    assert!(with_role(&ui, "Keep what fits", AccessibleRole::Button).is_none());
    click(&button(&ui, "Change model"));
    pump(&main);
    assert_eq!(ui.get_page_title(), "Models & language");
    assert!(
        main.words().is_none(),
        "the page's state goes with the page"
    );

    // ---- what was typed is saved when the page closes ----
    main.navigate(Page::Words);
    pump(&main);
    field(&ui, "Custom words").set_accessible_value("typed and left");
    pump(&main);
    main.close();
    pump(&main);
    for _ in 0..200 {
        if engine.stored().vocabulary == "typed and left" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(engine.stored().vocabulary, "typed and left");
    assert!(main.words().is_none());
}
