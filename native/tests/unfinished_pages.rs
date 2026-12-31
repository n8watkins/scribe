//! The pages still being built (`nav::unfinished`: Timeline and Listening)
//! in the main window on Slint's headless platform. A normal Scribe has no
//! way to them: no sidebar entry, no search result, no navigation and no
//! proof request, with developer settings on or off. A test copy started
//! with `--unfinished-pages` has their entries, Timeline under Use after
//! History and Listening under Dictation setup after Microphone, each page
//! under its title, and Listening's settings in the search. Which copy may
//! show them is tested in `src/this_copy.rs`, and that `main` asks there in
//! `tests/start_and_exit.rs`. One test, so the testing backend is set up
//! once.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::settings::AppSettings;
use scribe_native::{
    nav::Page,
    state::ShellState,
    ui::{IconName, PageKind},
    window::{MainWindow, REQUEST_FILE},
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};

type Ui = scribe_native::ui::ScribeWindow;

/// The pages still being built, with their icons.
const UNFINISHED: [(Page, IconName, PageKind); 2] = [
    (Page::Timeline, IconName::Timeline, PageKind::Timeline),
    (Page::Listening, IconName::Clock, PageKind::Listening),
];

/// The page's sidebar entry.
fn entry(ui: &Ui, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
}

/// The sidebar's entries under `title`, by name.
fn entries_under(ui: &Ui, title: &str) -> Vec<String> {
    ui.get_groups()
        .iter()
        .filter(|group| group.title == title)
        .flat_map(|group| group.entries.iter().collect::<Vec<_>>())
        .map(|entry| entry.label.to_string())
        .collect()
}

/// A proof run's request (`--frame-proof`).
fn request(folder: &Path, line: &str) {
    std::fs::write(folder.join(REQUEST_FILE), line).unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(250));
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

/// What the settings search finds for `query`: each result's page.
fn found(ui: &Ui, query: &str) -> Vec<String> {
    let control: slint::SharedString = Key::Control.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(ui, "k");
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    for letter in query.chars() {
        press(ui, letter.to_string());
    }
    let hits = ui.get_hits();
    let pages = hits.iter().map(|hit| hit.page.to_string()).collect();
    press(ui, Key::Escape);
    pages
}

fn settings(developer: bool) -> AppSettings {
    AppSettings {
        developer_settings_enabled: developer,
        ..AppSettings::default()
    }
}

#[test]
fn only_a_test_copy_that_asks_shows_an_unfinished_page() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = tempfile::tempdir().unwrap();

    // ---- a normal Scribe: no way in ----
    let main = MainWindow::new(
        true,
        Arc::new(ShellState::new()),
        Some(folder.path().into()),
    );
    // Asked for before the window opens, as a route would.
    for (page, ..) in UNFINISHED {
        main.navigate(page);
        assert_eq!(main.page(), Page::Home);
    }
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    slint::platform::update_timers_and_animations();
    for developer in [false, true] {
        main.apply_settings(&settings(developer));
        assert_eq!(entry(&ui, "Developer").is_some(), developer);
        assert_eq!(
            entries_under(&ui, "USE"),
            ["Home", "History", "Stats", "Transcribe a file"]
        );
        assert_eq!(
            entries_under(&ui, "DICTATION SETUP"),
            [
                "Dictation",
                "Words",
                "Microphone",
                "Models & language",
                "Hotkeys"
            ]
        );
        for (page, ..) in UNFINISHED {
            let name = page.label();
            assert!(entry(&ui, name).is_none(), "{name}");
            main.navigate(page);
            assert_eq!(main.page(), Page::Home, "{name}, developer {developer}");
            request(folder.path(), &format!("page {name}"));
            assert_eq!(main.page(), Page::Home, "{name}, developer {developer}");
            assert_eq!(ui.get_page_title(), "Home");
            for query in ["timeline", "listening", "listen all day", "pause"] {
                assert!(
                    !found(&ui, query).iter().any(|page| page == name),
                    "{query}"
                );
            }
        }
    }
    // The search itself works, and so does the request: a finished page is
    // found and opens.
    let hits = found(&ui, "tray");
    assert_eq!(hits.first().map(String::as_str), Some("General"));
    request(folder.path(), "page About");
    assert_eq!(main.page(), Page::About);
    main.close();
    drop(ui);

    // ---- a test copy with `--unfinished-pages` ----
    let folder = tempfile::tempdir().unwrap();
    let main = MainWindow::new(
        true,
        Arc::new(ShellState::new()),
        Some(folder.path().into()),
    );
    main.show_unfinished_pages();
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    slint::platform::update_timers_and_animations();
    assert_eq!(
        entries_under(&ui, "USE"),
        ["Home", "History", "Timeline", "Stats", "Transcribe a file"]
    );
    assert_eq!(
        entries_under(&ui, "DICTATION SETUP"),
        [
            "Dictation",
            "Words",
            "Microphone",
            "Listening",
            "Models & language",
            "Hotkeys"
        ]
    );
    // Before an entry has the focus: it is made anew, and the focus lost,
    // when the Developer page comes or goes below.
    let hits = found(&ui, "listen all day");
    assert_eq!(hits.first().map(String::as_str), Some("Listening"));
    for (page, icon, kind) in UNFINISHED {
        let name = page.label();
        let drawn = ui
            .get_groups()
            .iter()
            .flat_map(|group| group.entries.iter().collect::<Vec<_>>())
            .find(|entry| entry.label == name)
            .map(|entry| entry.icon);
        assert_eq!(drawn, Some(icon), "{name}");
        entry(&ui, name)
            .expect("its entry")
            .invoke_accessible_default_action();
        assert_eq!(main.page(), page);
        assert_eq!(ui.get_page_title(), name);
        assert_eq!(ui.get_page_kind(), kind);
        // A settings change leaves it open and keeps its entry.
        for developer in [true, false] {
            main.apply_settings(&settings(developer));
            assert_eq!(main.page(), page);
            assert!(entry(&ui, name).is_some());
            assert_eq!(entry(&ui, "Developer").is_some(), developer);
        }
        request(folder.path(), "page Home");
        assert_eq!(main.page(), Page::Home);
        request(folder.path(), &format!("page {name}"));
        assert_eq!(main.page(), page);
    }
    main.close();
}
