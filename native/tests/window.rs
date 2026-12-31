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
use scribe_core::events::CoreEvent;
use scribe_core::settings::AppSettings;
use scribe_native::{
    host::WindowPort,
    nav::{Page, unfinished},
    state::ShellState,
    update_view::{
        UpdateScreens,
        fixtures::{self, FixtureEngine},
    },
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
        start_on_cancel: false,
        option: String::new(),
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

    // ---- the sidebar: 16 pages, Developer only with developer settings,
    // an unfinished one never (`tests/unfinished_pages.rs`) ----
    let entry = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
    };
    for page in Page::ALL {
        assert_eq!(
            entry(page.label()).is_some(),
            page != Page::Developer && !unfinished(page),
            "{}",
            page.label()
        );
    }
    assert_eq!(ui.get_page_title(), "Home");
    assert_eq!(entry("Home").unwrap().accessible_checked(), Some(true));
    // Every entry opens its page, by the accessibility tree's default action.
    for page in Page::ALL
        .into_iter()
        .filter(|p| *p != Page::Developer && !unfinished(*p))
    {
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
    assert_eq!(ui.get_page_title(), "Stats", "Tab, Space");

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
    assert_eq!(ui.get_landed_on(), "Keep for");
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
    // A danger dialog opens on Cancel: the Enter that opened it, pressed
    // again, deletes nothing. Tab reaches its red confirm button.
    let delete = || Dialog {
        title: "Delete all history?".into(),
        message: "It cannot be undone.".into(),
        confirm: "Delete".into(),
        cancel: "Cancel".into(),
        danger: true,
        start_on_cancel: false,
        option: String::new(),
    };
    ask(delete());
    press(&ui, Key::Return);
    assert_eq!(answers.borrow_mut().pop(), Some(false), "Enter cancels");
    ask(delete());
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(*answers.borrow(), [true, false, false, true]);
    // With a choice in it, it opens on Cancel too, the choice not ticked;
    // Tab goes from the confirm button to it and stays inside.
    let choice = || {
        ElementHandle::find_by_accessible_label(&ui, "Also delete usage stats")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
    };
    let with_choice = || Dialog {
        option: "Also delete usage stats".into(),
        ..delete()
    };
    ask(delete());
    assert!(choice().is_none(), "no choice unless the page has one");
    press(&ui, Key::Escape);
    assert_eq!(answers.borrow_mut().pop(), Some(false));
    ask(with_choice());
    assert_eq!(choice().unwrap().accessible_checked(), Some(false));
    press(&ui, Key::Return);
    assert_eq!(answers.borrow_mut().pop(), Some(false), "Enter cancels");
    ask(with_choice());
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, " ");
    assert_eq!(choice().unwrap().accessible_checked(), Some(true));
    // Round to Cancel and the confirm button, and back to the choice.
    press(&ui, Key::Tab);
    press(&ui, Key::Backtab);
    press(&ui, " ");
    assert_eq!(choice().unwrap().accessible_checked(), Some(false));
    press(&ui, " ");
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    assert_eq!(answers.borrow_mut().pop(), Some(true));
    assert!(ui.get_dialog_option(), "the choice is there for the answer");
    // The next one starts without it.
    ask(with_choice());
    assert_eq!(choice().unwrap().accessible_checked(), Some(false));
    press(&ui, Key::Escape);
    assert_eq!(answers.borrow_mut().pop(), Some(false));
    assert_eq!(answers.borrow().len(), 4);
    // So does a question that asks for it, without the red button.
    let careful = || Dialog {
        start_on_cancel: true,
        ..combine()
    };
    ask(careful());
    press(&ui, Key::Return);
    assert_eq!(answers.borrow_mut().pop(), Some(false), "Enter cancels");
    ask(careful());
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(answers.borrow_mut().pop(), Some(true), "Tab, then Enter");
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

    // ---- a closed dialog gives the focus back to the control that opened
    // it (Stage 6): Enter on the Home entry, a dialog, Escape; then Tab and
    // Enter open History, the entry after Home. Were the focus left on the
    // window, that Tab would reach the title bar's Minimize instead ----
    for _ in 0..5 {
        press(&ui, Key::Tab);
    }
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_page_title(),
        "Home",
        "five Tabs reach the Home entry"
    );
    ask(Dialog {
        title: "About this".into(),
        confirm: "Close".into(),
        ..Dialog::default()
    });
    press(&ui, Key::Escape);
    assert_eq!(answers.borrow().len(), 6);
    slint::platform::update_timers_and_animations();
    assert!(
        ui.global::<scribe_native::ui::FocusReturn>()
            .get_returned_ring(),
        "Enter opened it: the focus comes back with the ring"
    );
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_page_title(),
        "History",
        "the focus went back to the Home entry, so Tab reached History"
    );
    // Closed with its button the same: Enter on History, a dialog, Enter on
    // its Close, then Tab and Enter open Stats.
    press(&ui, Key::Return);
    ask(Dialog {
        title: "About this".into(),
        confirm: "Close".into(),
        ..Dialog::default()
    });
    press(&ui, Key::Return);
    assert_eq!(answers.borrow().len(), 7);
    slint::platform::update_timers_and_animations();
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_page_title(), "Stats");
    press(&ui, Key::Escape);
    let back = ui.global::<scribe_native::ui::FocusReturn>();
    // An information dialog's button says "Got it", not "Close": the title
    // bar has a Close button.
    let info = || Dialog {
        title: "About this".into(),
        confirm: "Got it".into(),
        ..Dialog::default()
    };
    let replace = || Dialog {
        title: "Replace it?".into(),
        confirm: "Replace".into(),
        cancel: "Cancel".into(),
        ..Dialog::default()
    };
    let close_by_escape = || {
        press(&ui, Key::Escape);
        slint::platform::update_timers_and_animations();
    };
    let click = |label: &str| {
        settle();
        // A sidebar entry first, so a page's own words never match.
        entry(label)
            .or_else(|| find(&ui, label))
            .unwrap_or_else(|| panic!("no {label}"))
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    };
    // A click on the scrim, in the window's bottom left corner.
    let click_scrim = || {
        let corner = slint::LogicalPosition::new(4.0, 740.0);
        let left = slint::platform::PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: corner });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: corner,
            button: left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: corner,
            button: left,
        });
        slint::platform::update_timers_and_animations();
    };
    // The ring follows how the dialog closed, not how it opened: a click
    // on its button gives none, Escape gives it (Chromium's
    // `:focus-visible` after a programmatic focus).
    click("Dictation");
    assert_eq!(ui.get_page_title(), "Dictation");
    let dictation = back.get_focused();
    assert!(dictation >= 0, "a click focuses the entry");
    ask(info());
    assert!(says(&ui, "About this"), "the dialog is shown");
    assert_ne!(back.get_focused(), dictation, "the dialog took the focus");
    click("Got it");
    assert!(!says(&ui, "About this"), "its button closed it");
    assert_eq!(back.get_given(), dictation, "back on the clicked entry");
    assert!(!back.get_returned_ring(), "closed with a click: no ring");
    ask(info());
    assert!(says(&ui, "About this"));
    close_by_escape();
    assert_eq!(back.get_given(), dictation, "opened after a click");
    assert!(back.get_returned_ring(), "closed with Escape: the ring");
    // A screen reader's default action focuses the entry first, as Enter
    // would, so it is the opener.
    find(&ui, "Your data")
        .expect("the Your data entry")
        .invoke_accessible_default_action();
    assert_eq!(ui.get_page_title(), "Your data");
    let your_data = back.get_focused();
    assert!(
        your_data >= 0 && your_data != dictation,
        "the action focused the entry"
    );
    // Opened with a key, closed with a click on the scrim, then on Cancel:
    // no ring either time.
    ask(replace());
    assert!(says(&ui, "Replace it?"));
    click_scrim();
    assert!(!says(&ui, "Replace it?"), "the scrim closed it");
    assert_eq!(
        back.get_given(),
        your_data,
        "back on the entry the reader pressed"
    );
    assert!(!back.get_returned_ring(), "a click on the scrim: no ring");
    press(&ui, Key::Return);
    ask(replace());
    assert!(says(&ui, "Replace it?"));
    click("Cancel");
    assert!(!says(&ui, "Replace it?"), "Cancel closed it");
    assert_eq!(back.get_given(), your_data, "opened with Enter");
    assert!(
        !back.get_returned_ring(),
        "closed with a click on Cancel: no ring"
    );
    // A dialog replaced while open (another kind, so its buttons are built
    // again) keeps the first opener, not the first dialog's button.
    ask(info());
    assert!(says(&ui, "About this"));
    let got_it = back.get_focused();
    assert!(
        got_it >= 0 && got_it != your_data,
        "the first dialog's button has the focus"
    );
    ask(replace());
    assert!(says(&ui, "Replace it?"));
    assert_ne!(
        back.get_focused(),
        got_it,
        "the second dialog's button has it"
    );
    close_by_escape();
    assert_eq!(
        back.get_given(),
        your_data,
        "a replaced dialog keeps its opener"
    );
    // One asked right after another closed takes the entry the first gave
    // the focus back to.
    ask(info());
    assert!(says(&ui, "About this"));
    close_by_escape();
    assert_eq!(back.get_given(), your_data, "a dialog right after another");
    // The window inactive as the dialog opens (a file picker in front: Your
    // data's "Choose backup"): the entry lost the focus to the window's
    // deactivation, so it is still the opener.
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    ask(info());
    assert!(says(&ui, "About this"));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    close_by_escape();
    assert_eq!(
        back.get_given(),
        your_data,
        "opened while the window was inactive"
    );
    // The two levels: a frame dialog asked from inside a page's overlay
    // keeps the overlay's opener. The level calls are made here by hand, as
    // the overlays' `init` and the page's close make them (those are proved
    // with the real overlays in tests/words.rs, history.rs and
    // your_data.rs): the overlay opens with the focus on Your data, the
    // focus moves inside it (here: Tab to the next entry), a dialog opens
    // and closes, then the overlay closes.
    back.invoke_remember(back.get_overlay());
    press(&ui, Key::Tab);
    let inside = back.get_focused();
    assert!(inside >= 0 && inside != your_data);
    ask(info());
    close_by_escape();
    assert_eq!(
        back.get_focused(),
        inside,
        "the dialog gives the focus back inside"
    );
    back.invoke_give_back(back.get_overlay());
    slint::platform::update_timers_and_animations();
    assert_eq!(
        back.get_focused(),
        your_data,
        "the overlay gives back its own opener"
    );
    // And it is the real focus: Tab and Enter open the entry after it.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_page_title(), "Appearance");
    // With no control focused, the one activated last is the opener: a
    // click on Dictation, then Ctrl+K moves the focus to the search from
    // code (the field is no `Pressable`).
    click("Dictation");
    let dictation = back.get_focused();
    assert!(dictation >= 0);
    ctrl_k(&ui);
    assert_eq!(back.get_focused(), -1, "the search has the focus");
    ask(info());
    assert!(says(&ui, "About this"));
    close_by_escape();
    assert_eq!(back.get_given(), dictation, "the entry activated last");
    // A click into the search ends the entry's turn: the dialog has no
    // opener and the focus stays on the window.
    click("Dictation");
    click("Search settings");
    assert_eq!(back.get_focused(), -1, "the search has the focus");
    ask(info());
    assert!(says(&ui, "About this"));
    close_by_escape();
    assert_eq!(back.get_target(), -1, "no opener after a click elsewhere");
    assert_eq!(back.get_given(), -1, "nothing took the focus back");
    // The opener gone as the dialog closes (the Developer entry, removed
    // with developer settings): it is aimed at, nothing takes the focus.
    settings.developer_settings_enabled = true;
    main.apply_settings(&settings);
    click("Developer");
    assert_eq!(ui.get_page_title(), "Developer");
    let developer = back.get_focused();
    assert!(developer >= 0);
    ask(info());
    assert!(says(&ui, "About this"));
    settings.developer_settings_enabled = false;
    main.apply_settings(&settings);
    assert!(entry("Developer").is_none());
    close_by_escape();
    assert_eq!(back.get_target(), developer, "aimed at the gone entry");
    assert_eq!(back.get_given(), -1, "a gone opener takes no focus");

    // ---- the update screens in the frame's slots ----
    let engine = Arc::new(FixtureEngine::new(None));
    let screens = UpdateScreens::new(engine.clone());
    main.attach_updates(screens.clone());
    slint::platform::update_timers_and_animations();
    assert!(!says(&ui, "What's new in 0.19") && !says(&ui, "Update v0.20.0"));
    let offer = |state: &str| {
        let snapshot = fixtures::engine_state(state).expect(state);
        engine.set_snapshot(snapshot.clone());
        screens.on_event(&CoreEvent::UpdateState(snapshot));
        slint::platform::update_timers_and_animations();
    };
    let button = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
    };
    // An update on offer: "Update v0.20.0" first among the top bar's
    // buttons, saying what it does; it opens General.
    offer("available");
    let update = button("Update v0.20.0").expect("the top bar's update button");
    let start = button("Start").expect("Start");
    assert_eq!(
        update.accessible_description().as_deref(),
        Some("Scribe v0.20.0 is available. Open General to install it")
    );
    assert!(update.absolute_position().x + update.size().width < start.absolute_position().x);
    assert_eq!(update.absolute_position().y, start.absolute_position().y);
    main.navigate(Page::Home);
    update.invoke_accessible_default_action();
    assert_eq!(ui.get_page_title(), "General");
    // The engine's calls run on threads of their own.
    let heard = |call: &str| {
        for _ in 0..200 {
            if engine.calls().iter().any(|c| c == call) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };
    // A "What's new" card pending: the line beside the page's name, at the
    // top of the row; its close button dismisses it for good.
    engine.set_whats_new(Some(fixtures::CURRENT.to_string()));
    screens.load();
    slint::platform::update_timers_and_animations();
    let line = find(&ui, "What's new in 0.19").expect("the What's new line");
    let heading = ElementHandle::find_by_accessible_label(&ui, "General")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Text))
        .expect("the page's name");
    assert_eq!(line.absolute_position().y, heading.absolute_position().y);
    let gap = line.absolute_position().x - (heading.absolute_position().x + heading.size().width);
    assert!(
        (gap - 28.0).abs() < 0.01,
        "the top bar's 12 px gap and the line's 16 px margin after the page's name: {gap}"
    );
    assert!(line.absolute_position().x + line.size().width < update.absolute_position().x);
    button("Dismiss what's new")
        .unwrap()
        .invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert!(!says(&ui, "What's new in 0.19"));
    assert!(heard("dismiss-whats-new 0.19.0"));
    assert_eq!(
        ui.get_page_title(),
        "General",
        "closing the line goes nowhere"
    );
    // "See what changed" opens About and dismisses the line too.
    engine.set_whats_new(Some(fixtures::CURRENT.to_string()));
    screens.load();
    slint::platform::update_timers_and_animations();
    button("See what changed")
        .unwrap()
        .invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(ui.get_page_title(), "About");
    assert!(!says(&ui, "What's new in 0.19"));
    assert_eq!(
        engine
            .calls()
            .iter()
            .filter(|c| c.starts_with("dismiss-whats-new"))
            .count(),
        2
    );

    // The full-window screen of an install nobody clicked: it takes the
    // keyboard from the page, keeps it, and Escape does nothing.
    ctrl_k(&ui);
    type_text(&ui, "mic");
    offer("overlay-downloading");
    assert!(says(&ui, "Updating Scribe\u{2026}"));
    type_text(&ui, "x");
    assert!(
        !search_value(&ui).contains('x'),
        "the search lost the keyboard"
    );
    for _ in 0..6 {
        press(&ui, Key::Tab);
    }
    press(&ui, Key::Return);
    press(&ui, " ");
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_page_title(),
        "About",
        "Tab reaches nothing behind it"
    );
    ctrl_k(&ui);
    type_text(&ui, "y");
    assert!(
        !search_value(&ui).contains('y'),
        "Ctrl+K does not reach the search"
    );
    press(&ui, Key::Escape);
    assert!(says(&ui, "Updating Scribe\u{2026}"), "Escape leaves it");
    // Failed: nothing is focused at first (Enter does nothing); one Tab
    // reaches Continue, more Tabs stay on it, and Enter dismisses it.
    offer("overlay-failed");
    assert!(says(&ui, "Update paused"));
    press(&ui, Key::Return);
    press(&ui, Key::Escape);
    assert!(says(&ui, "Update paused"), "Enter and Escape leave it");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    assert!(!says(&ui, "Update paused"), "Continue dismissed it");
    assert_eq!(ui.get_page_title(), "About");
    assert!(screens.model().overlay().is_none());
    // The window has the keyboard back: Ctrl+K reaches the search.
    ctrl_k(&ui);
    type_text(&ui, "w");
    assert!(search_value(&ui).ends_with('w'), "{}", search_value(&ui));
    press(&ui, Key::Escape);
    // An install under way when the window closes: it closes to the tray,
    // and opens again on the screen.
    offer("overlay-restarting");
    assert!(says(&ui, "Restarting Scribe\u{2026}"));
    ui.window()
        .dispatch_event_with_result(WindowEvent::CloseRequested)
        .unwrap();
    settle();
    assert!(!main.is_open(), "closed to the tray with an update pending");
    assert_eq!(*quits.borrow(), 0);
    drop(ui);
    main.open(None).unwrap();
    let ui = main.window().unwrap();
    slint::platform::update_timers_and_animations();
    assert!(says(&ui, "Restarting Scribe\u{2026}"), "the screen is back");
    assert!(says(&ui, "Update v0.20.0"));
    offer("available");
    assert!(!says(&ui, "Restarting Scribe\u{2026}"));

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
    assert_eq!(ui.get_page_title(), "About");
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
