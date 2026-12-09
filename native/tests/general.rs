//! The General page in the main window on Slint's headless platform, on the
//! fixture engines: each of the "App" card's six switches through the
//! accessibility tree reaches the engine with the right setting, a refused
//! save puts the switch back and shows the error line with Refresh, the
//! engine's settings events move the switches, the "Updates" card's buttons
//! and switches reach the update engine, and the page's state goes when the
//! page closes. One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{events::CoreEvent, settings::AppSettings};
use scribe_native::{
    nav::Page,
    pages::general::{engine::Switch, fixtures::FixtureGeneral},
    state::ShellState,
    update_view::{
        UpdateScreens,
        fixtures::{self, FixtureEngine},
    },
    window::MainWindow,
};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.general() {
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

fn switch(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Switch).unwrap_or_else(|| panic!("the {label} switch"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

/// Waits for a call the update engine makes on a thread of its own.
fn heard(engine: &FixtureEngine, call: &str) -> bool {
    for _ in 0..200 {
        if engine.calls().iter().any(|c| c == call) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn the_general_page_works_on_the_fixture_engines() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureGeneral::new(None));
    main.use_general(engine.clone());
    let updates = Arc::new(FixtureEngine::new(None));
    let screens = UpdateScreens::new(updates.clone());
    main.attach_updates(screens.clone());
    screens.load();
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.general().is_none(),
        "no page state before General opens"
    );
    main.navigate(Page::General);
    pump(&main);
    assert!(main.general().is_some());
    assert_eq!(ui.get_page_title(), "General");
    assert!(engine.calls().contains(&"settings".to_string()));

    // ---- the two cards ----
    for card in ["App", "Updates"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    // Each setting is a named group with its description.
    let row = with_role(&ui, "Launch at startup", AccessibleRole::Groupbox).unwrap();
    assert_eq!(
        row.accessible_description().as_deref(),
        Some(
            "Start Scribe in the tray when you sign in to Windows. Also in the tray menu and in Windows Settings > Apps > Startup."
        )
    );

    // ---- each switch reaches the engine with its own setting ----
    for s in Switch::ALL {
        let before = engine.stored().get(s);
        let control = switch(&ui, s.label());
        assert_eq!(
            control.accessible_checked(),
            Some(before),
            "{s:?} shows the stored value"
        );
        control.invoke_accessible_default_action();
        pump(&main);
        let call = format!("set {}={}", s.key(), !before);
        assert!(engine.calls().contains(&call), "{call}");
        assert_eq!(engine.stored().get(s), !before);
        assert_eq!(
            switch(&ui, s.label()).accessible_checked(),
            Some(!before),
            "{s:?} shows the saved value"
        );
    }
    assert!(
        with_role(&ui, "Refresh", AccessibleRole::Button).is_none(),
        "no error line while every save worked"
    );

    // ---- a refused save: the switch goes back, the error line says why ----
    let stored = engine.stored().launch_at_startup;
    engine.fail_next("Could not change launch at startup.");
    switch(&ui, "Launch at startup").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        switch(&ui, "Launch at startup").accessible_checked(),
        Some(stored),
        "the refused switch is back"
    );
    assert!(says(&ui, "Could not change launch at startup."));
    let refresh = with_role(&ui, "Refresh", AccessibleRole::Button).expect("Refresh");
    let reads = |e: &FixtureGeneral| e.calls().iter().filter(|c| *c == "settings").count();
    let before = reads(&engine);
    refresh.invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        reads(&engine),
        before + 1,
        "Refresh reads the settings again"
    );
    // The next save clears the line.
    switch(&ui, "Sounds").invoke_accessible_default_action();
    pump(&main);
    assert!(!says(&ui, "Could not change launch at startup."));

    // ---- the engine's settings events move the switches ----
    let settings = AppSettings {
        notifications_enabled: !engine.stored().notifications,
        ..AppSettings::default()
    };
    let expected = settings.notifications_enabled;
    main.general()
        .unwrap()
        .on_event(&CoreEvent::SettingsChanged(settings));
    pump(&main);
    assert_eq!(
        switch(&ui, "Notifications").accessible_checked(),
        Some(expected)
    );

    // ---- the Updates card reaches the update engine ----
    // An update on offer: its install button.
    let snapshot = fixtures::engine_state("available").expect("available");
    updates.set_snapshot(snapshot.clone());
    screens.on_event(&CoreEvent::UpdateState(snapshot));
    pump(&main);
    ElementHandle::find_by_accessible_label(&ui, "Install v0.20.0")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("the install button")
        .invoke_accessible_default_action();
    assert!(heard(&updates, "install"), "{:?}", updates.calls());
    with_role(&ui, "Check for updates", AccessibleRole::Button)
        .expect("Check for updates")
        .invoke_accessible_default_action();
    assert!(heard(&updates, "check"));
    with_role(&ui, "View releases", AccessibleRole::Button)
        .expect("View releases")
        .invoke_accessible_default_action();
    assert!(
        heard(
            &updates,
            "open https://github.com/n8watkins/scribe/releases"
        ),
        "{:?}",
        updates.calls()
    );
    let auto = switch(&ui, "Automatically check for updates");
    let was = auto.accessible_checked().unwrap();
    auto.invoke_accessible_default_action();
    assert!(
        heard(&updates, &format!("set autoUpdateCheckEnabled {}", !was)),
        "{:?}",
        updates.calls()
    );

    // ---- the page's state goes with the page ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.general().is_none());
    assert!(with_role(&ui, "Launch at startup", AccessibleRole::Switch).is_none());
    main.navigate(Page::General);
    pump(&main);
    assert!(main.general().is_some());
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.general().is_none());

    // ---- notes with a link: the box is no Tab stop of its own, as a
    // scrolling region holding a link is not in the browser ----
    let mut offer = scribe_native::update_view::UpdateModel::new();
    offer.set_snapshot(fixtures::engine_state("available").expect("available"));
    assert!(
        scribe_native::update_view::panel_state(&offer.panel()).notes_links > 0,
        "the fixture's notes hold a link (\"release\")"
    );

    // ---- a proof run's requests (`--frame-proof`, scripts/general.ps1) ----
    let dir = tempfile::tempdir().unwrap();
    let proof = MainWindow::new(true, Arc::new(ShellState::new()), Some(dir.path().into()));
    proof.open_without_focus().unwrap();
    let ui = proof.window().unwrap();
    proof.navigate(Page::General);
    pump(&proof);
    let request = |line: &str| {
        std::fs::write(dir.path().join(scribe_native::window::REQUEST_FILE), line).unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(250));
        slint::platform::update_timers_and_animations();
        pump(&proof);
    };
    request("general-fail The settings file is busy.");
    request("general-flip launchAtStartup on");
    assert!(says(&ui, "The settings file is busy."));
    assert_eq!(
        switch(&ui, "Launch at startup").accessible_checked(),
        Some(false),
        "the refused switch is back"
    );
    let journal =
        std::fs::read_to_string(dir.path().join(scribe_native::window::GENERAL_CALLS_FILE))
            .unwrap();
    assert_eq!(
        journal.lines().collect::<Vec<_>>(),
        ["settings", "set launchAtStartup=true"]
    );
    proof.close();
    pump(&proof);
}
