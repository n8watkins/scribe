//! The Hotkeys page in the main window on Slint's headless platform, on the
//! fixture engine, which never registers a hotkey: every control by mouse
//! and by keyboard, a combination recorded from real key events (modifiers
//! held, a modifier-only chord, Tab and Space as keys, the tilde), the
//! hotkeys released while a row records and back after every way a
//! recording ends (a combination saved, Escape, the button again, a
//! dialog taking the focus, a press on blank space, the window going to
//! the back, another page, the window closing), a screen reader's press,
//! the engine's refusals in today's words with the
//! working shortcut kept, Reset to defaults, Refresh, Tab, Shift+Tab,
//! Enter and Space outside a recording, and the row whose key cannot be
//! changed ("Paste your voice"). One test, so the testing backend is
//! set up once.

use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::events::CoreEvent;
use scribe_native::{
    nav::Page,
    pages::hotkeys::fixtures::FixtureHotkeys,
    state::ShellState,
    window::{Dialog, MainWindow},
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.hotkeys() {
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

/// Waits, with a deadline, for something a background job does.
fn until(main: &MainWindow, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        pump(main);
    }
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

/// A row's shortcut button, found by the start of its name.
fn bind(ui: &Ui, row: &str) -> ElementHandle {
    ElementHandle::find_by_element_type_name(ui, "BindKey")
        .find(|e| {
            e.accessible_label().is_some_and(|l| {
                l.starts_with(&format!("{row}:"))
                    || l.ends_with(&format!("for {row}. Press Escape to cancel"))
            })
        })
        .unwrap_or_else(|| panic!("the {row} shortcut"))
}

fn bind_name(ui: &Ui, row: &str) -> String {
    bind(ui, row).accessible_label().unwrap().to_string()
}

fn recording(ui: &Ui, row: &str) -> bool {
    bind_name(ui, row).starts_with("Capturing new keys")
}

fn row_line(ui: &Ui, row: &str) -> String {
    with_role(ui, row, AccessibleRole::Groupbox)
        .and_then(|g| g.accessible_description())
        .unwrap_or_default()
        .to_string()
}

fn down(ui: &Ui, text: impl Into<slint::SharedString>) {
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    slint::platform::update_timers_and_animations();
}

fn up(ui: &Ui, text: impl Into<slint::SharedString>) {
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    slint::platform::update_timers_and_animations();
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    down(ui, text.clone());
    up(ui, text);
}

fn shift_tab(ui: &Ui) {
    down(ui, Key::Shift);
    press(ui, Key::Tab);
    up(ui, Key::Shift);
}

#[test]
fn the_hotkeys_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureHotkeys::new(None));
    main.use_hotkeys(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.hotkeys().is_none(),
        "no page state before Hotkeys opens"
    );
    main.navigate(Page::Hotkeys);
    pump(&main);
    assert!(main.hotkeys().is_some());
    assert_eq!(ui.get_page_title(), "Hotkeys");
    assert!(engine.calls().contains(&"status".to_string()));

    // ---- the rows, in today's words ----
    assert_eq!(
        bind_name(&ui, "Toggle dictation"),
        "Toggle dictation: ~ (tilde). Click to change."
    );
    assert_eq!(
        bind_name(&ui, "Hold to talk"),
        "Hold to talk: Ctrl + Win. Click to change."
    );
    assert_eq!(
        row_line(&ui, "Toggle dictation"),
        "Acts on release. Hold it and tap Q to dictate a note"
    );
    assert_eq!(
        row_line(&ui, "Transform selection"),
        "Off while Local AI is off. Turn on Local AI to use it."
    );
    assert!(button(&ui, "Reset to defaults").accessible_enabled() == Some(true));
    let triggers = ElementHandle::find_by_accessible_label(&ui, "Act on key press or release")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::TabList))
        .count();
    assert_eq!(
        triggers, 5,
        "every row but Hold to talk has Press and Release"
    );

    // ---- "Paste your voice", under Toggle dictation: a row like the
    // others whose key is only said, with nothing to press or choose ----
    let row_top = |row: &str| {
        with_role(&ui, row, AccessibleRole::Groupbox)
            .unwrap_or_else(|| panic!("the {row} row"))
            .absolute_position()
            .y
    };
    assert!(row_top("Toggle dictation") < row_top("Paste your voice"));
    assert!(row_top("Paste your voice") < row_top("Paste last transcript"));
    assert_eq!(
        row_line(&ui, "Paste your voice"),
        "Tap it while you talk. The pill turns green and your recording is pasted as a .wav file, for AI chats that can listen. Tap again for text. Terminals always get text."
    );
    let fixed = |name: &str| {
        let keys: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "FixedKey").collect();
        assert_eq!(keys.len(), 2, "two keys that cannot be changed");
        keys.into_iter()
            .find(|k| k.accessible_label().is_some_and(|l| l.starts_with(name)))
            .unwrap_or_else(|| panic!("the {name} key"))
    };
    // "Take a note", under it, is the same kind of row.
    assert!(row_top("Paste your voice") < row_top("Take a note"));
    assert!(row_top("Take a note") < row_top("Paste last transcript"));
    assert_eq!(
        row_line(&ui, "Take a note"),
        "Starts a note, and saves it when pressed again. Or tap Alt while you dictate to save that as a note; tap again to undo."
    );
    let note_key = fixed("Take a note");
    assert_eq!(note_key.accessible_role(), Some(AccessibleRole::Text));
    assert_eq!(
        note_key.accessible_label().as_deref(),
        Some("Take a note: Alt + ~ (tilde). This key can't be changed.")
    );
    let key = fixed("Paste your voice");
    assert_eq!(key.accessible_role(), Some(AccessibleRole::Text));
    assert_eq!(
        key.accessible_label().as_deref(),
        Some("Paste your voice: Shift. This key can't be changed.")
    );
    let binds = ElementHandle::find_by_element_type_name(&ui, "BindKey").count();
    assert_eq!(binds, 6, "six keys that can");
    // A click on it records nothing.
    key.mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(!engine.calls().contains(&"suspend".to_string()));
    // Tab passes it by: from Toggle's button to Paste's choice, then to
    // Paste's button, which records Paste's own shortcut.
    bind(&ui, "Toggle dictation").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(recording(&ui, "Toggle dictation"));
    // A click on its key ends a recording, as one on any row's words does.
    key.mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(!recording(&ui, "Toggle dictation"));
    assert!(!engine.suspended());
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        recording(&ui, "Paste last transcript"),
        "Tab, Tab from Toggle's button reached Paste's"
    );
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!engine.suspended());
    // It says what to turn on while recordings are not kept, and follows
    // the settings while the page is open.
    let page = main.hotkeys().unwrap();
    let settings = engine.edit_settings(|s| s.save_audio_clips = false);
    page.on_event(&CoreEvent::SettingsChanged(settings));
    pump(&main);
    assert_eq!(
        row_line(&ui, "Paste your voice"),
        "Off while Save audio clips is off. Turn it on in Your data to paste your voice as a .wav file."
    );
    let settings = engine.edit_settings(|s| s.save_audio_clips = true);
    page.on_event(&CoreEvent::SettingsChanged(settings));
    pump(&main);
    assert!(row_line(&ui, "Paste your voice").starts_with("Tap it while you talk."));
    // Not kept: the page's state goes when the page does.
    drop(page);

    // ---- by mouse: a click records; Ctrl+Alt+K is saved ----
    bind(&ui, "Paste last transcript").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(recording(&ui, "Paste last transcript"));
    assert!(
        engine.suspended(),
        "the hotkeys are released while recording"
    );
    assert_eq!(
        button(&ui, "Reset to defaults").accessible_enabled(),
        Some(false),
        "Reset waits"
    );
    assert_eq!(
        bind(&ui, "Open Scribe").accessible_enabled(),
        Some(false),
        "the other rows wait"
    );
    down(&ui, Key::Control);
    down(&ui, Key::Alt);
    assert!(bind_name(&ui, "Paste last transcript").starts_with("Capturing"));
    press(&ui, "k");
    up(&ui, Key::Alt);
    up(&ui, Key::Control);
    pump(&main);
    assert!(!engine.suspended(), "a saved combination registers the set");
    assert_eq!(engine.stored_hotkeys().paste_last_transcript, "Ctrl+Alt+K");
    assert_eq!(
        bind_name(&ui, "Paste last transcript"),
        "Paste last transcript: Ctrl + Alt + K. Click to change."
    );

    // ---- a click again while recording stops it ----
    let paste = bind(&ui, "Paste last transcript");
    paste.mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    paste.mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(!recording(&ui, "Paste last transcript"));
    assert!(!engine.suspended(), "the button again");

    // ---- by keyboard: the focus is on Paste's button (clicked). Space
    // records, Escape ends it, the focus stays ----
    press(&ui, " ");
    pump(&main);
    assert!(recording(&ui, "Paste last transcript"), "Space records");
    assert!(engine.suspended());
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!recording(&ui, "Paste last transcript"), "Escape");
    assert!(!engine.suspended());
    assert_eq!(engine.stored_hotkeys().paste_last_transcript, "Ctrl+Alt+K");
    // Enter records too; Tab while recording is a key, not a move.
    press(&ui, Key::Return);
    pump(&main);
    assert!(recording(&ui, "Paste last transcript"), "Enter records");
    down(&ui, Key::Control);
    press(&ui, Key::Tab);
    up(&ui, Key::Control);
    pump(&main);
    assert_eq!(engine.stored_hotkeys().paste_last_transcript, "Ctrl+Tab");
    assert!(!engine.suspended());

    // ---- Tab order outside a recording, as today's: Paste's Press and
    // Release, then its button; Shift+Tab back ----
    // From Paste's button: Tab reaches Open Scribe's choice, then its
    // button; Enter there records Open Scribe.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        recording(&ui, "Open Scribe"),
        "Tab, Tab reached Open Scribe's button"
    );
    press(&ui, Key::Escape);
    pump(&main);
    // Shift+Tab: Open Scribe's choice (Press chosen); the arrow picks
    // Release, which is saved.
    shift_tab(&ui);
    press(&ui, Key::RightArrow);
    pump(&main);
    assert!(
        engine
            .calls()
            .contains(&"trigger open_dashboard=release".to_string())
    );
    assert_eq!(
        engine.stored_hotkeys().open_dashboard_trigger,
        scribe_core::settings::TriggerEdge::Release
    );
    // Shift+Tab once more: Paste's button, before Open Scribe's choice.
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert!(
        recording(&ui, "Paste last transcript"),
        "Shift+Tab reached Paste's button"
    );
    press(&ui, Key::Escape);
    pump(&main);

    // ---- the tilde: recorded as today's Backquote ----
    bind(&ui, "Toggle dictation").mock_single_click(PointerEventButton::Left);
    pump(&main);
    down(&ui, Key::Shift);
    press(&ui, "~");
    up(&ui, Key::Shift);
    pump(&main);
    assert_eq!(engine.stored_hotkeys().toggle_dictation, "Shift+Backquote");
    assert_eq!(
        bind_name(&ui, "Toggle dictation"),
        "Toggle dictation: Shift + ~ (tilde). Click to change."
    );

    // ---- modifiers only, saved when one is released ----
    bind(&ui, "Hold to talk").mock_single_click(PointerEventButton::Left);
    pump(&main);
    down(&ui, Key::Control);
    down(&ui, Key::Shift);
    up(&ui, Key::Shift);
    up(&ui, Key::Control);
    pump(&main);
    assert_eq!(engine.stored_hotkeys().hold_to_talk, "Ctrl+Shift");
    assert!(!engine.suspended());

    // ---- refusals: a duplicate, in the engine's words; the working
    // shortcut stays and the hotkeys come back ----
    bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
    pump(&main);
    down(&ui, Key::Control);
    down(&ui, Key::Alt);
    press(&ui, "f");
    up(&ui, Key::Alt);
    up(&ui, Key::Control);
    pump(&main);
    assert_eq!(
        row_line(&ui, "Discard recording"),
        "Ctrl+Alt+F is already assigned to OpenDashboard. Choose a different hotkey."
    );
    assert_eq!(engine.stored_hotkeys().discard_dictation, "Ctrl+Alt+X");
    assert!(!engine.suspended());
    // A key Windows refuses: rolled back, today's words.
    engine.refuse("Ctrl+Alt+J");
    bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(
        row_line(&ui, "Discard recording"),
        "Cancel the current recording without transcribing",
        "a new recording clears the row's error"
    );
    down(&ui, Key::Control);
    down(&ui, Key::Alt);
    press(&ui, "j");
    up(&ui, Key::Alt);
    up(&ui, Key::Control);
    pump(&main);
    assert_eq!(
        row_line(&ui, "Discard recording"),
        "Could not register the hotkey. Another app may be using it; choose a different shortcut."
    );
    assert_eq!(engine.stored_hotkeys().discard_dictation, "Ctrl+Alt+X");
    assert_eq!(
        bind_name(&ui, "Discard recording"),
        "Discard recording: Ctrl + Alt + X. Click to change."
    );
    assert!(!engine.suspended());

    // ---- the focus leaving: a dialog opening over the page ----
    bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    main.ask(
        &Dialog {
            title: "About this".into(),
            confirm: "Close".into(),
            ..Dialog::default()
        },
        |_| {},
    );
    pump(&main);
    assert!(
        !recording(&ui, "Discard recording"),
        "the dialog took the focus"
    );
    assert!(!engine.suspended(), "a dialog opening");
    press(&ui, Key::Escape);
    pump(&main);

    // ---- the focus leaving: another control clicked (Refresh) ----
    bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    let reads = engine.calls().iter().filter(|c| *c == "status").count();
    button(&ui, "Refresh").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(!recording(&ui, "Discard recording"));
    assert!(!engine.suspended(), "another control clicked");
    assert!(
        engine.calls().iter().filter(|c| *c == "status").count() > reads,
        "Refresh read the status"
    );

    // ---- a press on blank space or plain text ends a recording ----
    let click_at = |at: slint::LogicalPosition| {
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: at,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
        slint::platform::update_timers_and_animations();
    };
    let row = with_role(&ui, "Discard recording", AccessibleRole::Groupbox).unwrap();
    let card = ElementHandle::find_by_element_type_name(&ui, "Card")
        .next()
        .expect("the card");
    let inside = |e: &ElementHandle| {
        let p = e.absolute_position();
        slint::LogicalPosition::new(p.x + 4.0, p.y + 4.0)
    };
    for (what, at) in [
        ("a row's blank space", inside(&row)),
        ("the card's blank space", inside(&card)),
    ] {
        bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
        pump(&main);
        assert!(engine.suspended(), "recording before {what}");
        click_at(at);
        pump(&main);
        assert!(!recording(&ui, "Discard recording"), "{what} ends it");
        assert!(!engine.suspended(), "{what} brings the hotkeys back");
    }

    // ---- a screen reader's press: the button takes the focus, so the keys
    // reach it ----
    bind(&ui, "Discard recording").invoke_accessible_default_action();
    pump(&main);
    assert!(recording(&ui, "Discard recording"));
    down(&ui, Key::Control);
    down(&ui, Key::Alt);
    press(&ui, "y");
    up(&ui, Key::Alt);
    up(&ui, Key::Control);
    pump(&main);
    assert_eq!(engine.stored_hotkeys().discard_dictation, "Ctrl+Alt+Y");
    assert!(!engine.suspended());

    // ---- the window going to the back ----
    bind(&ui, "Discard recording").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    pump(&main);
    assert!(!recording(&ui, "Discard recording"));
    assert!(!engine.suspended(), "the window going to the back");
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    pump(&main);
    assert!(
        !recording(&ui, "Discard recording"),
        "coming back does not record again"
    );

    // ---- Reset to defaults by keyboard: Enter on it ----
    button(&ui, "Reset to defaults").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.calls().contains(&"reset".to_string()));
    assert_eq!(engine.stored_hotkeys().hold_to_talk, "Ctrl+Win");
    assert_eq!(engine.stored_hotkeys().toggle_dictation, "Backquote");
    // The focus is on Reset: Enter resets again.
    let resets = |e: &FixtureHotkeys| e.calls().iter().filter(|c| *c == "reset").count();
    let before = resets(&engine);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(resets(&engine), before + 1, "Enter on Reset");

    // ---- a status that cannot be read: the error line and its Refresh ----
    engine.fail_next("The hotkeys could not be read.");
    button(&ui, "Refresh").mock_single_click(PointerEventButton::Left);
    pump(&main);
    let error = ElementHandle::find_by_accessible_label(&ui, "The hotkeys could not be read.")
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text));
    assert!(error, "the error line");
    let refreshes = with_role(&ui, "Refresh", AccessibleRole::Button)
        .into_iter()
        .count();
    assert!(refreshes >= 1);
    ElementHandle::find_by_accessible_label(&ui, "Refresh")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .last()
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(
        !ElementHandle::find_by_accessible_label(&ui, "The hotkeys could not be read.")
            .any(|e| e.accessible_role() == Some(AccessibleRole::Text)),
        "the error line's Refresh read it again"
    );

    // ---- another page while recording ----
    bind(&ui, "Open Scribe").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    main.navigate(Page::General);
    until(&main, "another page brings the hotkeys back", || {
        !engine.suspended()
    });
    assert!(main.hotkeys().is_none(), "the page's state goes with it");

    // ---- the window closing while recording ----
    main.navigate(Page::Hotkeys);
    pump(&main);
    bind(&ui, "Open Scribe").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(engine.suspended());
    main.close();
    until(&main, "the window closing brings the hotkeys back", || {
        !engine.suspended()
    });
    assert!(!main.is_open());
}
