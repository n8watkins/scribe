//! The Stage 1c proof screen on Slint's headless platform: the keyboard
//! path the Windows proofs then walk with real keys (`scripts/proofs.ps1`).
//! Tab reaches the list, the arrow keys move between rows, Enter opens a
//! row, and Tab leaves the list. One test, so the testing backend is set up
//! on one thread only.

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::proof;
use scribe_native::ui::ProofWindow;
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

/// A key down and up, then the change handlers the key queued.
fn press(ui: &ProofWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn tab(ui: &ProofWindow) {
    press(ui, Key::Tab);
}

#[test]
fn the_list_is_reached_walked_and_left_by_keyboard() {
    i_slint_backend_testing::init_no_event_loop();

    let ui = ProofWindow::new().unwrap();
    proof::wire(&ui);
    ui.show().unwrap();
    slint::platform::update_timers_and_animations();

    // What a screen reader is told: a list of 24 items, a search field, a
    // switch, a button and an editor, each with a name.
    let rows: Vec<_> = ElementHandle::find_by_accessible_label(&ui, "Transcripts").collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].accessible_role(), Some(AccessibleRole::List));
    let items: Vec<_> = ElementHandle::query_descendants(&rows[0].clone())
        .match_predicate(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
        .find_all();
    // Only the rows in view are in the tree (Slint leaves out what a scroll
    // area clips); the list's item count and each row's index say the rest.
    assert!((4..=24).contains(&items.len()), "{} rows", items.len());
    assert!(
        items[0]
            .accessible_label()
            .is_some_and(|label| label.starts_with("Dictation 1, 7 min ago. Can you take a look"))
    );
    for (label, role) in [
        ("Notes only", AccessibleRole::Switch),
        ("Clear search", AccessibleRole::Button),
    ] {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, label)
                .any(|e| e.accessible_role() == Some(role)),
            "no {role:?} named {label}"
        );
    }
    for label in ["Search transcripts", "Transcript"] {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, label)
                .any(|e| e.accessible_role() == Some(AccessibleRole::TextInput)),
            "no text input named {label}"
        );
    }

    // Tab 1: the search field (typing lands in it and filters the list).
    tab(&ui);
    press(&ui, "d");
    assert_eq!(ui.get_query(), "d");
    press(&ui, Key::Backspace);
    assert_eq!(ui.get_query(), "");
    assert_eq!(slint::Model::row_count(&ui.get_rows()), 24);

    // Tab 2: the switch (Space turns it on, and off again).
    tab(&ui);
    press(&ui, " ");
    assert!(ui.get_notes_only());
    assert_eq!(slint::Model::row_count(&ui.get_rows()), 8);
    press(&ui, " ");
    assert!(!ui.get_notes_only());

    // Tab 3: the button. Tab 4: the list, on its first row.
    tab(&ui);
    tab(&ui);
    assert_eq!(ui.get_current(), 0);
    press(&ui, Key::DownArrow);
    press(&ui, Key::DownArrow);
    assert_eq!(
        ui.get_current(),
        2,
        "the arrow keys did not move in the list"
    );
    press(&ui, Key::UpArrow);
    assert_eq!(ui.get_current(), 1);
    press(&ui, Key::End);
    assert_eq!(ui.get_current(), 23);
    // Nothing below the last row.
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_current(), 23);
    press(&ui, Key::Home);
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_current(), 1);

    // Enter opens the row in the editor, and the focus stays in the list.
    assert_eq!(ui.get_opened(), "Nothing opened");
    press(&ui, Key::Return);
    assert_eq!(ui.get_opened(), "Opened 2 of 24: Dictation 2");
    assert!(
        ui.get_editor_text()
            .starts_with("Remember to book the dentist")
    );
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_current(), 2);

    // Tab leaves the list for the editor in one step: typing lands there,
    // and the arrow keys no longer move the list.
    tab(&ui);
    let before = ui.get_editor_text();
    press(&ui, "x");
    assert_ne!(ui.get_editor_text(), before, "Tab did not leave the list");
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_current(), 2);

    // Shift+Tab goes back into the list, on the row it was left on.
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(&ui, Key::Backtab);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    press(&ui, Key::UpArrow);
    assert_eq!(ui.get_current(), 1);
}
