//! The History page in the main window on Slint's headless platform, on the
//! fixture engine: the list, search, the date filter's effect, the
//! selection and the combine preview, See more, playback, delete and clear
//! with their dialogs, the Notes tab, a long history, and the page's state
//! going when the page or the window closes. Driven through the
//! accessibility tree and key events; the same with real keys and mouse on
//! a real window is `scripts/history.ps1`, on a Windows runner. One test,
//! so the testing backend (with its event loop) is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{
    events::CoreEvent,
    settings::{AppSettings, DeleteFromTimelineToo},
};
use scribe_native::{
    nav::Page,
    pages::history::fixtures::{FixtureHistory, FixturePlayer},
    state::ShellState,
    window::MainWindow,
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread (the redraws), as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.history() {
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

/// The same after the search's debounce: the page's `wait_idle` waits for
/// the debounce and the search it queues, not for a guess at their time.
fn pump_search(main: &MainWindow) {
    pump(main);
}

fn all(ui: &Ui, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).collect()
}

fn find(ui: &Ui, label: &str) -> Option<ElementHandle> {
    all(ui, label).into_iter().next()
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    all(ui, label)
        .into_iter()
        .find(|e| e.accessible_role() == Some(role))
}

/// The list's rows, as it tells a screen reader (rows scrolled out of view
/// are not in the accessibility tree, as Stage 1c found, so they are not
/// counted one by one).
fn rows(ui: &Ui) -> usize {
    with_role(ui, "Transcript archive", AccessibleRole::List)
        .or_else(|| with_role(ui, "Notes", AccessibleRole::List))
        .and_then(|list| list.accessible_item_count())
        .unwrap_or(0)
}

fn records(ui: &Ui) -> String {
    ElementHandle::find_by_element_type_name(ui, "Label")
        .filter_map(|e| e.accessible_label())
        .find(|l| l.ends_with("local records"))
        .map(|l| l.to_string())
        .unwrap_or_default()
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// `pump` for what is made in steps: a clicked word is looked up in a field
/// that is there only once the window asked for its elements, and the box
/// opens where that word is.
fn settle(main: &MainWindow, ui: &Ui) {
    for _ in 0..5 {
        pump(main);
        let _ = all(ui, "Fix a word");
    }
}

/// A point on the first word of the entry's text that is said as `label`.
fn text_corner(ui: &Ui, label: &str) -> slint::LogicalPosition {
    let text = with_role(ui, label, AccessibleRole::Button).expect(label);
    let at = text.absolute_position();
    slint::LogicalPosition::new(at.x + 6.0, at.y + 8.0)
}

/// The left button down at one point and up at another.
fn drag(ui: &Ui, from: slint::LogicalPosition, to: slint::LogicalPosition) {
    let window = ui.window();
    let button = slint::platform::PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerMoved { position: from });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button,
    });
    window.dispatch_event(WindowEvent::PointerMoved { position: to });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button,
    });
    slint::platform::update_timers_and_animations();
}

fn fix_field(ui: &Ui) -> ElementHandle {
    with_role(ui, "What should this say?", AccessibleRole::TextInput).expect("the box's field")
}

fn search(ui: &Ui, main: &MainWindow, text: &str) {
    let field =
        with_role(ui, "Search transcripts", AccessibleRole::TextInput).expect("the search field");
    field.set_accessible_value(text);
    pump_search(main);
}

#[test]
fn the_history_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureHistory::new(12, None));
    let player = Arc::new(FixturePlayer::new(None, true));
    main.use_history(engine.clone(), player.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.history().is_none(),
        "no page state before History opens"
    );
    main.navigate(Page::History);
    pump(&main);
    assert!(main.history().is_some());

    // ---- the list ----
    assert_eq!(rows(&ui), 12);
    assert_eq!(
        ui.global::<scribe_native::ui::HistoryData>()
            .get_rows()
            .row_count(),
        12
    );
    assert_eq!(records(&ui), "1-12 of 12 local records");
    assert!(with_role(&ui, "Dictations", AccessibleRole::Tab).is_some());
    assert!(with_role(&ui, "Transcript archive", AccessibleRole::List).is_some());
    assert_eq!(
        with_role(&ui, "Transcript archive", AccessibleRole::List)
            .unwrap()
            .accessible_item_count(),
        Some(12)
    );
    // The first row's date and text are what a screen reader reads.
    let first = ElementHandle::find_by_element_type_name(&ui, "HistoryItem")
        .next()
        .unwrap();
    let said = first.accessible_label().unwrap().to_string();
    assert!(said.contains(", 2026, "), "{said}");
    assert!(said.contains("tomato seedlings"), "{said}");
    for control in [
        "Make this a note",
        "Make this a dictation",
        "Show file",
        "Play recording",
        "Copy audio",
        "Copy to clipboard",
        "Open in external editor",
        "Insert into focused app",
        "Delete transcript",
    ] {
        assert!(
            with_role(&ui, control, AccessibleRole::Button).is_some(),
            "{control}"
        );
    }

    // ---- search ----
    search(&ui, &main, "rye");
    assert_eq!(rows(&ui), 1);
    assert_eq!(records(&ui), "1-1 of 1 local records");
    search(&ui, &main, "nothing like this");
    assert_eq!(rows(&ui), 0);
    assert!(find(&ui, "No local transcript records match this view yet.").is_some());
    search(&ui, &main, "");
    assert_eq!(rows(&ui), 12);
    assert!(engine.calls().iter().any(|c| c.contains("query=rye")));

    // ---- the selection and the combine preview ----
    let boxes = all(&ui, "Select transcript for combine");
    boxes[0].invoke_accessible_default_action();
    boxes[1].invoke_accessible_default_action();
    pump(&main);
    let boxes = all(&ui, "Select transcript for combine");
    assert_eq!(boxes[0].accessible_checked(), Some(true));
    assert_eq!(boxes[2].accessible_checked(), Some(false));
    let combine = with_role(&ui, "Combine (2)", AccessibleRole::Button).expect("Combine (2)");
    combine.invoke_accessible_default_action();
    pump(&main);
    assert!(find(&ui, "Combined transcript preview").is_some());
    // Its `init` kept the Combine button as the overlay's opener.
    let back = ui.global::<scribe_native::ui::FocusReturn>();
    let opener = back.get_opener_overlay();
    assert!(opener >= 0, "the preview kept its opener");
    assert!(find(&ui, "2 selected, oldest first").is_some());
    with_role(&ui, "Copy", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(with_role(&ui, "Copied", AccessibleRole::Button).is_some());
    assert!(engine.calls().iter().any(|c| c.starts_with("copy-text")));
    with_role(&ui, "Cancel", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(find(&ui, "Combined transcript preview").is_none());
    // The copy used the selection up.
    assert!(with_role(&ui, "Combine (0)", AccessibleRole::Button).is_some());
    // So Combine is disabled as the preview closes: the page's overlays
    // aim the focus at it, and it does not take it (it stays on the window).
    assert_eq!(back.get_target(), opener, "the close aimed at Combine");
    assert_eq!(back.get_given(), -1, "a disabled opener takes no focus");

    // ---- Select all ----
    with_role(&ui, "Select all", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(with_role(&ui, "Deselect all", AccessibleRole::Button).is_some());
    assert!(with_role(&ui, "Combine (12)", AccessibleRole::Button).is_some());
    with_role(&ui, "Deselect all", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);

    // ---- the space button and its menu ----
    let data = ui.global::<scribe_native::ui::HistoryData>();
    let left = slint::platform::PointerEventButton::Left;
    let space = || with_role(&ui, "1.8 GB audio, kept 30 days", AccessibleRole::Button);
    let menu = || {
        let menu = with_role(
            &ui,
            "The space your history takes",
            AccessibleRole::Groupbox,
        );
        menu.is_some()
    };
    assert_eq!(space().unwrap().accessible_expanded(), Some(false));
    space().unwrap().mock_single_click(left);
    pump(&main);
    assert!(menu(), "a click opens the menu");
    assert_eq!(space().unwrap().accessible_expanded(), Some(true));
    for line in [
        "Audio: 1.8 GB. Deleted after 30 days",
        "Text: 3 MB. Kept forever",
    ] {
        assert!(find(&ui, line).is_some(), "{line}");
    }
    let opener = back.get_opener_overlay();
    assert!(opener >= 0, "the menu kept its opener");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!menu(), "Escape closes it");
    assert_eq!(back.get_given(), opener, "back on the button");
    assert!(back.get_returned_ring(), "closed with a key: the ring");
    // The button has the focus: Enter opens the menu on Open folder, and Tab
    // goes round its two buttons.
    press(&ui, Key::Return);
    pump(&main);
    assert!(menu(), "Enter opens it");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!menu());
    assert!(engine.calls().contains(&"open-audio-folder".to_string()));
    // A click beside it.
    space().unwrap().mock_single_click(left);
    pump(&main);
    assert!(menu());
    let beside = slint::LogicalPosition::new(600.0, 700.0);
    drag(&ui, beside, beside);
    pump(&main);
    assert!(!menu(), "a click beside it closes it");
    assert_eq!(back.get_given(), opener);
    assert!(!back.get_returned_ring(), "closed with a click: no ring");
    // After the button come the first row's check box, Make this a note, its
    // text and Show file.
    press(&ui, Key::Tab);
    press(&ui, " ");
    let page = main.history().unwrap();
    assert_eq!(page.model().selected, ["fx00001"]);
    press(&ui, " ");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(engine.calls().contains(&"show-file fx00001".to_string()));
    let first = ElementHandle::find_by_element_type_name(&ui, "HistoryItem").next();
    assert_eq!(
        first.unwrap().accessible_description().unwrap(),
        "19 words | small.en-q5_1 | 7.2s audio | 0.2 MB"
    );
    // Another tab has its own numbers, and closes the menu.
    space().unwrap().invoke_accessible_default_action();
    pump(&main);
    assert!(menu());
    for (tab, says) in [
        ("Notes", "42 MB audio, kept 30 days"),
        ("Dictations", "1.8 GB audio, kept 30 days"),
    ] {
        with_role(&ui, tab, AccessibleRole::Tab)
            .unwrap()
            .invoke_accessible_default_action();
        pump(&main);
        assert!(!menu(), "a tab change closes it");
        assert!(with_role(&ui, says, AccessibleRole::Button).is_some());
    }

    // ---- a dictation made a note, and back ----
    let button = |label: &str| with_role(&ui, label, AccessibleRole::Button).unwrap();
    let set_kinds = || {
        let calls = engine.calls().into_iter();
        let kinds = calls.filter(|c| c.starts_with("set-kind"));
        kinds.collect::<Vec<_>>()
    };
    button("Make this a note").mock_single_click(left);
    pump(&main);
    // Nothing is lost by it: it is done at once.
    assert!(!ui.get_dialog_open());
    assert_eq!(set_kinds(), ["set-kind fx00001 note"]);
    let first = ElementHandle::find_by_element_type_name(&ui, "HistoryItem").next();
    let about = first.unwrap().accessible_description().unwrap();
    assert!(about.starts_with("Note | 19 words"), "{about}");
    // Notes go after a week now: that is asked about first.
    let settings = AppSettings {
        notes_retention_days: Some(7),
        notes_analysis_enabled: true,
        ..AppSettings::default()
    };
    button("Make this a dictation").mock_single_click(left);
    pump(&main);
    assert_eq!(set_kinds().last().unwrap(), "set-kind fx00001 dictation");
    page.on_event(&CoreEvent::SettingsChanged(settings));
    pump(&main);
    button("Make this a note").mock_single_click(left);
    pump(&main);
    assert!(ui.get_dialog_open());
    assert_eq!(ui.get_dialog().title, "Make this a note?");
    let message = ui.get_dialog().message.to_string();
    assert!(
        message.starts_with("Your notes are deleted after 7 days, and this one is older"),
        "{message}"
    );
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(set_kinds().len(), 2, "Escape changes nothing");
    // Cancel has the focus, so Enter loses nothing either.
    button("Make this a note").mock_single_click(left);
    pump(&main);
    assert!(ui.get_dialog().start_on_cancel);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(set_kinds().len(), 2, "Enter changes nothing");
    button("Make this a note").mock_single_click(left);
    pump(&main);
    button("Make it a note").mock_single_click(left);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(set_kinds().len(), 3);
    // Back, as the checks below want it.
    data.invoke_change_kind("fx00001".into());
    pump(&main);
    assert_eq!(set_kinds().last().unwrap(), "set-kind fx00001 dictation");

    // ---- Delete (n), the audio only ----
    let question = |title: &str| with_role(&ui, title, AccessibleRole::Groupbox).is_some();
    let choice = |label: &str| {
        let choice = with_role(&ui, label, AccessibleRole::RadioButton).expect("the choice");
        let about = choice.accessible_description().unwrap().to_string();
        (choice.accessible_checked().unwrap(), about)
    };
    let ticked = |label: &str| {
        let button = with_role(&ui, label, AccessibleRole::Button).expect("Delete (n)");
        button.accessible_enabled().unwrap()
    };
    assert!(!ticked("Delete (0)"));
    page.toggle_select("fx00004");
    drop(page);
    pump(&main);
    assert!(ticked("Delete (1)"));
    with_role(&ui, "Delete (1)", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(question("Delete this dictation?"));
    assert_eq!(
        choice("Audio only"),
        (true, "Frees 0.5 MB. The text stays in History.".into())
    );
    assert_eq!(
        choice("Text and audio"),
        (false, "The whole entry goes and can't be recovered.".into())
    );
    // Cancel has the focus: Tab, then Enter, deletes the audio.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!question("Delete this dictation?"));
    assert!(engine.calls().contains(&"delete-audio fx00004".to_string()));
    assert_eq!(records(&ui), "1-12 of 12 local records");
    assert!(!ticked("Delete (0)"));

    // ---- See more ----
    let more =
        with_role(&ui, "See more", AccessibleRole::Button).expect("a long entry offers See more");
    more.invoke_accessible_default_action();
    pump(&main);
    let page = main.history().unwrap();
    let opened: Vec<String> = page.model().expanded.into_iter().collect();
    assert_eq!(opened, vec!["fx00004".to_string()]);
    // The open row may now reach below the list's edge, out of the tree.
    page.toggle_expanded("fx00004");
    pump(&main);
    assert!(page.model().expanded.is_empty());
    drop(page);

    // ---- playback ----
    with_role(&ui, "Play recording", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(with_role(&ui, "Stop playback", AccessibleRole::Button).is_some());
    assert!(player.calls().contains(&"play 1.5".to_string()));
    with_role(&ui, "Stop playback", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(with_role(&ui, "Stop playback", AccessibleRole::Button).is_none());

    // ---- the row's other buttons ----
    with_role(&ui, "Copy audio", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    with_role(&ui, "Copy to clipboard", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    with_role(&ui, "Open in external editor", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    with_role(&ui, "Insert into focused app", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    // Only the entries with a recording offer it (every third here).
    assert!(all(&ui, "Copy audio").len() < rows(&ui));
    for call in [
        "copy-audio fx00001",
        "copy fx00001",
        "open fx00001",
        "paste fx00001",
    ] {
        assert!(engine.calls().contains(&call.to_string()), "{call}");
    }

    // ---- delete an entry without a recording: the window's dialog ----
    let deleted = || engine.calls().iter().any(|c| c.starts_with("delete fx"));
    data.invoke_delete("fx00002".into());
    pump(&main);
    assert!(ui.get_dialog_open());
    assert_eq!(ui.get_dialog().title, "Delete this note?");
    assert_eq!(
        ui.get_dialog().message,
        "Its text is removed from this device. This note can't be recovered."
    );
    // Escape cancels and nothing is deleted.
    press(&ui, Key::Escape);
    assert!(!ui.get_dialog_open());
    assert!(!deleted());

    // ---- delete one with a recording: the two choices ----
    with_role(&ui, "Delete transcript", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(!ui.get_dialog_open() && question("Delete this dictation?"));
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!question("Delete this dictation?") && !deleted());
    with_role(&ui, "Delete transcript", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    // From Cancel, Shift+Tab goes to the chosen one and an arrow key to the
    // other; then Tab goes over Cancel to the red button.
    press(&ui, Key::Backtab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(!choice("Audio only").0 && choice("Text and audio").0);
    press(&ui, Key::UpArrow);
    pump(&main);
    assert!(choice("Audio only").0);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(with_role(&ui, "Delete dictation", AccessibleRole::Button).is_some());
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        !question("Delete this dictation?"),
        "the question closes once the row is gone"
    );
    assert!(engine.calls().contains(&"delete fx00001".to_string()));
    assert_eq!(records(&ui), "1-11 of 11 local records");

    // ---- an error and Refresh ----
    engine.fail_next("The database is busy.");
    with_role(&ui, "Copy to clipboard", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(find(&ui, "The database is busy.").is_some());
    with_role(&ui, "Refresh", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(find(&ui, "The database is busy.").is_none());

    // ---- a held Space on Clear all opens its dialog and confirms nothing:
    // the key's repeats land on the focused Cancel button and are ignored
    // (the kit's `Pressable` acts on a key's first press only) ----
    with_role(&ui, "Search transcripts", AccessibleRole::TextInput)
        .unwrap()
        .mock_single_click(slint::platform::PointerEventButton::Left);
    press(&ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: " ".into() });
    pump(&main);
    let clearing = || question("Clear all dictations?");
    let cleared = || {
        let clear = |c: &String| c.starts_with("clear-history");
        engine.calls().iter().any(clear)
    };
    assert!(clearing(), "Space on Clear all opens its question");
    for _ in 0..5 {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: " ".into() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: " ".into() });
    pump(&main);
    assert!(clearing(), "the held key confirmed nothing");
    assert!(!cleared());
    press(&ui, Key::Escape);
    pump(&main);
    // The same with a held Enter.
    let enter: slint::SharedString = Key::Return.into();
    with_role(&ui, "Search transcripts", AccessibleRole::TextInput)
        .unwrap()
        .mock_single_click(slint::platform::PointerEventButton::Left);
    press(&ui, Key::Tab);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter.clone(),
    });
    pump(&main);
    assert!(clearing(), "Enter on Clear all opens its question");
    for _ in 0..5 {
        ui.window().dispatch_event(WindowEvent::KeyPressRepeated {
            text: enter.clone(),
        });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: enter });
    pump(&main);
    assert!(clearing(), "the held Enter confirmed nothing");
    assert!(!cleared());
    press(&ui, Key::Escape);
    pump(&main);

    // ---- Clear all ----
    with_role(&ui, "Clear all", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(clearing() && choice("Audio only").0);
    // A screen reader hears what goes besides.
    let foot = "Recordings without a dictation, such as failed ones, go too. Your notes and their audio are kept either way.";
    assert!(find(&ui, foot).is_some());
    with_role(&ui, "Text and audio", AccessibleRole::RadioButton)
        .unwrap()
        .mock_single_click(left);
    pump(&main);
    with_role(&ui, "Delete all dictations", AccessibleRole::Button)
        .expect("the red button says what goes")
        .mock_single_click(left);
    pump(&main);
    assert!(!clearing());
    assert!(engine.calls().contains(&"clear-history".to_string()));
    // Notes are kept, and Dictations lists every entry (the engine's
    // search filters nothing out unless the Notes tab asks for notes).
    assert_eq!(records(&ui), "1-3 of 3 local records");

    // ---- From's calendar offers no day after To ----
    {
        let data = ui.global::<scribe_native::ui::HistoryData>();
        data.set_to(scribe_native::ui::Day {
            year: 2026,
            month: 12,
            day: 5,
        });
        let today = data.get_today();
        let shows = all(&ui, "Show calendar");
        shows[0].mock_single_click(slint::platform::PointerEventButton::Left);
        // The calendar opens on today's month (From is empty); go to
        // December 2026 whatever today is.
        let months = (today.year - 2026) * 12 + (today.month - 12);
        let arrow = if months > 0 {
            "Previous month"
        } else {
            "Next month"
        };
        for _ in 0..months.abs() {
            find(&ui, arrow)
                .unwrap()
                .mock_single_click(slint::platform::PointerEventButton::Left);
        }
        let after = find(&ui, "6 December 2026").expect("the calendar shows December 2026");
        assert_eq!(
            after.accessible_enabled(),
            Some(false),
            "a day after To is off"
        );
        let before = find(&ui, "4 December 2026").unwrap();
        assert_eq!(before.accessible_enabled(), Some(true));
        after.mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(data.get_from().year, 0, "a day that is off is not picked");
        find(&ui, "4 December 2026")
            .unwrap()
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(
            (
                data.get_from().year,
                data.get_from().month,
                data.get_from().day
            ),
            (2026, 12, 4),
            "a day before To is picked"
        );
        pump(&main);
        // To's calendar now offers nothing before the 4th.
        all(&ui, "Show calendar")[1].mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(
            find(&ui, "3 December 2026").unwrap().accessible_enabled(),
            Some(false)
        );
        assert_eq!(
            find(&ui, "5 December 2026").unwrap().accessible_enabled(),
            Some(true)
        );
        find(&ui, "5 December 2026")
            .unwrap()
            .mock_single_click(slint::platform::PointerEventButton::Left);
        data.set_from(scribe_native::ui::Day {
            year: 0,
            month: 0,
            day: 0,
        });
        data.set_to(scribe_native::ui::Day {
            year: 0,
            month: 0,
            day: 0,
        });
        data.invoke_from_changed(data.get_from());
        data.invoke_to_changed(data.get_to());
        pump_search(&main);
    }

    // ---- the Notes tab: the notes stayed ----
    with_role(&ui, "Notes", AccessibleRole::Tab)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(find(&ui, "Dictate notes: tap ~, then Q").is_some());
    assert_eq!(records(&ui), "1-3 of 3 local records");
    assert!(with_role(&ui, "Clear all", AccessibleRole::Button).is_none());
    assert!(with_role(&ui, "Analyze with local LLM", AccessibleRole::Button).is_some());

    // ---- Settings opens Local AI from Notes ----
    with_role(&ui, "Settings", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert_eq!(main.page(), Page::LocalAi);
    assert!(main.history().is_none(), "leaving the page drops its state");

    // ---- fixing a word ----
    let words = Arc::new(FixtureHistory::new(0, None));
    words.set_words_scene();
    main.use_history(words.clone(), player.clone());
    main.navigate(Page::History);
    settle(&main, &ui);
    let data = ui.global::<scribe_native::ui::HistoryData>();

    // A click near the start of the first text is on its first word; the box
    // opens with that word chosen, so typing replaces it.
    let start = text_corner(&ui, "Fix a word: Send");
    drag(&ui, start, start);
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word", AccessibleRole::Groupbox).is_some());
    assert_eq!(fix_field(&ui).accessible_value().unwrap(), "Send");
    assert!(data.get_fix_top() < data.get_fix_bottom());
    for key in ["B", "r", "i", "n", "g"] {
        press(&ui, key);
    }
    with_role(&ui, "Fix", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    settle(&main, &ui);
    assert!(words.calls().contains(&"fix fx00001 0+4".to_string()));
    assert_eq!(
        data.get_fix_message(),
        "Fixed. Write Bring every time? It would have changed 1 of your last 12 dictations."
    );
    with_role(&ui, "Every time", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    settle(&main, &ui);
    assert!(words.calls().contains(&"every-time fx00001".to_string()));
    assert_eq!(data.get_fix_message(), "Send is now written as Bring.");
    // The title bar has a Close too, above the box's.
    all(&ui, "Close")
        .into_iter()
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .max_by(|a, b| {
            let (a, b) = (a.absolute_position().y, b.absolute_position().y);
            a.total_cmp(&b)
        })
        .unwrap()
        .invoke_accessible_default_action();
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word", AccessibleRole::Groupbox).is_none());

    // A drag chooses the words it passes; Escape changes nothing.
    let start = text_corner(&ui, "Fix a word: Bring");
    drag(
        &ui,
        start,
        slint::LogicalPosition::new(start.x + 90.0, start.y),
    );
    settle(&main, &ui);
    let chosen = fix_field(&ui).accessible_value().unwrap().to_string();
    assert!(chosen.starts_with("Bring the"), "{chosen}");
    press(&ui, Key::Escape);
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word", AccessibleRole::Groupbox).is_none());
    assert_eq!(
        words
            .calls()
            .iter()
            .filter(|c| c.starts_with("fix "))
            .count(),
        1
    );

    // The keyboard alone, from the second row's check box: the text is the
    // stop after next, the arrow keys go over its words, Shift takes several.
    let text = text_corner(&ui, "Fix a word: The");
    let check = all(&ui, "Select transcript for combine")
        .into_iter()
        .find(|b| (b.absolute_position().y - text.y).abs() < 60.0)
        .expect("the second row's check box");
    check.mock_single_click(slint::platform::PointerEventButton::Left);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    for _ in 0..5 {
        press(&ui, Key::RightArrow);
    }
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word: fern", AccessibleRole::Button).is_some());
    let shift: slint::SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(&ui, Key::RightArrow);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix these words: fern wick", AccessibleRole::Button).is_some());
    press(&ui, Key::Return);
    settle(&main, &ui);
    assert_eq!(fix_field(&ui).accessible_value().unwrap(), "fern wick");

    // A dictation arrives: the box and the list stay as they are.
    words.dictate();
    main.history()
        .unwrap()
        .on_event(&scribe_native::pages::history::fixtures::dictated());
    settle(&main, &ui);
    assert_eq!(records(&ui), "1-12 of 12 local records");
    assert_eq!(fix_field(&ui).accessible_value().unwrap(), "fern wick");

    // Tab goes round inside the box: Fix, Cancel, the field, where the text
    // is typed over and Enter fixes it.
    for _ in 0..3 {
        press(&ui, Key::Tab);
        settle(&main, &ui);
    }
    fix_field(&ui).set_accessible_value("Fernhill");
    press(&ui, Key::Return);
    settle(&main, &ui);
    assert!(words.calls().contains(&"fix fx00002 26+9".to_string()));
    assert!(with_role(&ui, "Just this once", AccessibleRole::Button).is_some());
    // It has the focus: Enter answers it, and the new entry comes.
    press(&ui, Key::Return);
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word", AccessibleRole::Groupbox).is_none());
    assert_eq!(records(&ui), "1-13 of 13 local records");
    assert_eq!(
        words
            .calls()
            .iter()
            .filter(|c| c.starts_with("every-time"))
            .count(),
        1,
        "only the first one"
    );

    // A rule's word, twice put back: the rule is off, and on again.
    let page = main.history().unwrap();
    let text = page.model().transcript("fx00002").unwrap().text.clone();
    page.choose_words("fx00002", &text, 2, 2);
    settle(&main, &ui);
    assert!(find(&ui, "Written by your rule: lan turn -> lantern").is_some());
    with_role(&ui, "Put back lan turn", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    settle(&main, &ui);
    assert!(find(&ui, "You put this back twice, so the rule is off.").is_some());
    with_role(&ui, "Turn it back on", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    settle(&main, &ui);
    assert!(find(&ui, "lan turn is now written as lantern.").is_some());
    // The entry goes while the box is open; closing it reads the list again.
    scribe_native::pages::history::engine::HistoryEngine::delete(
        words.as_ref(),
        &["fx00002".to_string()],
    )
    .unwrap();
    page.on_event(&scribe_native::pages::history::fixtures::dictated());
    press(&ui, Key::Escape);
    settle(&main, &ui);
    assert!(with_role(&ui, "Fix a word", AccessibleRole::Groupbox).is_none());
    assert_eq!(records(&ui), "1-12 of 12 local records");
    drop(page);
    main.navigate(Page::Home);
    pump(&main);

    // ---- all-day listening set up: a delete asks about the Timeline ----
    let heard = Arc::new(FixtureHistory::new(12, None));
    let copies = [("fx00001", true), ("fx00002", false), ("fx00004", true)];
    heard.listen(DeleteFromTimelineToo::Ask, &copies);
    main.use_history(heard.clone(), player.clone());
    main.navigate(Page::History);
    pump(&main);
    let boxed = |label: &str| {
        let tick = with_role(&ui, label, AccessibleRole::Checkbox);
        tick.filter(|_| !data.get_removal_also().is_empty())
    };
    let also = "Also delete it from the Timeline";
    let on = || boxed(also).unwrap().accessible_checked().unwrap();
    data.invoke_delete("fx00001".into());
    pump(&main);
    assert!(question("Delete this dictation?"));
    // The audio only: no box, and Tab goes from the choice to Cancel as ever.
    assert!(boxed(also).is_none());
    let stays = "The Timeline still has its own audio. You can delete that there.";
    assert!(find(&ui, stays).is_some());
    press(&ui, Key::Backtab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(choice("Text and audio").0 && find(&ui, stays).is_none());
    assert!(!on(), "the box is not ticked by itself");
    // Tab comes to the box next, Space ticks it, and Shift+Tab leaves it.
    press(&ui, Key::Tab);
    press(&ui, Key::Space);
    pump(&main);
    assert!(on());
    press(&ui, Key::Space);
    pump(&main);
    assert!(!on());
    // A click on its words is a click on it.
    let at = boxed(also).unwrap().absolute_position();
    let words = slint::LogicalPosition::new(at.x + 60.0, at.y + 8.0);
    drag(&ui, words, words);
    pump(&main);
    assert!(on());
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!question("Delete this dictation?"));
    let calls = heard.calls();
    assert!(calls.contains(&"delete-on-timeline fx00001".to_string()));
    assert_eq!(heard.on_timeline(), ["fx00002", "fx00004"]);

    // Without a recording the same dialog asks, with words for the choices;
    // from Cancel, Shift+Tab comes to the box.
    data.invoke_delete("fx00002".into());
    pump(&main);
    assert!(!ui.get_dialog_open() && question("Delete this note?"));
    assert!(with_role(&ui, "Audio only", AccessibleRole::RadioButton).is_none());
    press(&ui, Key::Backtab);
    press(&ui, Key::Space);
    pump(&main);
    assert!(on());
    // Around the other way: over the red button to Cancel.
    press(&ui, Key::Backtab);
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!question("Delete this note?"));
    assert_eq!(heard.on_timeline(), ["fx00002", "fx00004"], "Cancel");
    main.navigate(Page::Home);
    pump(&main);

    // ---- a long history ----
    let long = Arc::new(FixtureHistory::new(5_000, None));
    main.use_history(long.clone(), player.clone());
    main.navigate(Page::History);
    pump(&main);
    assert_eq!(records(&ui), "1-25 of 5000 local records");
    assert_eq!(rows(&ui), 25);
    with_role(&ui, "Next", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert_eq!(records(&ui), "26-50 of 5000 local records");
    search(&ui, &main, "kite workshop");
    let found = records(&ui);
    assert!(found.starts_with("1-25 of "), "{found}");
    // The page opened fresh: Dictations, no search left over.
    assert!(engine.calls().len() > 1);
    // The space menu's Change opens Your data, where the times are.
    space().unwrap().invoke_accessible_default_action();
    pump(&main);
    with_role(&ui, "Change", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert_eq!(main.page(), Page::YourData);
    assert!(!menu());

    // ---- closing the window drops the page ----
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.history().is_none());
}
