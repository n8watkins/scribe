//! The Dictation page in the main window on Slint's headless platform, on
//! the fixture engine: every control worked by mouse and by keyboard (Tab
//! from one to the next in today's order, the arrow keys and Space) reaches
//! the engine with today's settings patch, the Insert method row comes and
//! goes with "After dictation", the pill's note follows its switch, a
//! refused save puts the control back and shows the error line with
//! Refresh, the engine's settings events move the controls, and the page's
//! state goes when the page closes. The same with real keys and mouse on a
//! real window is `scripts/dictation_page.ps1`, on a Windows runner. One
//! test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{
    events::CoreEvent,
    settings::{AppSettings, OutputMode, PasteMethod, PillDisplayMode},
};
use scribe_native::{
    nav::{self, Page},
    pages::dictation_page::fixtures::FixtureDictation,
    state::ShellState,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.dictation_page() {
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

fn el(ui: &Ui, label: &str, role: AccessibleRole) -> ElementHandle {
    with_role(ui, label, role).unwrap_or_else(|| panic!("{label} ({role:?})"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// Shift+Tab as Windows sends it: Tab with Shift held, never `Key::Backtab`
/// (native/README.md, lesson 16).
fn shift_tab(ui: &Ui) {
    let shift: slint::SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    slint::platform::update_timers_and_animations();
}

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
}

/// The option of a segmented control said as chosen: the selected tab, as
/// UI Automation reads it (SelectionItem), and checked.
fn chosen(ui: &Ui, label: &str) -> bool {
    let tab = el(ui, label, AccessibleRole::Tab);
    let selected = tab.accessible_item_selected() == Some(true);
    assert_eq!(
        selected,
        tab.accessible_checked() == Some(true),
        "{label}: selected and checked agree"
    );
    selected
}

fn value(ui: &Ui, label: &str) -> String {
    el(ui, label, AccessibleRole::Combobox)
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

/// Clicks `option` in the open list of the drop-down `label`. The testing
/// backend gives a pop-up's elements their place in the pop-up, not in the
/// window (as UI Automation does on Windows, `scripts/history.ps1`), so the
/// click goes where the list is drawn: under the drop-down.
fn pick(ui: &Ui, label: &str, option: &str) {
    let combo = el(ui, label, AccessibleRole::Combobox);
    let item = el(ui, option, AccessibleRole::ListItem);
    let (c, i, s) = (
        combo.absolute_position(),
        item.absolute_position(),
        item.size(),
    );
    let position = slint::LogicalPosition::new(
        c.x + i.x + s.width / 2.0,
        c.y + combo.size().height + 1.0 + i.y + s.height / 2.0,
    );
    let window = ui.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}

fn last_call(engine: &FixtureDictation) -> String {
    engine.calls().last().cloned().unwrap_or_default()
}

/// The note under "Pill style", from the page's data, and checked to be
/// said to a screen reader as a text when shown (the kit's `SpokenLabel`).
fn pill_note(ui: &Ui) -> String {
    let note = ui
        .global::<scribe_native::ui::DictationPageData>()
        .get_pill_note()
        .to_string();
    if !note.is_empty() {
        assert!(says(ui, &note), "the note is said as a text: {note}");
    }
    note
}

#[test]
fn the_dictation_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let engine = Arc::new(FixtureDictation::new(None));
    main.use_dictation_page(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.dictation_page().is_none(),
        "no page state before it opens"
    );
    // The tray's "Settings" item and the `settings` route open this page.
    main.navigate(nav::route_to_page("settings").expect("the settings route"));
    pump(&main);
    assert!(main.dictation_page().is_some());
    assert_eq!(ui.get_page_title(), "Dictation");
    assert!(engine.calls().contains(&"settings".to_string()));

    // ---- the two cards and today's words ----
    for card in ["After you dictate", "Floating pill"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    let row = |label: &str| el(&ui, label, AccessibleRole::Groupbox);
    assert_eq!(
        row("After dictation").accessible_description().as_deref(),
        Some("Your words go straight into the app you're typing in.")
    );
    assert_eq!(
        row("Insert method").accessible_description().as_deref(),
        Some(
            "Scribe pastes the text, then puts back whatever was on your clipboard. Dictations stay out of Windows clipboard history."
        )
    );
    assert_eq!(
        row("Show floating pill")
            .accessible_description()
            .as_deref(),
        Some("A small bar on top of other windows while Scribe listens.")
    );
    assert_eq!(
        row("Pill style").accessible_description().as_deref(),
        Some("What the pill shows while you dictate.")
    );
    assert!(chosen(&ui, "Insert at cursor"));
    assert_eq!(value(&ui, "Insert method"), "Paste, keeps your clipboard");
    assert_eq!(
        el(&ui, "Show floating pill", AccessibleRole::Switch).accessible_checked(),
        Some(true)
    );
    assert_eq!(value(&ui, "Pill style"), "Waveform and text");
    assert_eq!(pill_note(&ui), "");

    // ---- by mouse ----
    // Copy only: the Insert method row goes, the words name the hotkey.
    click(&el(&ui, "Copy only", AccessibleRole::Tab));
    pump(&main);
    assert_eq!(last_call(&engine), "set outputMode=copy_clipboard");
    assert!(chosen(&ui, "Copy only"));
    assert!(with_role(&ui, "Insert method", AccessibleRole::Combobox).is_none());
    assert_eq!(
        row("After dictation").accessible_description().as_deref(),
        Some(
            "Your words go on the clipboard for you to paste. Ctrl + Alt + V also pastes the last one."
        )
    );
    click(&el(&ui, "Save only", AccessibleRole::Tab));
    pump(&main);
    assert_eq!(last_call(&engine), "set outputMode=save_only");
    assert_eq!(
        row("After dictation").accessible_description().as_deref(),
        Some("Your words are saved in History only. Paste the last one with Ctrl + Alt + V.")
    );
    click(&el(&ui, "Insert at cursor", AccessibleRole::Tab));
    pump(&main);
    assert_eq!(last_call(&engine), "set outputMode=auto_paste");
    // The method's list, opened and picked from with the mouse.
    click(&el(&ui, "Insert method", AccessibleRole::Combobox));
    pump(&main);
    assert_eq!(
        el(&ui, "Insert method", AccessibleRole::Combobox).accessible_expanded(),
        Some(true),
        "the list opened"
    );
    pick(&ui, "Insert method", "Type it out");
    pump(&main);
    assert_eq!(last_call(&engine), "set pasteMethod=direct_insert");
    assert_eq!(value(&ui, "Insert method"), "Type it out");
    assert!(
        row("Insert method")
            .accessible_description()
            .unwrap()
            .starts_with("Scribe types the text out key by key.")
    );
    // The pill's switch: off, and its style says why it does nothing.
    click(&el(&ui, "Show floating pill", AccessibleRole::Switch));
    pump(&main);
    assert_eq!(last_call(&engine), "set showFloatingPill=false");
    assert_eq!(pill_note(&ui), "Not shown while Show floating pill is off.");
    assert_eq!(
        el(&ui, "Pill style", AccessibleRole::Combobox).accessible_enabled(),
        Some(true),
        "today's style stays usable with the pill off"
    );
    click(&el(&ui, "Pill style", AccessibleRole::Combobox));
    pump(&main);
    pick(&ui, "Pill style", "Dot");
    pump(&main);
    assert_eq!(last_call(&engine), "set pillDisplayMode=dot");
    assert_eq!(value(&ui, "Pill style"), "Dot");
    let stored = engine.stored();
    assert_eq!(stored.output_mode, OutputMode::AutoPaste);
    assert_eq!(stored.paste_method, PasteMethod::DirectInsert);
    assert!(!stored.show_pill);
    assert_eq!(stored.pill_style, PillDisplayMode::Dot);

    // ---- by keyboard: Tab from control to control in today's order ----
    // The segmented control's chosen option takes the focus on a click.
    click(&el(&ui, "Insert at cursor", AccessibleRole::Tab));
    pump(&main);
    // Right: Copy only, and the focus goes with it, so Tab leaves the
    // control for the pill's switch (the Insert method row is gone) instead
    // of stopping on Copy only; Space there works the switch.
    press(&ui, Key::RightArrow);
    pump(&main);
    assert_eq!(last_call(&engine), "set outputMode=copy_clipboard");
    assert!(chosen(&ui, "Copy only"));
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(
        last_call(&engine),
        "set showFloatingPill=true",
        "Tab after Right left the control"
    );
    press(&ui, " ");
    pump(&main);
    assert_eq!(last_call(&engine), "set showFloatingPill=false");
    // Shift+Tab comes back to the chosen option; Left: Insert at cursor.
    shift_tab(&ui);
    press(&ui, Key::LeftArrow);
    pump(&main);
    assert_eq!(last_call(&engine), "set outputMode=auto_paste");
    assert!(chosen(&ui, "Insert at cursor"));
    // The focus went with Left too: Shift+Tab leaves the control backward
    // (it used to stop on Insert at cursor, with Tab then going on to
    // Insert method), and Tab comes back to it, where Right works.
    shift_tab(&ui);
    press(&ui, Key::Tab);
    press(&ui, Key::RightArrow);
    pump(&main);
    assert_eq!(
        last_call(&engine),
        "set outputMode=copy_clipboard",
        "Shift+Tab after Left left the control"
    );
    press(&ui, Key::LeftArrow);
    pump(&main);
    assert!(chosen(&ui, "Insert at cursor"));
    // Tab: Insert method; Up chooses the option above.
    press(&ui, Key::Tab);
    press(&ui, Key::UpArrow);
    pump(&main);
    assert_eq!(
        value(&ui, "Insert method"),
        "Paste, leaves it on the clipboard"
    );
    assert_eq!(
        last_call(&engine),
        "set outputMode=copy_and_paste pasteMethod=clipboard_paste"
    );
    // Tab: the pill's switch; Space turns it on.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(last_call(&engine), "set showFloatingPill=true");
    assert_eq!(pill_note(&ui), "");
    // Tab: Pill style; Down, Down.
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    pump(&main);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(value(&ui, "Pill style"), "Waveform and text");
    assert_eq!(
        last_call(&engine),
        "set pillDisplayMode=visualizer_with_text"
    );

    // ---- a refused save: the control goes back, the error line says why ----
    engine.fail_next("The settings could not be saved.");
    click(&el(&ui, "Save only", AccessibleRole::Tab));
    pump(&main);
    assert!(
        chosen(&ui, "Insert at cursor"),
        "the refused choice is back"
    );
    assert!(says(&ui, "The settings could not be saved."));
    let reads = |e: &FixtureDictation| e.calls().iter().filter(|c| *c == "settings").count();
    let before = reads(&engine);
    el(&ui, "Refresh", AccessibleRole::Button).invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        reads(&engine),
        before + 1,
        "Refresh reads the settings again"
    );
    assert!(
        says(&ui, "The settings could not be saved."),
        "Refresh keeps the line"
    );
    // The next save clears it.
    click(&el(&ui, "Show floating pill", AccessibleRole::Switch));
    pump(&main);
    assert!(!says(&ui, "The settings could not be saved."));

    // ---- the engine's settings events move the controls ----
    let mut settings = AppSettings {
        output_mode: OutputMode::CopyClipboard,
        show_floating_pill: true,
        pill_display_mode: PillDisplayMode::Visualizer,
        ..AppSettings::default()
    };
    settings.hotkeys.paste_last_transcript = "Ctrl+Shift+F7".into();
    // Through the shell's state, as the engine's host sends them: the
    // window hands them to the open page (`dictation_page_events`).
    state.apply(&CoreEvent::SettingsChanged(settings));
    pump(&main);
    assert!(chosen(&ui, "Copy only"));
    assert_eq!(value(&ui, "Pill style"), "Waveform");
    assert_eq!(
        row("After dictation").accessible_description().as_deref(),
        Some(
            "Your words go on the clipboard for you to paste. Ctrl + Shift + F7 also pastes the last one."
        )
    );

    // ---- the page's state goes with the page ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.dictation_page().is_none());
    assert!(with_role(&ui, "Show floating pill", AccessibleRole::Switch).is_none());
    main.navigate(Page::Dictation);
    pump(&main);
    assert!(main.dictation_page().is_some());
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.dictation_page().is_none());
}
