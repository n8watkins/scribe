//! The update screens' keyboard, pointer and accessibility behavior on
//! Slint's headless platform (the Windows run repeats it with real keys on
//! a hosted runner, `native/scripts/update-proof.ps1`): Tab reaches every
//! control in reading order, Enter and Space activate it, Escape does
//! nothing (today's screens have no Escape), the full-window screen blocks
//! the pointer for everything under it, and the controls carry the names a
//! screen reader reads. One test, so the testing backend is set up on one
//! thread only.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::update_ui::{NoteLinks, UpdateProofWindow};
use scribe_native::update_view::fixtures::{self, scene_named};
use scribe_native::update_view::show;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

type Log = Rc<RefCell<Vec<String>>>;

/// A key down and up, then the change handlers the key queued.
fn press(ui: &UpdateProofWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn tab(ui: &UpdateProofWindow) {
    press(ui, Key::Tab);
}

fn click(ui: &UpdateProofWindow, at: LogicalPosition) {
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}

/// A window for `scene`, every callback of it written to the log.
fn window(name: &str) -> (UpdateProofWindow, Log) {
    let scene = scene_named(name).expect(name);
    let ui = UpdateProofWindow::new().unwrap();
    let log: Log = Rc::default();
    macro_rules! record {
        ($on:ident, $what:expr) => {{
            let log = log.clone();
            ui.$on(move || log.borrow_mut().push($what.to_string()));
        }};
    }
    macro_rules! record_switch {
        ($on:ident, $what:expr) => {{
            let log = log.clone();
            ui.$on(move |on| log.borrow_mut().push(format!("{} {on}", $what)));
        }};
    }
    record!(on_check, "check");
    record!(on_install, "install");
    record!(on_download, "download");
    record!(on_view_releases, "releases");
    record!(on_open_whats_new, "see what changed");
    record!(on_dismiss_whats_new, "dismiss whats new");
    record!(on_dismiss_overlay, "continue");
    record!(on_drag_window, "drag");
    record_switch!(on_toggle_auto_check, "auto-check");
    record_switch!(on_toggle_auto_install, "auto-install");
    record_switch!(on_toggle_beta, "beta");
    {
        let log = log.clone();
        ui.global::<NoteLinks>()
            .on_open(move |url| log.borrow_mut().push(format!("open {url}")));
    }
    show(&ui, &scene.model);
    ui.window().set_size(slint::PhysicalSize::new(960, 680));
    ui.show().unwrap();
    slint::platform::update_timers_and_animations();
    (ui, log)
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn named(ui: &UpdateProofWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("no {role:?} named {label}"))
}

fn middle(e: &ElementHandle) -> LogicalPosition {
    let (p, s) = (e.absolute_position(), e.size());
    LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0)
}

#[test]
fn the_update_screens_are_walked_by_keyboard_and_named_for_a_screen_reader() {
    i_slint_backend_testing::init_no_event_loop();

    // ---- the Updates card: an update on offer -------------------------------------
    let (ui, log) = window("panel-available");
    for (label, role) in [
        ("Install v0.20.0", AccessibleRole::Button),
        ("Check for updates", AccessibleRole::Button),
        ("View releases", AccessibleRole::Button),
        ("Automatically check for updates", AccessibleRole::Switch),
        ("Install updates automatically", AccessibleRole::Switch),
    ] {
        named(&ui, label, role);
    }
    // The notes are a named region the card reads.
    named(&ui, "Release notes", AccessibleRole::Groupbox);
    named(&ui, "Updates", AccessibleRole::Groupbox);

    // Tab order is reading order: the notes (they scroll), the link in
    // them, Install, Check for updates, View releases, then the switches.
    // Enter and Space activate.
    let activations = [
        (vec![Key::Tab], None), // the notes box: nothing to activate
        (
            vec![Key::Tab],
            Some((
                "open https://github.com/n8watkins/scribe/releases",
                Key::Return,
            )),
        ),
        (vec![Key::Tab], Some(("install", Key::Return))),
        (vec![Key::Tab], Some(("check", Key::Return))),
        (vec![Key::Tab], Some(("releases", Key::Return))),
    ];
    for (keys, expect) in activations {
        for key in keys {
            tab(&ui);
            let _ = key;
        }
        if let Some((what, _)) = expect {
            press(&ui, Key::Return);
            assert_eq!(take(&log), [what], "Enter on {what}");
            if what.starts_with("open ") {
                // The focused link was scrolled into the box's view (it is
                // the last line of notes taller than the box), and Space
                // presses it too.
                let link = named(&ui, "release", AccessibleRole::Button);
                let notes = named(&ui, "Release notes", AccessibleRole::Groupbox);
                let (l, n) = (link.absolute_position(), notes.absolute_position());
                assert!(
                    l.y >= n.y && l.y + link.size().height <= n.y + notes.size().height,
                    "the focused link is in view: {l:?} in {n:?} {:?}",
                    notes.size()
                );
                press(&ui, " ");
                assert_eq!(take(&log), [what], "Space on the link");
            }
        } else {
            press(&ui, Key::Return);
            assert!(take(&log).is_empty(), "Enter on the notes does nothing");
        }
    }
    tab(&ui);
    press(&ui, " ");
    assert_eq!(
        take(&log),
        ["auto-check false"],
        "Space turns the first switch"
    );
    press(&ui, " ");
    assert_eq!(take(&log), ["auto-check true"]);
    tab(&ui);
    press(&ui, Key::Return);
    assert_eq!(take(&log), ["auto-install false"]);
    // Nothing else to reach: the beta switch is not offered, and Tab leaves.
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Get beta versions")
            .next()
            .is_none()
    );
    press(&ui, Key::Escape);
    assert!(take(&log).is_empty(), "Escape does nothing here");
    ui.hide().unwrap();

    // ---- links in the notes: buttons a screen reader names, the mouse and
    // the keyboard open ---------------------------------------------------------------
    let (ui, log) = window("panel-notes-rich");
    let page = named(&ui, "release page", AccessibleRole::Button);
    assert_eq!(
        page.accessible_description().as_deref(),
        Some("https://github.com/n8watkins/scribe/releases"),
        "the address is the description (today's `title`)"
    );
    named(&ui, "GitHub", AccessibleRole::Button);
    click(&ui, middle(&page));
    assert_eq!(
        take(&log),
        ["open https://github.com/n8watkins/scribe/releases"]
    );
    let github = named(&ui, "GitHub", AccessibleRole::Button);
    click(&ui, middle(&github));
    assert_eq!(
        take(&log),
        ["open https://github.com/n8watkins/scribe/blob/main/README.md"]
    );
    // A screen reader's "click" too.
    page.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(
        take(&log),
        ["open https://github.com/n8watkins/scribe/releases"]
    );
    // Text around a link is not a link: a click on plain words does nothing.
    let notes = named(&ui, "Release notes", AccessibleRole::Groupbox);
    click(
        &ui,
        LogicalPosition::new(
            notes.absolute_position().x + 40.0,
            notes.absolute_position().y + 20.0,
        ),
    );
    assert!(take(&log).is_empty(), "a heading is not a link");
    // Each line of notes reads as one text.
    named(
        &ui,
        "Get beta versions in General lets you try the next version early, and Check now asks at once.",
        AccessibleRole::Text,
    );
    ui.hide().unwrap();

    // Space on a button works as Enter does.
    let (ui, log) = window("panel-up-to-date");
    tab(&ui); // Check for updates (no notes, no Install)
    press(&ui, " ");
    assert_eq!(take(&log), ["check"]);
    ui.hide().unwrap();

    // ---- busy: the buttons that cannot be pressed stay quiet -------------------------
    let (ui, log) = window("panel-checking");
    let button = named(&ui, "Checking...", AccessibleRole::Button);
    assert_eq!(button.accessible_enabled(), Some(false));
    click(&ui, middle(&button));
    assert!(take(&log).is_empty(), "a check cannot be started twice");
    ui.hide().unwrap();

    let (ui, log) = window("panel-downloading");
    let button = named(&ui, "Installing...", AccessibleRole::Button);
    assert_eq!(button.accessible_enabled(), Some(false));
    click(&ui, middle(&button));
    assert!(take(&log).is_empty(), "an install cannot be started twice");
    ui.hide().unwrap();

    // ---- a copy that cannot install itself downloads -------------------------------------
    let (ui, log) = window("panel-msi");
    let button = named(&ui, "Download v0.20.0", AccessibleRole::Button);
    click(&ui, middle(&button));
    assert_eq!(take(&log), ["download"]);
    ui.hide().unwrap();

    // ---- the beta switch, when the engine offers it ---------------------------------------
    let (ui, log) = window("panel-beta-offered");
    named(&ui, "Get beta versions", AccessibleRole::Switch);
    // Check for updates, View releases, the three switches.
    for _ in 0..5 {
        tab(&ui);
    }
    press(&ui, " ");
    assert_eq!(take(&log), ["beta true"]);
    ui.hide().unwrap();

    // ---- automatic installs cannot be switched while checks are off --------------------------
    let (ui, log) = window("panel-checks-off");
    let switch = named(&ui, "Install updates automatically", AccessibleRole::Switch);
    assert_eq!(switch.accessible_enabled(), Some(false));
    click(&ui, middle(&switch));
    assert!(take(&log).is_empty());
    ui.hide().unwrap();

    // ---- the full-window screen --------------------------------------------------------------
    // Installing: nothing on it takes the keyboard, and nothing under it
    // takes the pointer.
    let (ui, log) = window("overlay-downloading");
    ui.set_show_panel(true);
    slint::platform::update_timers_and_animations();
    named(&ui, "Updating Scribe\u{2026}", AccessibleRole::Groupbox);
    let progress = named(&ui, "Update progress", AccessibleRole::ProgressIndicator);
    assert_eq!(progress.accessible_value().as_deref(), Some("42%"));
    let under = named(&ui, "Check for updates", AccessibleRole::Button);
    click(&ui, middle(&under));
    assert!(
        !take(&log).contains(&"check".to_string()),
        "the pointer does not reach the card under the update screen"
    );
    // Its background drags the window.
    click(&ui, LogicalPosition::new(20.0, 20.0));
    assert_eq!(take(&log), ["drag"]);
    // Escape and Enter do nothing, and there is nothing to Tab to.
    press(&ui, Key::Escape);
    tab(&ui);
    press(&ui, Key::Return);
    press(&ui, " ");
    assert!(
        take(&log)
            .iter()
            .all(|call| !matches!(call.as_str(), "continue" | "check" | "install")),
        "no control answers on the installing screen"
    );
    ui.hide().unwrap();

    // Failed: Continue is the one control; Tab reaches it, Enter and Space
    // use it, Escape does not.
    // (Alone: this proof window does not keep the keyboard inside the
    // screen, the main window does, `tests/window.rs`.)
    let (ui, log) = window("overlay-failed");
    ui.set_show_panel(false);
    slint::platform::update_timers_and_animations();
    named(&ui, "Update paused", AccessibleRole::Groupbox);
    let proceed = named(&ui, "Continue", AccessibleRole::Button);
    press(&ui, Key::Escape);
    assert!(
        take(&log).is_empty(),
        "Escape does not dismiss it, as today"
    );
    // Nothing has the keyboard when it appears, as today: Enter does
    // nothing until one Tab reaches "Continue".
    press(&ui, Key::Return);
    assert!(take(&log).is_empty(), "Continue is not focused at first");
    tab(&ui);
    press(&ui, Key::Return);
    assert_eq!(take(&log), ["continue"]);
    press(&ui, " ");
    assert_eq!(take(&log), ["continue"]);
    click(&ui, middle(&proceed));
    assert_eq!(take(&log), ["continue"]);
    ui.hide().unwrap();

    // ---- the "What's new" line --------------------------------------------------------------------
    let (ui, log) = window("banner-whats-new");
    named(&ui, "What's new in 0.19", AccessibleRole::Groupbox);
    named(&ui, "See what changed", AccessibleRole::Button);
    named(&ui, "Dismiss what's new", AccessibleRole::Button);
    tab(&ui);
    press(&ui, Key::Return);
    assert_eq!(take(&log), ["see what changed"]);
    tab(&ui);
    press(&ui, " ");
    assert_eq!(take(&log), ["dismiss whats new"]);
    ui.hide().unwrap();

    // ---- a narrow card wraps its buttons onto a second row, as today's do -------------------
    let (ui, _) = window("panel-available");
    ui.window().set_size(slint::PhysicalSize::new(465, 600));
    slint::platform::update_timers_and_animations();
    let install = named(&ui, "Install v0.20.0", AccessibleRole::Button);
    let check = named(&ui, "Check for updates", AccessibleRole::Button);
    let releases = named(&ui, "View releases", AccessibleRole::Button);
    for e in [&install, &check, &releases] {
        assert!(
            e.absolute_position().x + e.size().width <= 455.0,
            "a button stays inside the card"
        );
    }
    assert_eq!(install.absolute_position().y, check.absolute_position().y);
    assert_eq!(
        releases.absolute_position().y,
        install.absolute_position().y + 40.0,
        "the third button goes to a second row, 12 px under the first"
    );
    ui.hide().unwrap();

    // ---- a long word is drawn character by character, up to a cap --------------------------------------
    // The long scene's checksum and bold name are one item per character;
    // a 2,000-character token is one wrapping text, not thousands of items.
    let count = |ui: &UpdateProofWindow, what: &str| {
        ElementHandle::find_by_element_type_name(ui, what).count()
    };
    let (ui, _) = window("panel-notes-long");
    // The card at today's width, where both words are wider than a line.
    ui.window().set_size(slint::PhysicalSize::new(465, 680));
    slint::platform::update_timers_and_animations();
    let per_char = count(&ui, "NoteRunView");
    assert!(
        per_char >= 64 + 51,
        "the checksum and the bold name are drawn per character: {per_char} runs"
    );
    ui.hide().unwrap();
    let mut huge = scribe_native::update_view::UpdateModel::new();
    huge.set_snapshot(fixtures::offering(
        fixtures::NEWER,
        Some(&format!("A token: {} ends here.", "ab".repeat(1000))),
    ));
    let ui = UpdateProofWindow::new().unwrap();
    show(&ui, &huge);
    ui.window().set_size(slint::PhysicalSize::new(960, 680));
    ui.show().unwrap();
    slint::platform::update_timers_and_animations();
    assert!(
        count(&ui, "NoteRunView") < 40,
        "a few runs, not thousands: {}",
        count(&ui, "NoteRunView")
    );
    assert_eq!(
        ElementHandle::find_by_element_id(&ui, "NoteWordItem::plain-wrap").count(),
        1,
        "the token wraps as one plain text"
    );
    ui.hide().unwrap();

    // ---- every state has a name and no scene is empty ------------------------------------------------
    for scene in fixtures::scenes() {
        let ui = UpdateProofWindow::new().unwrap();
        show(&ui, &scene.model);
        ui.window().set_size(slint::PhysicalSize::new(960, 680));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        assert!(ui.window().is_visible(), "{} opens", scene.name);
        ui.hide().unwrap();
    }
}
