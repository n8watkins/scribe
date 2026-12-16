//! The About page in the main window on Slint's headless platform, on the
//! fixture engine: the four tabs by mouse and by the arrow keys, every
//! button by mouse and by keyboard (Tab, Enter, Space), Copy diagnostics'
//! three states and its error line, the release list and its scrolling,
//! the Slint attribution, the "What's new" line landing on the release
//! notes, and the page starting fresh each time it opens. One test, so the
//! testing backend (with its event loop) is set up once. The same with real
//! keys and mouse on a real window is `scripts/about.ps1`, on a Windows
//! runner.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::about::{
        fixtures::{self, FixtureAbout},
        model::{CopyState, RELEASES_URL, SLINT_URL, Tab},
    },
    state::ShellState,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread (the redraws), as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.about() {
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

fn all(ui: &Ui, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).collect()
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    all(ui, label)
        .into_iter()
        .find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn tab(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Tab).unwrap_or_else(|| panic!("the {label} tab"))
}

fn says(ui: &Ui, text: &str) -> bool {
    !all(ui, text).is_empty()
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn shift_tab(ui: &Ui) {
    let shift: slint::SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
}

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
}

fn open_tab(main: &MainWindow) -> Tab {
    main.about().expect("About is open").model().tab
}

/// Opens About fresh (from Home) and waits for it.
fn fresh(main: &MainWindow) {
    main.navigate(Page::Home);
    pump(main);
    main.navigate(Page::About);
    pump(main);
}

#[test]
fn the_about_page_works_by_keyboard_and_by_mouse() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureAbout::invented());
    main.use_about(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(main.about().is_none(), "no page state before About opens");
    main.navigate(Page::About);
    pump(&main);
    assert_eq!(ui.get_page_title(), "About");
    assert!(engine.calls().contains(&"version".to_string()));
    // App details never shows the release notes: the changelog is read
    // (and its releases built) only once Release notes is shown.
    assert!(!engine.calls().contains(&"changelog".to_string()));
    {
        use slint::Model as _;
        let data = ui.global::<scribe_native::ui::AboutData>();
        assert_eq!(data.get_rows().row_count(), 0);
    }

    // ---- App details, the tab it opens on ----
    assert_eq!(open_tab(&main), Tab::Details);
    assert!(with_role(&ui, "About sections", AccessibleRole::TabList).is_some());
    for name in ["App details", "Release notes", "What Scribe does", "Setup"] {
        tab(&ui, name);
    }
    assert_eq!(tab(&ui, "App details").accessible_checked(), Some(true));
    assert!(says(
        &ui,
        "Scribe is a Windows tray utility for private speech-to-text."
    ));
    assert!(says(&ui, "v0.8.0"), "the version");
    for block in ["Version", "Updates", "Privacy", "Diagnostics"] {
        assert!(
            with_role(&ui, block, AccessibleRole::Groupbox).is_some(),
            "the {block} block"
        );
    }
    assert!(says(&ui, "Local-first"));
    let slint = button(&ui, "Made with Slint");
    assert_eq!(
        slint.accessible_description().as_deref(),
        Some("Opens slint.dev")
    );

    // ---- Copy diagnostics, by mouse: Copied, then back ----
    click(&button(&ui, "Copy diagnostics"));
    pump(&main);
    assert!(with_role(&ui, "Copied", AccessibleRole::Button).is_some());
    assert_eq!(
        engine.clipboard().as_deref(),
        Some("Scribe diagnostics\nApp: Scribe 0.8.0 (fixture)\nWindow: native (Slint)\n")
    );
    // Its 2.5 s are real time (a thread of the page's): wait for the button
    // to come back, at most 10 s.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while main.about().unwrap().model().copy != CopyState::Idle
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    pump(&main);
    assert_eq!(main.about().unwrap().model().copy, CopyState::Idle);
    assert!(with_role(&ui, "Copy diagnostics", AccessibleRole::Button).is_some());

    // ---- a failed copy says why, by keyboard ----
    // A click on the tab gives it the focus; Tab goes to Open General, then
    // to Copy diagnostics.
    click(&tab(&ui, "App details"));
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    engine.fail_next("The log could not be read.");
    press(&ui, Key::Return);
    pump(&main);
    assert!(says(&ui, "The log could not be read."));
    assert!(with_role(&ui, "Copy diagnostics", AccessibleRole::Button).is_some());
    // Space copies again and the line goes.
    press(&ui, " ");
    pump(&main);
    assert!(!says(&ui, "The log could not be read."));
    let copies = engine
        .calls()
        .iter()
        .filter(|c| c.starts_with("copy "))
        .count();
    assert_eq!(copies, 2, "{:?}", engine.calls());

    // ---- the Slint attribution: the next Tab stop, Enter opens slint.dev;
    // a click too ----
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    let opened = |url: &str| {
        engine
            .calls()
            .iter()
            .filter(|c| **c == format!("open {url}"))
            .count()
    };
    assert_eq!(opened(SLINT_URL), 1, "{:?}", engine.calls());
    click(&button(&ui, "Made with Slint"));
    pump(&main);
    assert_eq!(opened(SLINT_URL), 2);
    // Shift+Tab back to Copy diagnostics, again to Open General: Enter
    // opens General.
    shift_tab(&ui);
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(ui.get_page_title(), "General");
    assert!(
        main.about().is_none(),
        "the page's state goes with the page"
    );

    // ---- Open General by mouse; the page opens fresh ----
    main.navigate(Page::About);
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Details);
    click(&button(&ui, "Open General"));
    pump(&main);
    assert_eq!(ui.get_page_title(), "General");

    // ---- the tabs: by mouse, and the arrow keys from the open one ----
    fresh(&main);
    click(&tab(&ui, "Setup"));
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Setup);
    assert!(says(&ui, "Three steps and you're dictating."));
    press(&ui, Key::LeftArrow);
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Features);
    assert_eq!(
        tab(&ui, "What Scribe does").accessible_checked(),
        Some(true)
    );
    for feature in [
        "Dictate anywhere",
        "Runs on your computer",
        "Paste it again",
        "Quick notes",
        "Searchable history",
        "Your words",
    ] {
        assert!(
            with_role(&ui, feature, AccessibleRole::ListItem).is_some(),
            "{feature}"
        );
    }
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Details, "the arrows go round");

    // ---- Setup's three buttons, by mouse and then by keyboard, each from
    // a fresh page opened from the sidebar, as the Windows proof does them:
    // About left and opened again by clicks, a click on the Setup tab, then
    // Tab to the button (Slint's own focus asserted on it) and Enter ----
    let by_sidebar = |main: &MainWindow| {
        click(&tab(&ui, "Home"));
        pump(main);
        click(&tab(&ui, "About"));
        pump(main);
    };
    for (tabs, name, page) in [
        (1, "Open Models and language", "Models & language"),
        (2, "Open Microphone", "Microphone"),
        (3, "Open Hotkeys", "Hotkeys"),
    ] {
        by_sidebar(&main);
        click(&tab(&ui, "Setup"));
        pump(&main);
        click(&button(&ui, name));
        pump(&main);
        assert_eq!(ui.get_page_title(), page, "{name}");
        by_sidebar(&main);
        click(&tab(&ui, "Setup"));
        pump(&main);
        for _ in 0..tabs {
            press(&ui, Key::Tab);
        }
        let at = button(&ui, name).absolute_position();
        let report = main.focus_report();
        let focus = report
            .lines()
            .find_map(|l| l.strip_prefix("focus: "))
            .unwrap_or_default();
        let xy: Vec<f32> = focus
            .split([',', ' '])
            .take(2)
            .filter_map(|n| n.parse().ok())
            .collect();
        assert!(
            xy.len() == 2 && (xy[0] - at.x).abs() < 1.0 && (xy[1] - at.y).abs() < 1.0,
            "{tabs} Tabs from Setup: Slint's focus is {focus}, {name} is at {at:?}"
        );
        // Enter's press opens the page; its release comes on a later turn
        // of the event loop, to the page opened, as on Windows.
        let enter: slint::SharedString = Key::Return.into();
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: enter.clone(),
        });
        pump(&main);
        assert_eq!(ui.get_page_title(), page, "{tabs} Tabs from Setup");
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: enter });
        pump(&main);
        assert!(main.focus_report().contains(&format!("page: {page}")));
    }

    // ---- Release notes: every release, the running one marked ----
    fresh(&main);
    click(&tab(&ui, "Release notes"));
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Releases);
    assert!(with_role(&ui, "Release notes", AccessibleRole::List).is_some());
    // A row per release heading and per line of notes: the invented
    // changelog's four releases all fit, so every heading is built, each a
    // list item, and every line under it.
    assert_eq!(
        ElementHandle::find_by_element_type_name(&ui, "ReleaseHead").count(),
        4
    );
    assert!(
        ElementHandle::find_by_element_type_name(&ui, "ReleaseHead")
            .all(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
    );
    {
        use slint::Model as _;
        let rows = ui.global::<scribe_native::ui::AboutData>().get_rows();
        assert_eq!(
            ElementHandle::find_by_element_type_name(&ui, "ReleaseRow").count(),
            rows.row_count(),
            "every row of the invented changelog is in view"
        );
        assert_eq!(
            (0..rows.row_count())
                .filter(|r| rows.row_data(*r).is_some_and(|row| row.head))
                .count(),
            4
        );
    }
    let first = with_role(&ui, "0.9.0, Nov 20, 2026", AccessibleRole::ListItem)
        .expect("the newest release, dated");
    assert!(
        first
            .accessible_description()
            .unwrap()
            .starts_with("Dictating into a terminal keeps the cursor where it was.")
    );
    assert!(
        with_role(
            &ui,
            "0.8.0, Nov 3, 2026, Installed",
            AccessibleRole::ListItem
        )
        .is_some(),
        "the running version is marked"
    );
    assert!(says(&ui, "Installed"));
    // The notes' inline marks and link (the update screens' rich notes).
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "links")
            .next()
            .is_some(),
        "the link in 0.9.0's notes"
    );
    // "Releases on GitHub" by mouse, then by keyboard: from the tab, Tab
    // reaches the notes' one link, then the button (four releases fit, so
    // the list is no stop).
    click(&button(&ui, "Releases on GitHub"));
    pump(&main);
    assert_eq!(opened(RELEASES_URL), 1);
    click(&tab(&ui, "Release notes"));
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(opened(RELEASES_URL), 2, "{:?}", engine.calls());

    // ---- the "What's new" line's "See what changed" lands on the notes,
    // also when About is open on another tab ----
    main.navigate(Page::Home);
    pump(&main);
    // Left, the page lets its release list go (every release's lines,
    // words and characters), and opened again it draws the list anew.
    let releases = || {
        use slint::Model as _;
        ui.global::<scribe_native::ui::AboutData>()
            .get_rows()
            .row_count()
    };
    assert_eq!(releases(), 0, "the release list outlived the page");
    ui.global::<scribe_native::ui::FrameSlots>()
        .invoke_open_about();
    pump(&main);
    assert_eq!(ui.get_page_title(), "About");
    assert_eq!(open_tab(&main), Tab::Releases);
    assert!(releases() > 0, "the release list was not drawn again");
    click(&tab(&ui, "Setup"));
    pump(&main);
    assert_eq!(releases(), 0, "the release list outlived its tab");
    ui.global::<scribe_native::ui::FrameSlots>()
        .invoke_open_about();
    pump(&main);
    assert_eq!(open_tab(&main), Tab::Releases);
    assert!(releases() > 0, "the release list was not drawn again");
    // The sidebar's About afterwards opens App details, as today's.
    fresh(&main);
    assert_eq!(open_tab(&main), Tab::Details);

    // ---- the bundled changelog: the list scrolls by the keys and the
    // wheel (a release out of view is not in the accessibility tree) ----
    main.use_about(Arc::new(FixtureAbout::new(None)));
    fresh(&main);
    click(&tab(&ui, "Release notes"));
    pump(&main);
    let oldest = |ui: &Ui| {
        ElementHandle::find_by_element_type_name(ui, "ReleaseHead")
            .filter_map(|e| e.accessible_label())
            .any(|l| l.starts_with("0.3.0"))
    };
    // The proofs' changelog is the frozen one (0.20.0 newest); the real
    // one is checked at the end.
    let newest_of = |changelog: &str| {
        changelog
            .lines()
            .find_map(|l| l.strip_prefix("## "))
            .and_then(|h| h.split_whitespace().next())
            .expect("the changelog has a release heading")
            .to_string()
    };
    let newest_version = newest_of(fixtures::FROZEN_CHANGELOG);
    assert_eq!(newest_version, "0.20.0");
    let shows = |ui: &Ui, version: &str| {
        ElementHandle::find_by_element_type_name(ui, "ReleaseHead")
            .filter_map(|e| e.accessible_label())
            .any(|l| l.starts_with(version))
    };
    let newest = |ui: &Ui| shows(ui, newest_version.as_str());
    assert!(newest(&ui) && !oldest(&ui), "the list opens at the top");
    press(&ui, Key::Tab);
    press(&ui, Key::End);
    pump(&main);
    assert!(oldest(&ui) && !newest(&ui), "End scrolls to the oldest");
    press(&ui, Key::Home);
    pump(&main);
    assert!(newest(&ui), "Home back to the newest");
    let list = with_role(&ui, "Release notes", AccessibleRole::List).expect("the release list");
    for _ in 0..400 {
        list.scroll(0.0, -400.0);
    }
    pump(&main);
    assert!(oldest(&ui), "the wheel scrolls to the oldest");
    assert_eq!(fixtures::VERSION, "0.8.0");

    // ---- the changelog the app really bundles still parses, and its
    // newest release shows at the top of the list (a broken changelog is
    // caught here, not in the proofs, which draw the frozen one) ----
    let bundled = scribe_native::pages::about::engine::BUNDLED_CHANGELOG;
    let releases = scribe_native::pages::about::model::release_history(bundled);
    let bundled_newest = newest_of(bundled);
    assert!(!releases.is_empty(), "the bundled changelog has releases");
    assert_eq!(releases[0].version, bundled_newest);
    main.use_about(Arc::new(FixtureAbout::bundled()));
    fresh(&main);
    click(&tab(&ui, "Release notes"));
    pump(&main);
    assert!(
        shows(&ui, &bundled_newest),
        "the bundled changelog's newest release, {bundled_newest}, shows"
    );

    // ---- the window closes: the page's state goes ----
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.about().is_none());
}
