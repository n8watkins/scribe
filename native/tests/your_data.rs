//! The Your data page in the main window on Slint's headless platform, on
//! the fixture engine: every control worked by keyboard (Tab to it, then
//! Space, Enter or the arrow keys) and by mouse (a click), each reaching the
//! engine with the right command; the "All history" danger dialog
//! (Escape, Enter, a refused clear asking again); the restore dialog (its
//! replace choice, Tab kept inside, Escape); the copy button's check; the
//! error lines; the page's state going when the page or the window closes.
//! The same with real keys and mouse on a real window is
//! `scripts/your_data.ps1`, on a Windows runner. One test, so the testing
//! backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::your_data::fixtures::{self, FixtureYourData},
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
        if let Some(page) = main.your_data() {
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

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn heard(engine: &FixtureYourData, call: &str) -> bool {
    engine.calls().iter().any(|c| c == call)
}

fn count(engine: &FixtureYourData, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

#[test]
fn the_your_data_page_works_by_keyboard_and_mouse_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureYourData::new(None));
    main.use_your_data(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.your_data().is_none(),
        "no page state before the page opens"
    );
    main.navigate(Page::YourData);
    pump(&main);
    assert!(main.your_data().is_some());
    assert_eq!(ui.get_page_title(), "Your data");
    assert!(heard(&engine, "settings") && heard(&engine, "data-dir"));

    // ---- the four cards and the folders, named ----
    for card in [
        "History",
        "On this device",
        "Export to a file",
        "Restore from a backup",
    ] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    let data_row = with_role(&ui, "Data", AccessibleRole::Groupbox).expect("the Data row");
    assert_eq!(
        data_row.accessible_description().as_deref(),
        Some(fixtures::DATA_DIR),
        "the path is the row's description (today's tooltip)"
    );
    let models = with_role(&ui, "Models", AccessibleRole::Groupbox).unwrap();
    assert_eq!(
        models.accessible_description().as_deref(),
        Some(format!("{}\\models", fixtures::DATA_DIR).as_str())
    );

    // ---- the History card: mouse on the first switch, then the keyboard
    // from there through the card ----
    let keep = with_role(&ui, "Keep history", AccessibleRole::Switch).expect("Keep history");
    assert_eq!(keep.accessible_checked(), Some(true));
    click(&keep);
    pump(&main);
    assert!(
        heard(&engine, "set historyEnabled=false"),
        "{:?}",
        engine.calls()
    );
    assert!(!engine.stored().keep_history);
    // Today's note under Keep dictations for and Save audio clips, said to
    // a screen reader as a text (the Windows proof's D settings finds it).
    assert_eq!(
        ElementHandle::find_by_accessible_label(
            &ui,
            "Keep history is off: new dictations aren't saved, notes still are."
        )
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Text))
        .count(),
        2,
        "the note under both rows"
    );
    let row = with_role(&ui, "Keep dictations for", AccessibleRole::Groupbox).unwrap();
    assert_eq!(
        row.accessible_description().as_deref(),
        Some("Older dictations and their audio are deleted.")
    );
    // Tab: Keep dictations for; Down picks 90 days.
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(
        heard(&engine, "set historyRetentionDays=90"),
        "{:?}",
        engine.calls()
    );
    assert_eq!(
        with_role(&ui, "Keep dictations for", AccessibleRole::Combobox)
            .unwrap()
            .accessible_value()
            .as_deref(),
        Some("90 days")
    );
    // Tab: Keep notes for; Up picks 365 days.
    press(&ui, Key::Tab);
    press(&ui, Key::UpArrow);
    pump(&main);
    assert!(
        heard(&engine, "set notesRetentionDays=365"),
        "{:?}",
        engine.calls()
    );
    // Every row of the retention drop-downs (both list the same): the
    // words shown, and the value stored for them.
    let data = ui.global::<scribe_native::ui::YourDataData>();
    for (i, (words, days)) in [
        ("7 days", Some(7)),
        ("30 days", Some(30)),
        ("90 days", Some(90)),
        ("365 days", Some(365)),
        ("Forever", None),
    ]
    .into_iter()
    .enumerate()
    {
        data.set_keep_notes(i as i32);
        data.invoke_keep_notes_changed(i as i32);
        pump(&main);
        assert_eq!(
            with_role(&ui, "Keep notes for", AccessibleRole::Combobox)
                .unwrap()
                .accessible_value()
                .as_deref(),
            Some(words)
        );
        assert_eq!(engine.stored().keep_notes, days, "{words}");
    }
    // Tab: "More" after Save audio clips' sentence; Enter opens it.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(
        with_role(&ui, "Save audio clips", AccessibleRole::Groupbox)
            .unwrap()
            .accessible_description()
            .as_deref(),
        Some("Keep recordings so you can play them back. Clips go when their dictation does.")
    );
    assert!(with_role(&ui, "More", AccessibleRole::Button).is_none());
    // The opened "More" is gone, so focus is back with the window: the
    // switch by mouse, then Space on it.
    let clips = with_role(&ui, "Save audio clips", AccessibleRole::Switch).unwrap();
    click(&clips);
    pump(&main);
    assert!(heard(&engine, "set saveAudioClips=false"));
    press(&ui, " ");
    pump(&main);
    assert!(heard(&engine, "set saveAudioClips=true"));
    // The keyboard from the switch into the folders: Tab, Enter opens the
    // data folder; Tab, Space copies its path.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(heard(&engine, "open data"), "{:?}", engine.calls());
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert!(heard(&engine, &format!("copy {}", fixtures::DATA_DIR)));
    assert!(
        with_role(&ui, "Path copied", AccessibleRole::Button).is_some(),
        "the copy button shows its check"
    );
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1700));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        ElementHandle::find_by_accessible_label(&ui, "Copy path").count(),
        4,
        "the check goes after 1.6 s"
    );
    // Every other folder by mouse.
    for (open, key) in [
        ("Open models", "models"),
        ("Open logs", "logs"),
        ("Open failed recordings", "failed"),
    ] {
        click(&button(&ui, open));
        pump(&main);
        assert!(heard(&engine, &format!("open {key}")), "{open}");
    }
    let copies: Vec<ElementHandle> = ElementHandle::find_by_accessible_label(&ui, "Copy path")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    for c in &copies {
        click(c);
    }
    pump(&main);
    for path in [fixtures::LOGS_DIR, fixtures::FAILED_DIR] {
        assert!(heard(&engine, &format!("copy {path}")), "{path}");
    }
    // A folder that cannot be opened: the card's error line, with Refresh.
    engine.fail_next("Could not open folder.");
    click(&button(&ui, "Open data"));
    pump(&main);
    assert!(says(&ui, "Could not open folder."));
    let reads = count(&engine, "settings");
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert_eq!(
        count(&engine, "settings"),
        reads + 1,
        "Refresh reads the settings again"
    );

    // ---- the deletes ----
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    assert!(heard(&engine, "clear-last"));
    // A held Space on All history opens the dialog and confirms nothing:
    // its repeats land on the focused Cancel and are ignored.
    press(&ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: " ".into() });
    pump(&main);
    assert!(
        ui.get_dialog_open(),
        "Space on All history opens its dialog"
    );
    for _ in 0..5 {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: " ".into() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: " ".into() });
    pump(&main);
    assert!(ui.get_dialog_open(), "the held key confirmed nothing");
    assert!(!heard(&engine, "clear-history"));
    press(&ui, Key::Escape);
    pump(&main);
    // The same with a held Enter.
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    let enter: slint::SharedString = Key::Return.into();
    press(&ui, Key::Tab);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter.clone(),
    });
    pump(&main);
    assert!(
        ui.get_dialog_open(),
        "Enter on All history opens its dialog"
    );
    for _ in 0..5 {
        ui.window().dispatch_event(WindowEvent::KeyPressRepeated {
            text: enter.clone(),
        });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: enter });
    pump(&main);
    assert!(ui.get_dialog_open(), "the held Enter confirmed nothing");
    assert!(!heard(&engine, "clear-history"));
    press(&ui, Key::Escape);
    pump(&main);
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    // Keyboard: Tab from Last transcript to All history, Enter: the danger
    // dialog; Escape cancels and nothing is cleared.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(ui.get_dialog_open(), "the danger dialog");
    assert_eq!(ui.get_dialog().title, "Clear transcript history?");
    assert!(ui.get_dialog().danger);
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert!(!heard(&engine, "clear-history"));
    // Enter twice: the second lands on Cancel, so nothing is cleared.
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(ui.get_dialog_open());
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert!(!heard(&engine, "clear-history"), "Enter twice cleared all");
    // Mouse, then Tab from Cancel to the confirm button and Enter: cleared,
    // closed.
    click(&button(&ui, "Delete all history"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(heard(&engine, "clear-history"));
    assert!(!ui.get_dialog_open());
    // A refused clear: the dialog closes and the card says why.
    engine.fail_next("The database is locked.");
    click(&button(&ui, "Delete all history"));
    pump(&main);
    click(&button(&ui, "Clear history"));
    pump(&main);
    assert!(says(
        &ui,
        "The transcript history could not be cleared. The database is locked."
    ));
    assert!(!ui.get_dialog_open());

    // ---- export: the drop-downs by keyboard, the button by mouse ----
    // From Last transcript, Tab twice reaches Export format: Down picks CSV;
    // Tab, Down: Notes only. (The open list's own keys are the kit's
    // `DropDown`, tested there.)
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(
        with_role(&ui, "Export format", AccessibleRole::Combobox)
            .unwrap()
            .accessible_value()
            .as_deref(),
        Some("CSV")
    );
    // The list opens with a click, as today's.
    click(&with_role(&ui, "What to export", AccessibleRole::Combobox).unwrap());
    assert_eq!(
        with_role(&ui, "What to export", AccessibleRole::Combobox)
            .unwrap()
            .accessible_expanded(),
        Some(true)
    );
    press(&ui, Key::Escape);
    pump(&main);
    click(&button(&ui, "Export…"));
    pump(&main);
    assert!(heard(&engine, "export notes csv"), "{:?}", engine.calls());
    assert!(says(
        &ui,
        "Exported to C:\\Users\\you\\Documents\\scribe-export-2026-12-08.csv"
    ));
    // Tab from Export… to Choose backup…, Space: the restore dialog.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert!(heard(&engine, "preview-import"));
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_some());
    assert!(!says(
        &ui,
        "Exported to C:\\Users\\you\\Documents\\scribe-export-2026-12-08.csv"
    ));
    // Restore has the focus; Tab goes to the replace choice (Tab stays in
    // the dialog), Space ticks it; the button says so.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert!(
        button(&ui, "Restore and replace")
            .accessible_enabled()
            .unwrap_or(true)
    );
    // Tab, Tab: Cancel, then Restore and replace; Enter restores.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        heard(
            &engine,
            "restore C:\\Users\\you\\Documents\\scribe-export-2026-12-01.json replace=true fixture-fingerprint"
        ),
        "{:?}",
        engine.calls()
    );
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_none());
    assert!(says(
        &ui,
        "Restored 12 transcripts. Replaced 2 existing transcripts."
    ));
    // Escape and Cancel close it without restoring.
    let restores = engine
        .calls()
        .iter()
        .filter(|c| c.starts_with("restore "))
        .count();
    // Each close gives Choose backup… the focus back (the dialog's `init`
    // kept it; the page's overlays give it back): with the ring after
    // Escape, with none after a click on Cancel.
    let back = ui.global::<scribe_native::ui::FocusReturn>();
    click(&button(&ui, "Choose backup…"));
    pump(&main);
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_some());
    let choose = back.get_opener_overlay();
    assert!(choose >= 0, "the dialog kept its opener");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_none());
    assert_eq!(back.get_given(), choose, "Escape: back on Choose backup…");
    assert!(back.get_returned_ring(), "closed with a key: the ring");
    click(&button(&ui, "Choose backup…"));
    pump(&main);
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_some());
    click(&button(&ui, "Cancel"));
    pump(&main);
    assert!(with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).is_none());
    assert_eq!(back.get_given(), choose, "Cancel: back on Choose backup…");
    assert!(!back.get_returned_ring(), "closed with a click: no ring");
    assert_eq!(
        engine
            .calls()
            .iter()
            .filter(|c| c.starts_with("restore "))
            .count(),
        restores
    );
    // A backup with dictations older than they are kept: said, with the
    // choice to keep them ticked and in the Tab order after the replace
    // choice; unticked with Space, the restore says so.
    engine.set_older(9);
    click(&button(&ui, "Choose backup…"));
    pump(&main);
    let dialog = with_role(&ui, "Restore Scribe backup?", AccessibleRole::Groupbox).unwrap();
    assert!(dialog.accessible_description().unwrap().ends_with(
        "9 dictations are older than 30 days, which is how long Scribe keeps dictations."
    ));
    let keep = || with_role(&ui, "Keep dictations forever", AccessibleRole::Checkbox).unwrap();
    assert_eq!(keep().accessible_checked(), Some(true));
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(keep().accessible_checked(), Some(false));
    // Cancel, then the confirm button; back the other way too.
    press(&ui, Key::Tab);
    press(&ui, Key::Backtab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(keep().accessible_checked(), Some(true));
    press(&ui, " ");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        heard(
            &engine,
            "restore C:\\Users\\you\\Documents\\scribe-export-2026-12-01.json replace=false fixture-fingerprint older=window"
        ),
        "{:?}",
        engine.calls()
    );
    engine.set_older(0);

    // ---- a shorter time to keep dictations: asked first ----
    engine.set_past(10, 8);
    let kept = engine.stored().keep_dictations;
    let shown = || {
        with_role(&ui, "Keep dictations for", AccessibleRole::Combobox)
            .unwrap()
            .accessible_value()
            .unwrap()
    };
    let was = shown();
    let pick = |i: i32| {
        data.set_keep_dictations(i);
        data.invoke_keep_dictations_changed(i);
        pump(&main);
        // The dialog is asked for on the first turn and drawn on the next.
        pump(&main);
    };
    pick(0);
    assert!(ui.get_dialog_open(), "the danger dialog");
    assert!(ui.get_dialog().danger);
    assert_eq!(
        ui.get_dialog().title,
        "Delete dictations older than 7 days?"
    );
    assert!(
        ui.get_dialog()
            .message
            .contains("10 dictations and 8 recordings")
    );
    assert_eq!(shown(), was, "the drop-down shows what is stored");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(engine.stored().keep_dictations, kept, "nothing changed");
    // Cancel has the focus: Enter alone deletes nothing.
    pick(0);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(engine.stored().keep_dictations, kept, "Enter cancels");
    pick(0);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(engine.stored().keep_dictations, Some(7));
    assert_eq!(shown(), "7 days");
    engine.set_past(0, 0);

    // A refused export: its error line.
    engine.fail_next("Could not write the file.");
    click(&button(&ui, "Export…"));
    pump(&main);
    assert!(says(&ui, "Could not write the file."));

    // ---- a refused setting: back, with the page's error line ----
    engine.fail_next("The settings could not be saved.");
    click(&with_role(&ui, "Keep history", AccessibleRole::Switch).unwrap());
    pump(&main);
    assert_eq!(
        with_role(&ui, "Keep history", AccessibleRole::Switch)
            .unwrap()
            .accessible_checked(),
        Some(false),
        "the refused switch is back"
    );
    assert!(says(&ui, "The settings could not be saved."));

    // ---- the page's state goes with the page ----
    // A path copied, its check gone, then the page left and opened again:
    // no row shows "Path copied" (the new page counts copies from zero).
    click(&button(&ui, "Copy path"));
    pump(&main);
    assert!(with_role(&ui, "Path copied", AccessibleRole::Button).is_some());
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1700));
    slint::platform::update_timers_and_animations();
    assert!(with_role(&ui, "Path copied", AccessibleRole::Button).is_none());
    // A new page's counts start at zero; a row that sees its count go down
    // (drawn before the reset) shows no check either.
    ui.global::<scribe_native::ui::YourDataData>()
        .set_copies(slint::ModelRc::new(slint::VecModel::from(vec![0, 0, 0, 0])));
    slint::platform::update_timers_and_animations();
    assert!(
        with_role(&ui, "Path copied", AccessibleRole::Button).is_none(),
        "a count that goes down shows no check"
    );
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.your_data().is_none());
    assert!(with_role(&ui, "Keep history", AccessibleRole::Switch).is_none());
    main.navigate(Page::YourData);
    // The page drawn before its engine answers, as a window may draw it.
    assert!(with_role(&ui, "Path copied", AccessibleRole::Button).is_none());
    pump(&main);
    assert!(main.your_data().is_some());
    assert!(
        with_role(&ui, "Path copied", AccessibleRole::Button).is_none(),
        "a copy made before the page closed shows no check when it opens again"
    );
    assert_eq!(
        ElementHandle::find_by_accessible_label(&ui, "Copy path")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .count(),
        4
    );
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.your_data().is_none());
}
