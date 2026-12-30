//! The Your data page in the main window on Slint's headless platform, on
//! the fixture engine: every control worked by keyboard (Tab to it, then
//! Space, Enter or the arrow keys) and by mouse (a click), each reaching the
//! engine with the right command; the four "Keep for" times, an older
//! install's among them; the sizes, first a quiet mark; the "All audio" and
//! "All history" danger dialogs (Escape, Enter, a refused clear asking
//! again); the restore dialog (its replace choice, Tab kept inside, Escape);
//! the error lines; the page's state going when the page or the window
//! closes.
//! The same with real keys and mouse on a real window is
//! `scripts/your_data.ps1`, on a Windows runner. One test, so the testing
//! backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::your_data::{
        engine::{AudioRetention, DataSettings},
        fixtures::{FixtureYourData, old_install, sizes},
    },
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
        turn();
    }
}

/// One turn of the interface thread, waiting for nothing.
fn turn() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

/// What the drop-down named `label` shows.
fn shows(ui: &Ui, label: &str) -> String {
    with_role(ui, label, AccessibleRole::Combobox)
        .unwrap_or_else(|| panic!("the {label} drop-down"))
        .accessible_value()
        .unwrap()
        .to_string()
}

/// The four "Keep for" times as shown: text and audio of dictations, then
/// of notes.
fn times(ui: &Ui) -> [String; 4] {
    [
        "Keep dictation text for",
        "Keep dictation audio for",
        "Keep note text for",
        "Keep note audio for",
    ]
    .map(|label| shows(ui, label))
}

/// What the row named `label` says besides its name.
fn row_says(ui: &Ui, label: &str) -> String {
    with_role(ui, label, AccessibleRole::Groupbox)
        .unwrap_or_else(|| panic!("the {label} row"))
        .accessible_description()
        .unwrap()
        .to_string()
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
    // Measuring the folders takes a while: the page is there and works, with
    // a quiet mark where the sizes come.
    engine.hold_sizes(true);
    main.navigate(Page::YourData);
    main.your_data().unwrap().wait_jobs();
    turn();
    assert_eq!(row_says(&ui, "Audio"), "Your recordings");
    assert!(!says(&ui, "118 GB free on C:"));
    let clips = with_role(&ui, "Save audio", AccessibleRole::Switch).unwrap();
    for on in [false, true] {
        click(&clips);
        main.your_data().unwrap().wait_jobs();
        turn();
        assert!(heard(&engine, &format!("set saveAudioClips={on}")));
    }
    engine.hold_sizes(false);
    pump(&main);
    assert!(main.your_data().is_some());
    assert_eq!(ui.get_page_title(), "Your data");
    assert!(heard(&engine, "settings"));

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
    for (row, words) in [
        ("Audio", "Your recordings, 1.8 GB"),
        ("Text", "History, notes and settings, 3 MB"),
        ("Models", "Speech models, 607 MB"),
        ("Logs", "For bug reports, 12 MB"),
        ("Failed recordings", "Up to 20, to retry, 0.3 MB"),
    ] {
        assert_eq!(row_says(&ui, row), words, "a row's size is said with it");
    }
    assert!(says(&ui, "118 GB free on C:"));
    assert_eq!(
        row_says(&ui, "Keep for"),
        "Audio is never kept longer than its text."
    );
    assert_eq!(
        times(&ui),
        ["Forever", "30 days", "Forever", "30 days"],
        "the defaults"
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
    // Today's note, once, in the box of the times; said to a screen reader
    // as a text (the Windows proof's D settings finds it).
    assert_eq!(
        ElementHandle::find_by_accessible_label(
            &ui,
            "Keep history is off: new dictations aren't saved, notes still are."
        )
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Text))
        .count(),
        1,
        "the note"
    );
    // Tab goes along the rows: dictations' text and audio, notes' text and
    // audio. Up and Down pick.
    for (key, call) in [
        (Key::UpArrow, "set historyRetentionDays=365"),
        (Key::DownArrow, "set historyAudioRetentionDays=90"),
        (Key::UpArrow, "set notesRetentionDays=365"),
        (Key::UpArrow, "set notesAudioRetentionDays=7"),
    ] {
        press(&ui, Key::Tab);
        press(&ui, key);
        pump(&main);
        assert!(heard(&engine, call), "{call}: {:?}", engine.calls());
    }
    assert_eq!(times(&ui), ["365 days", "90 days", "365 days", "7 days"]);
    let data = ui.global::<scribe_native::ui::YourDataData>();
    // Audio lists the times up to its text's: past the last one, Down does
    // nothing, and shorter text takes its audio along.
    assert_eq!(data.get_dictation_audio_choices(), 4);
    data.set_keep_dictations(1);
    data.invoke_keep_dictations_changed(1);
    pump(&main);
    assert_eq!(times(&ui)[..2], ["30 days", "30 days"]);
    assert_eq!(data.get_dictation_audio_choices(), 2);
    click(&with_role(&ui, "Keep history", AccessibleRole::Switch).unwrap());
    pump(&main);
    assert!(heard(&engine, "set historyEnabled=true"));
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    let before = engine.calls().len();
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(engine.calls().len(), before, "no longer time to pick");
    press(&ui, Key::UpArrow);
    pump(&main);
    assert_eq!(times(&ui)[..2], ["30 days", "7 days"]);
    click(&with_role(&ui, "Keep history", AccessibleRole::Switch).unwrap());
    pump(&main);
    // Every row of the text drop-downs (both list the same): the words
    // shown, and the value stored for them.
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
        assert_eq!(shows(&ui, "Keep note text for"), words);
        assert_eq!(engine.stored().keep_notes, days, "{words}");
        assert_eq!(shows(&ui, "Keep note audio for"), "7 days", "untouched");
    }
    // The last switch by mouse, then Space on it.
    assert_eq!(
        row_says(&ui, "Save audio"),
        "Off: new recordings go once their text is ready."
    );
    let clips = with_role(&ui, "Save audio", AccessibleRole::Switch).unwrap();
    click(&clips);
    pump(&main);
    assert_eq!(count(&engine, "set saveAudioClips=false"), 2);
    press(&ui, " ");
    pump(&main);
    assert_eq!(count(&engine, "set saveAudioClips=true"), 2);
    // Tab from there to the usage stats' switch: on by default, and what it
    // keeps is said with it.
    assert!(engine.stored().keep_usage_stats, "on by default");
    assert_eq!(
        row_says(&ui, "Keep usage stats"),
        "Daily totals and the apps you paste into. They stay on this PC and are never sent anywhere."
    );
    press(&ui, Key::Tab);
    for on in [false, true] {
        press(&ui, " ");
        pump(&main);
        assert!(heard(&engine, &format!("set keepUsageStats={on}")));
        assert_eq!(engine.stored().keep_usage_stats, on);
    }
    // The keyboard from the switch down the folders: Tab, and Enter or
    // Space, opens each.
    for (i, key) in ["audio", "text", "models", "logs", "failed"]
        .into_iter()
        .enumerate()
    {
        press(&ui, Key::Tab);
        if i % 2 == 0 {
            press(&ui, Key::Return);
        } else {
            press(&ui, " ");
        }
        pump(&main);
        assert!(
            heard(&engine, &format!("open {key}")),
            "{key}: {:?}",
            engine.calls()
        );
    }
    // The next Tab stop deletes the usage stats: its question opens on
    // Cancel, so Enter keeps them; Tab and Enter delete them and no history.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(ui.get_dialog_open() && ui.get_dialog().danger);
    assert_eq!(ui.get_dialog().title, "Delete usage stats?");
    assert!(ui.get_dialog().message.contains("Counting starts again"));
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert!(!heard(&engine, "delete-usage-stats"));
    click(&button(&ui, "Delete usage stats"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(count(&engine, "delete-usage-stats"), 1);
    assert!(!ui.get_dialog_open());
    assert!(!heard(&engine, "clear-history") && !heard(&engine, "delete-audio"));
    // And by mouse.
    for (open, key) in [
        ("Open the audio folder", "audio"),
        ("Open the data folder", "text"),
        ("Open the models folder", "models"),
        ("Open the logs folder", "logs"),
        ("Open the failed recordings folder", "failed"),
    ] {
        click(&button(&ui, open));
        pump(&main);
        assert_eq!(count(&engine, &format!("open {key}")), 2, "{open}");
    }
    // A folder that cannot be opened: the card's error line, with Refresh.
    engine.fail_next("Could not open folder.");
    click(&button(&ui, "Open the data folder"));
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
    // Tab from there to All audio, Enter: its question says what it frees
    // and what goes besides; Cancel has the focus, so Enter keeps all.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(ui.get_dialog_open() && ui.get_dialog().danger);
    assert_eq!(ui.get_dialog().title, "Delete all dictation audio?");
    for words in ["all failed recordings", "frees about 1.8 GB", "Every text"] {
        assert!(ui.get_dialog().message.contains(words), "{words}");
    }
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert!(!heard(&engine, "delete-audio"));
    // Confirmed by keyboard: deleted, closed, and the sizes read again.
    let mut less = sizes();
    less.storage.dictation_audio.bytes = 0;
    engine.set_sizes(Ok(less));
    click(&button(&ui, "Delete all audio"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(heard(&engine, "delete-audio"));
    assert!(!heard(&engine, "clear-history"));
    assert!(!ui.get_dialog_open());
    assert_eq!(row_says(&ui, "Audio"), "Your recordings, 43 MB");
    // Refused: the dialog closes and the card says why.
    engine.fail_next("The database is locked.");
    click(&button(&ui, "Delete all audio"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(says(
        &ui,
        "The audio could not be deleted. The database is locked."
    ));
    assert!(!ui.get_dialog_open());
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    press(&ui, Key::Tab);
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
    // Keyboard: Tab, Tab from Last transcript to All history, Enter: the
    // danger dialog; Escape cancels and nothing is cleared.
    press(&ui, Key::Tab);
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
    assert_eq!(
        count(&engine, "delete-usage-stats"),
        1,
        "the usage stats stay unless chosen"
    );
    // The usage stats too: said to stay, and offered in the dialog.
    click(&button(&ui, "Delete all history"));
    pump(&main);
    assert!(
        ui.get_dialog()
            .message
            .contains("Saved notes and usage stats are kept.")
    );
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, " ");
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(count(&engine, "clear-history"), 2);
    assert_eq!(count(&engine, "delete-usage-stats"), 2);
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
    // From Last transcript, three Tabs reach Export format: Down picks CSV;
    // Tab, Down: Notes only. (The open list's own keys are the kit's
    // `DropDown`, tested there.)
    click(&button(&ui, "Delete last transcript"));
    pump(&main);
    press(&ui, Key::Tab);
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
    let shown = || shows(&ui, "Keep dictation text for");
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
    // An audio time asks about the audio alone.
    engine.set_past(0, 3);
    let audio = shows(&ui, "Keep note audio for");
    assert_eq!(engine.stored().keep_notes, None);
    engine.set_settings(DataSettings {
        keep_note_audio: AudioRetention::Forever,
        ..engine.stored()
    });
    main.your_data().unwrap().refresh();
    pump(&main);
    assert_ne!(shows(&ui, "Keep note audio for"), audio);
    data.set_keep_note_audio(1);
    data.invoke_keep_note_audio_changed(1);
    pump(&main);
    pump(&main);
    assert_eq!(
        ui.get_dialog().title,
        "Delete the audio of notes older than 30 days?"
    );
    assert!(
        ui.get_dialog()
            .message
            .contains("The text of every note stays.")
    );
    press(&ui, Key::Escape);
    pump(&main);
    assert_eq!(shows(&ui, "Keep note audio for"), "Forever");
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
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.your_data().is_none());
    assert!(with_role(&ui, "Keep history", AccessibleRole::Switch).is_none());
    // Opened again on an install from before audio had its own time, whose
    // sizes are not read yet: the times in force, and none of the old sizes.
    engine.set_settings(old_install());
    engine.set_sizes(Ok(sizes()));
    engine.hold_sizes(true);
    main.navigate(Page::YourData);
    main.your_data().unwrap().wait_jobs();
    turn();
    turn();
    assert_eq!(row_says(&ui, "Audio"), "Your recordings");
    assert_eq!(times(&ui), ["30 days", "30 days", "Forever", "30 days"]);
    engine.hold_sizes(false);
    pump(&main);
    assert_eq!(row_says(&ui, "Audio"), "Your recordings, 1.8 GB");
    // Text kept forever from now on: the audio column does not move.
    data.set_keep_dictations(4);
    data.invoke_keep_dictations_changed(4);
    pump(&main);
    assert_eq!(times(&ui), ["Forever", "30 days", "Forever", "30 days"]);
    assert_eq!(engine.stored().windows().dictation_audio, Some(30));
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.your_data().is_none());
}
