//! A page still being built (`nav::unfinished`: Assistants) in the main
//! window on Slint's headless platform. A normal Scribe has no way to it:
//! no sidebar entry, no search result, no navigation and no proof request,
//! with developer settings on or off. A test copy started with
//! `--unfinished-pages` has its entry under Connections, after GitHub
//! backup, and an empty page under its title. Which copy may show it is
//! tested in `src/this_copy.rs`, and that `main` asks there in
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
    main.navigate(Page::Assistants);
    assert_eq!(main.page(), Page::Home);
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    slint::platform::update_timers_and_animations();
    for developer in [false, true] {
        main.apply_settings(&settings(developer));
        assert_eq!(entry(&ui, "Developer").is_some(), developer);
        assert!(entry(&ui, "Assistants").is_none());
        assert_eq!(
            entries_under(&ui, "CONNECTIONS"),
            ["Local AI", "GitHub backup"]
        );
        main.navigate(Page::Assistants);
        assert_eq!(main.page(), Page::Home, "developer {developer}");
        request(folder.path(), "page Assistants");
        assert_eq!(main.page(), Page::Home, "developer {developer}");
        assert_eq!(ui.get_page_title(), "Home");
        for query in ["assistants", "claude", "codex"] {
            assert!(
                !found(&ui, query).iter().any(|page| page == "Assistants"),
                "{query}"
            );
        }
    }
    // The request itself works: a finished page opens.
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
        entries_under(&ui, "CONNECTIONS"),
        ["Local AI", "GitHub backup", "Assistants"]
    );
    let icon = ui
        .get_groups()
        .iter()
        .flat_map(|group| group.entries.iter().collect::<Vec<_>>())
        .find(|entry| entry.label == "Assistants")
        .map(|entry| entry.icon);
    assert_eq!(icon, Some(IconName::Plug));
    entry(&ui, "Assistants")
        .expect("its entry")
        .invoke_accessible_default_action();
    assert_eq!(main.page(), Page::Assistants);
    assert_eq!(ui.get_page_title(), "Assistants");
    assert_eq!(ui.get_page_kind(), PageKind::Assistants);
    // A settings change leaves it open and keeps its entry.
    for developer in [true, false] {
        main.apply_settings(&settings(developer));
        assert_eq!(main.page(), Page::Assistants);
        assert!(entry(&ui, "Assistants").is_some());
        assert_eq!(entry(&ui, "Developer").is_some(), developer);
    }
    request(folder.path(), "page Home");
    assert_eq!(main.page(), Page::Home);
    request(folder.path(), "page Assistants");
    assert_eq!(main.page(), Page::Assistants);
    main.close();
}
