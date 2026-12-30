//! Every way to the Assistants page in the main window, on Slint's headless
//! platform, with developer settings off and on: asked for before the window
//! opens, its sidebar entry (under Connections, after GitHub backup, with
//! the plug), a proof request, and the settings search for its name and for
//! Claude, Codex and MCP. What the page does is `tests/assistants.rs`. One
//! test, so the testing backend is set up once.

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

/// The sidebar's entries under `title`: their names and icons.
fn entries_under(ui: &Ui, title: &str) -> Vec<(String, IconName)> {
    ui.get_groups()
        .iter()
        .filter(|group| group.title == title)
        .flat_map(|group| group.entries.iter().collect::<Vec<_>>())
        .map(|entry| (entry.label.to_string(), entry.icon))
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

/// Ctrl+K, `query`, Enter: the first result.
fn search_and_open(ui: &Ui, query: &str) {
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
    press(ui, Key::Return);
}

#[test]
fn everyone_finds_the_assistants_page() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = tempfile::tempdir().unwrap();
    let main = MainWindow::new(
        true,
        Arc::new(ShellState::new()),
        Some(folder.path().into()),
    );
    // Asked for before the window opens, as a route would.
    main.navigate(Page::Assistants);
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    slint::platform::update_timers_and_animations();
    assert_eq!(main.page(), Page::Assistants);
    assert_eq!(ui.get_page_title(), "Assistants");
    assert_eq!(ui.get_page_kind(), PageKind::Assistants);

    for developer in [false, true] {
        // A settings change leaves the page open.
        main.apply_settings(&AppSettings {
            developer_settings_enabled: developer,
            ..AppSettings::default()
        });
        assert_eq!(main.page(), Page::Assistants, "developer {developer}");
        assert_eq!(entry(&ui, "Developer").is_some(), developer);
        assert_eq!(
            entries_under(&ui, "CONNECTIONS"),
            [
                ("Local AI".to_string(), IconName::Sparkles),
                ("GitHub backup".to_string(), IconName::Cloud),
                ("Assistants".to_string(), IconName::Plug),
            ]
        );

        request(folder.path(), "page Home");
        assert_eq!(main.page(), Page::Home);
        entry(&ui, "Assistants")
            .expect("its entry")
            .invoke_accessible_default_action();
        assert_eq!(main.page(), Page::Assistants);

        for query in ["assistants", "claude", "codex", "mcp"] {
            request(folder.path(), "page Home");
            assert_eq!(main.page(), Page::Home);
            search_and_open(&ui, query);
            assert_eq!(main.page(), Page::Assistants, "{query}");
        }

        request(folder.path(), "page Home");
        request(folder.path(), "page Assistants");
        assert_eq!(main.page(), Page::Assistants);
    }
    main.close();
}
