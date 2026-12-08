//! The main window's frame on Slint's headless platform: the sidebar's
//! entries, the settings search, the dialogs and closing to the tray, driven
//! through the accessibility tree and key events. One test, so the testing
//! backend is set up on one thread only. The same on a real window with
//! real input is `scripts/frame.ps1`, on a Windows runner.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::settings::AppSettings;
use scribe_native::{
    host::WindowPort,
    nav::Page,
    state::ShellState,
    window::{Dialog, MainWindow},
};
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

fn find(ui: &Ui, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).next()
}

fn says(ui: &Ui, label: &str) -> bool {
    find(ui, label).is_some()
}

/// A key down and up, then what the key queued.
fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn type_text(ui: &Ui, text: &str) {
    for letter in text.chars() {
        press(ui, letter.to_string());
    }
}

fn ctrl_k(ui: &Ui) {
    ctrl_with(ui, "k");
}

/// Ctrl and a key, as `text` arrives with Ctrl held (on Windows the
/// control character: U+000B for K).
fn ctrl_with(ui: &Ui, text: &str) {
    let control: slint::SharedString = Key::Control.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(ui, text.to_string());
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    slint::platform::update_timers_and_animations();
}

/// Lets timers that are due run (the close destroys the window from one).
fn settle() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

fn search_value(ui: &Ui) -> String {
    find(ui, "Search settings")
        .and_then(|field| field.accessible_value())
        .unwrap_or_default()
        .to_string()
}

fn combine() -> Dialog {
    Dialog {
        title: "Combine 2 dictations?".into(),
        message: "Their text is joined.".into(),
        confirm: "Combine".into(),
        cancel: "Cancel".into(),
        danger: false,
    }
}

#[test]
fn the_frame_works_by_keyboard_and_by_the_accessibility_tree() {
    i_slint_backend_testing::init_no_event_loop();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state, None);
    let quits = Rc::new(RefCell::new(0));
    let counted = quits.clone();
    main.on_quit(move || *counted.borrow_mut() += 1);
    let port = main.port();
    assert_eq!(port.logical_size(), None, "not open yet");
    main.open_without_focus().unwrap();
    let ui = main.window().expect("the window is open");
    slint::platform::update_timers_and_animations();
    let (width, height) = port.logical_size().expect("an open window has a size");
    assert_eq!((width, height), (1120, 760));
    assert!(ui.get_dev());

    // ---- the title bar ----
    for button in ["Minimize", "Maximize", "Close"] {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, button)
                .any(|e| e.accessible_role() == Some(AccessibleRole::Button)),
            "the title bar has no {button} button"
        );
    }

    // ---- the sidebar: 14 pages, Developer only with developer settings ----
    let entry = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
    };
    for page in Page::ALL {
        assert_eq!(
            entry(page.label()).is_some(),
            page != Page::Developer,
            "{}",
            page.label()
        );
    }
    assert_eq!(ui.get_page_title(), "Home");
    assert_eq!(entry("Home").unwrap().accessible_checked(), Some(true));
    // Every entry opens its page, by the accessibility tree's default action.
    for page in Page::ALL.into_iter().filter(|p| *p != Page::Developer) {
        entry(page.label())
            .unwrap_or_else(|| panic!("no entry for {}", page.label()))
            .invoke_accessible_default_action();
        assert_eq!(ui.get_page_title(), page.label());
        assert_eq!(main.page(), page);
        assert_eq!(
            entry(page.label()).unwrap().accessible_checked(),
            Some(true)
        );
    }
    let mut settings = AppSettings {
        developer_settings_enabled: true,
        ..AppSettings::default()
    };
    main.apply_settings(&settings);
    assert!(entry("Developer").is_some());
    main.navigate(Page::Developer);
    assert_eq!(ui.get_page_title(), "Developer");
    // Developer turned off while its page is open: back to Home.
    settings.developer_settings_enabled = false;
    main.apply_settings(&settings);
    assert!(entry("Developer").is_none());
    assert_eq!(ui.get_page_title(), "Home");

    // ---- the keyboard: Tab walks the title bar's three buttons, the
    // search, then the entries in order; Enter and Space open them ----
    for _ in 0..4 {
        press(&ui, Key::Tab);
    }
    type_text(&ui, "q");
    assert_eq!(search_value(&ui), "q", "the fourth Tab reaches the search");
    press(&ui, Key::Backspace);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_page_title(),
        "History",
        "Tab twice from the search, Enter"
    );
    press(&ui, Key::Tab);
    press(&ui, " ");
    assert_eq!(ui.get_page_title(), "Transcribe a file", "Tab, Space");

    // ---- the settings search: Ctrl+K, typing, Enter ----
    ctrl_k(&ui);
    type_text(&ui, "tray");
    assert_eq!(search_value(&ui), "tray", "Ctrl+K reaches the search");
    let hits = ui.get_hits();
    assert_eq!(
        slint::Model::row_data(&hits, 0).unwrap().label,
        "Minimize to tray"
    );
    assert!(
        says(&ui, "Minimize to tray, General"),
        "the result is in the tree"
    );
    press(&ui, Key::Return);
    assert_eq!(ui.get_page_title(), "General");
    assert_eq!(ui.get_landed_on(), "Minimize to tray");
    assert_eq!(search_value(&ui), "", "the query went");
    // Down picks the next result. (Ctrl+K as Windows sends it.)
    ctrl_with(&ui, "\u{b}");
    type_text(&ui, "retention");
    press(&ui, Key::DownArrow);
    press(&ui, Key::Return);
    assert_eq!(ui.get_page_title(), "Your data");
    assert_eq!(ui.get_landed_on(), "Keep notes for");
    // Escape empties the field and leaves it: typing goes nowhere.
    ctrl_k(&ui);
    type_text(&ui, "x");
    press(&ui, Key::Escape);
    assert_eq!(search_value(&ui), "");
    type_text(&ui, "y");
    assert_eq!(search_value(&ui), "", "Escape left the field");
    // A query that finds nothing says so.
    ctrl_k(&ui);
    type_text(&ui, "zebra");
    assert!(says(&ui, "Settings found"));
    assert_eq!(slint::Model::row_count(&ui.get_hits()), 0);
    press(&ui, Key::Escape);

    // ---- a dialog: the confirm button has the focus, Tab stays inside,
    // Escape cancels ----
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ask = |dialog: Dialog| {
        let heard = answers.clone();
        main.ask(&dialog, move |yes| heard.borrow_mut().push(yes));
        slint::platform::update_timers_and_animations();
    };
    ask(combine());
    assert!(says(&ui, "Combine 2 dictations?"));
    press(&ui, Key::Return);
    assert_eq!(
        *answers.borrow(),
        [true],
        "Enter on the focused confirm button"
    );
    assert!(!says(&ui, "Combine 2 dictations?"));
    // Five Tabs from confirm land on Cancel if the focus never left.
    ask(combine());
    for _ in 0..5 {
        press(&ui, Key::Tab);
    }
    // Ctrl+K cannot reach the search behind it.
    ctrl_k(&ui);
    type_text(&ui, "z");
    assert_eq!(search_value(&ui), "");
    press(&ui, Key::Return);
    assert_eq!(*answers.borrow(), [true, false], "Enter on Cancel");
    ask(combine());
    press(&ui, Key::Escape);
    assert_eq!(*answers.borrow(), [true, false, false], "Escape cancels");
    // A danger dialog: its red confirm button takes the focus too.
    ask(Dialog {
        title: "Delete all history?".into(),
        message: "It cannot be undone.".into(),
        confirm: "Delete".into(),
        cancel: "Cancel".into(),
        danger: true,
    });
    press(&ui, Key::Return);
    assert_eq!(*answers.borrow(), [true, false, false, true]);
    // An information dialog: Close only, and Escape closes it.
    ask(Dialog {
        title: "About this".into(),
        confirm: "Close".into(),
        ..Dialog::default()
    });
    assert!(!says(&ui, "Cancel"));
    press(&ui, Key::Escape);
    assert_eq!(answers.borrow().len(), 5);
    // Once it is gone, Ctrl+K reaches the search again.
    ctrl_k(&ui);
    type_text(&ui, "w");
    assert_eq!(search_value(&ui), "w");
    press(&ui, Key::Escape);

    // ---- closing: to the tray, and the window is destroyed ----
    ask(combine());
    ui.window()
        .dispatch_event_with_result(WindowEvent::CloseRequested)
        .unwrap();
    settle();
    assert!(!main.is_open(), "the window is destroyed on close");
    assert!(
        !*answers.borrow().last().unwrap(),
        "an open dialog is cancelled"
    );
    assert_eq!(port.logical_size(), None);
    assert_eq!(*quits.borrow(), 0, "closing to the tray does not quit");
    drop(ui);
    // Opened again: on the page it showed.
    main.open(None).unwrap();
    let ui = main.window().unwrap();
    assert_eq!(ui.get_page_title(), "Your data");
    // With "Minimize to tray" off, closing quits.
    main.apply_settings(&AppSettings {
        minimize_to_tray: false,
        ..AppSettings::default()
    });
    ui.window()
        .dispatch_event_with_result(WindowEvent::CloseRequested)
        .unwrap();
    settle();
    assert_eq!(*quits.borrow(), 1);
    assert!(
        main.is_open(),
        "quitting leaves the window to the shell's exit"
    );
}
