//! The GitHub backup page in the main window on Slint's headless platform,
//! on the fixture engine (no GitHub, no credential store): the cards by
//! account state, the sign-in by mouse with its code and Cancel, the
//! repository field saved when it loses the focus, the switches, Connect,
//! Cancel, Disconnect, "Sync now" and Refresh by keyboard (Tab and
//! Shift+Tab in today's order, Space and Enter, and where the focus goes
//! when a button turns off or is replaced),
//! a refused save put back with its reason, a sign-in that goes on while
//! the page is closed, and a typed draft and the page's state gone when the
//! page closes. One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::github_backup::fixtures::{self, Account, FixtureGitHubBackup},
    state::ShellState,
    ui::GitHubBackupData,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's threads finish, then runs what they queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.github_backup() {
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

/// Runs what the page's threads queued for the interface thread, without
/// waiting for them (one of them is held).
fn spin(main: &MainWindow) {
    let _ = main;
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

/// How a screen reader is told of the text `label` when it appears: by
/// the live one, where the words show in more than one place (a failed
/// backup's message is also in Backup status, which is not live, as
/// today's `.sync-persisted-error`).
fn live(ui: &Ui, label: &str) -> Option<AccessibleLiveness> {
    ElementHandle::find_by_accessible_label(ui, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Text))
        .find_map(|e| e.accessible_live_region())
}

fn says_button(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::Button).is_some()
}

fn count(engine: &FixtureGitHubBackup, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

/// Pumps until `done` holds, for 10 seconds at most.
fn pump_until(main: &MainWindow, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        pump(main);
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
    }
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn switch(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Switch).unwrap_or_else(|| panic!("the {label} switch"))
}

fn field(ui: &Ui) -> ElementHandle {
    with_role(ui, "GitHub repository", AccessibleRole::TextInput).expect("the repository field")
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// Shift held, Shift+Tab ("\u{10}"), then Tab, as winit sends it.
fn shift_tab(ui: &Ui) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(ui, Key::Backtab);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}

fn sets(engine: &FixtureGitHubBackup) -> Vec<String> {
    engine
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("set "))
        .collect()
}

#[test]
fn the_github_backup_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    main.set_github_backup_zone(chrono::FixedOffset::east_opt(0).unwrap());
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    engine.set_account(Account::Unconfigured);
    main.use_github_backup(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(
        main.github_backup().is_none(),
        "no page state before it opens"
    );

    // ---- a build that cannot connect ----
    main.navigate(Page::GitHubBackup);
    pump(&main);
    assert!(main.github_backup().is_some());
    assert_eq!(ui.get_page_title(), "GitHub backup");
    assert!(with_role(&ui, "Connection", AccessibleRole::Groupbox).is_some());
    assert!(says(&ui, "This build isn't configured for GitHub sync."));
    assert!(says(&ui, "Unavailable"));
    assert!(with_role(&ui, "Connect GitHub", AccessibleRole::Button).is_none());
    assert!(with_role(&ui, "What to back up", AccessibleRole::Groupbox).is_none());

    // ---- not connected: sign in by mouse, the code, then Cancel ----
    main.navigate(Page::Home);
    pump(&main);
    engine.set_account(Account::Disconnected);
    main.navigate(Page::GitHubBackup);
    pump(&main);
    assert!(says(&ui, "Not connected"));
    assert!(with_role(&ui, "What to back up", AccessibleRole::Groupbox).is_none());
    click(&button(&ui, "Connect GitHub"));
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    assert!(says(
        &ui,
        "Go to https://github.com/login/device and enter this code:"
    ));
    assert!(says(&ui, "Waiting for authorization…"));
    // Nothing on the page carries the device code.
    assert!(ElementHandle::find_by_accessible_label(&ui, "invented-device-code-1").count() == 0);
    // A click hands no focus on: Cancel has none, so Space does nothing.
    press(&ui, " ");
    pump(&main);
    assert!(says(&ui, fixtures::USER_CODE), "a click left no focus");
    click(&button(&ui, "Cancel"));
    pump(&main);
    assert!(says(&ui, "GitHub sign-in canceled."));
    assert!(!says(&ui, fixtures::USER_CODE));
    assert!(with_role(&ui, "Connect GitHub", AccessibleRole::Button).is_some());
    assert_eq!(count(&engine, "cancel-sign-in"), 1, "the engine heard it");
    assert_eq!(engine.account(), Account::Disconnected, "nothing stored");

    // ---- keyboard: Connect and Cancel, the focus going with them ----
    // Shift+Tab from nowhere: the window's last control, Connect GitHub.
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    assert_eq!(count(&engine, "start-sign-in"), 2, "Enter connected");
    // Connect went; Cancel, in its place, has the focus: Space cancels.
    press(&ui, " ");
    pump(&main);
    assert!(says(&ui, "GitHub sign-in canceled."));
    assert_eq!(count(&engine, "cancel-sign-in"), 2, "Space canceled");
    // And Connect has it back: Enter connects, Enter cancels.
    press(&ui, Key::Return);
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    assert_eq!(count(&engine, "start-sign-in"), 3);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(count(&engine, "cancel-sign-in"), 3);
    assert!(with_role(&ui, "Connect GitHub", AccessibleRole::Button).is_some());
    assert_eq!(engine.account(), Account::Disconnected, "nothing stored");

    // ---- a sign-in is canceled when the page closes ----
    click(&button(&ui, "Connect GitHub"));
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    let cancels = count(&engine, "cancel-sign-in");
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.github_backup().is_none());
    assert_eq!(
        count(&engine, "cancel-sign-in"),
        cancels + 1,
        "leaving the page canceled the waiting sign-in, once"
    );
    // The page's global outlives the page: it is emptied.
    let data = ui.global::<GitHubBackupData>();
    assert_eq!(
        (data.get_user_code().as_str(), data.get_account().as_str()),
        ("", ""),
        "the code and the account leave the window with the page"
    );
    // An authorization that comes afterwards stores nothing, and the page
    // opens again not waiting.
    engine.authorize();
    main.navigate(Page::GitHubBackup);
    pump(&main);
    assert_eq!(engine.account(), Account::Disconnected, "nothing stored");
    assert!(!says(&ui, fixtures::USER_CODE), "back, not waiting");
    assert!(with_role(&ui, "Connect GitHub", AccessibleRole::Button).is_some());
    // The sign-in that finishes with the page open connects it.
    click(&button(&ui, "Connect GitHub"));
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    engine.authorize();
    let network = main.github_backup_network();
    pump_until(&main, "the sign-in", || !network.busy());
    assert_eq!(engine.account(), Account::Connected);
    assert_eq!(engine.stored().login, fixtures::LOGIN, "the login is saved");
    // The account's repository and last backup, as if set before.
    engine.set_settings(fixtures::settings_of(Account::Connected));
    engine.set_activity(Some(fixtures::last_backup()));
    main.navigate(Page::Home);
    pump(&main);
    main.navigate(Page::GitHubBackup);
    pump(&main);
    assert!(says(&ui, "Connected"));
    assert!(says(&ui, fixtures::LOGIN));
    assert!(with_role(&ui, "Connected account", AccessibleRole::Groupbox).is_some());
    for card in ["What to back up", "Backup status"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert!(says(
        &ui,
        "Last backup attempt: Automatic: 5 items, 6 files on Dec 8, 2026, 2:38 PM"
    ));
    assert!(says(&ui, "Readiness: Ready to back up"));
    assert!(says(&ui, "Coverage: Notes only"));
    // The "More" link is named as today's (`aria-label`).
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "More about Repository").count() == 1,
        "the More link's name"
    );

    // ---- the repository: saved when the field loses the focus ----
    let repo = field(&ui);
    click(&repo);
    repo.set_accessible_value("alice/notes");
    pump(&main);
    assert!(sets(&engine).is_empty(), "not saved while typing");
    press(&ui, Key::Tab);
    pump(&main);
    assert_eq!(sets(&engine), ["set githubRepo=\"alice/notes\""]);
    assert_eq!(engine.stored().repo, "alice/notes");
    assert!(
        says(&ui, "Last backup attempt: Not run for this repository"),
        "another repository's attempt is not this one's"
    );

    // ---- keyboard: Tab order is today's ----
    // The field's Tab went to "Back up notes"; Space flips it.
    press(&ui, " ");
    pump(&main);
    assert!(!engine.stored().notes);
    assert!(says(&ui, "Coverage: Nothing selected"));
    assert!(says(
        &ui,
        "Choose at least one backup type to run a manual backup."
    ));
    assert_eq!(
        button(&ui, "Sync now").accessible_enabled(),
        Some(false),
        "nothing to back up"
    );
    // Tab: "Back up all transcripts"; Enter flips it.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(engine.stored().all_transcripts);
    assert!(says(&ui, "Coverage: Dictations only"));
    // Shift+Tab: back on "Back up notes"; Space turns it on again.
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert!(engine.stored().notes && engine.stored().all_transcripts);
    assert!(says(&ui, "Coverage: Notes and dictations"));
    // Shift+Tab again: the field, its text selected (as a browser's), so
    // typing replaces it.
    shift_tab(&ui);
    press(&ui, "x");
    assert_eq!(
        field(&ui).accessible_value().as_deref(),
        Some("x"),
        "Shift+Tab went back to the field"
    );
    field(&ui).set_accessible_value("alice/notes");
    // Three Tabs: the two switches, then "Sync now"; Enter presses it.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    // The backup is held: "Sync now" turns itself off ("Syncing…") while it
    // runs, so a second press does nothing.
    engine.hold_sync(true);
    press(&ui, Key::Return);
    let deadline = Instant::now() + Duration::from_secs(10);
    while count(&engine, "sync-now") < 1 || !says_button(&ui, "Syncing…") {
        assert!(Instant::now() < deadline, "the backup to start");
        spin(&main);
    }
    press(&ui, " ");
    press(&ui, Key::Return);
    spin(&main);
    assert_eq!(count(&engine, "sync-now"), 1, "off while it runs");
    engine.hold_sync(false);
    pump_until(&main, "the backup", || !network.busy());
    pump(&main);
    assert!(says(&ui, "Backed up 5 items into 6 files."));
    // On again, it still has the focus: Enter backs up again.
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(
        count(&engine, "sync-now"),
        2,
        "the focus stayed on Sync now"
    );
    assert!(says(&ui, "Backed up 5 items into 6 files."));
    // The result line is read out when it appears, as today's
    // `aria-live="polite"`.
    assert_eq!(
        live(&ui, "Backed up 5 items into 6 files."),
        Some(AccessibleLiveness::Polite)
    );
    assert!(says(
        &ui,
        "Last backup attempt: Manual: 5 items, 6 files on Dec 8, 2026, 2:40 PM"
    ));

    // ---- a failed backup says why, on the line and in Backup status ----
    engine.fail_next("GitHub returned 403 for alice/notes.");
    click(&button(&ui, "Sync now"));
    pump(&main);
    assert!(!says(&ui, "Backed up 5 items into 6 files."));
    assert!(says(&ui, "GitHub returned 403 for alice/notes."));
    // The error line at once, as today's `role="alert"`.
    assert_eq!(
        live(&ui, "GitHub returned 403 for alice/notes."),
        Some(AccessibleLiveness::Assertive)
    );

    // ---- a refused save puts the switch back and says why ----
    engine.fail_next("Could not save the GitHub settings.");
    let was = engine.stored().notes;
    click(&switch(&ui, "Back up notes"));
    pump(&main);
    assert_eq!(switch(&ui, "Back up notes").accessible_checked(), Some(was));
    assert!(says(&ui, "Could not save the GitHub settings."));
    assert_eq!(
        live(&ui, "Could not save the GitHub settings."),
        Some(AccessibleLiveness::Assertive),
        "the refused save is read out at once"
    );
    // Refresh by keyboard: Shift+Tab from the field, past the Repository
    // line's "More" and Disconnect (today's order), to the error line's
    // Refresh; Enter reads the settings again.
    click(&field(&ui));
    shift_tab(&ui);
    shift_tab(&ui);
    shift_tab(&ui);
    let before = count(&engine, "settings");
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(
        count(&engine, "settings"),
        before + 1,
        "Refresh reads the settings again"
    );
    // As today's (`App.tsx` `refresh`), reading again leaves the error line
    // and its Refresh in place, so the focus stays on it: Space reads again.
    // Only a save that goes through takes the line away, from another
    // control, which has the focus then.
    assert!(says(&ui, "Could not save the GitHub settings."));
    press(&ui, " ");
    pump(&main);
    assert_eq!(
        count(&engine, "settings"),
        before + 2,
        "Refresh kept the focus"
    );

    // ---- a typed draft goes with the page ----
    let repo = field(&ui);
    click(&repo);
    repo.set_accessible_value("draft/never-saved");
    pump(&main);
    let saves = sets(&engine).len();
    main.navigate(Page::Home);
    pump(&main);
    main.navigate(Page::GitHubBackup);
    pump(&main);
    assert_eq!(sets(&engine).len(), saves, "the draft was not saved");
    assert_eq!(
        field(&ui).accessible_value().as_deref(),
        Some("alice/notes"),
        "the field shows the stored repository again"
    );

    // ---- "More" by keyboard: Shift+Tab from the field, then Enter ----
    click(&field(&ui));
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "More about Repository").count() == 0,
        "More opened the rest of the line and went"
    );

    // ---- Disconnect, by keyboard: Shift+Tab from the field (More gone) ----
    click(&field(&ui));
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert!(says(&ui, "Not connected"));
    assert!(with_role(&ui, "What to back up", AccessibleRole::Groupbox).is_none());
    assert_eq!(engine.account(), Account::Disconnected);
    // Connect GitHub took Disconnect's place and its focus: Enter connects,
    // and Space cancels on the Cancel that followed.
    press(&ui, Key::Return);
    pump_until(&main, "the code", || says(&ui, fixtures::USER_CODE));
    press(&ui, " ");
    pump(&main);
    assert!(says(&ui, "GitHub sign-in canceled."));
    assert_eq!(engine.account(), Account::Disconnected);

    // ---- the page's state goes with the page and the window ----
    let weak = main.github_backup().expect("the page is open").downgrade();
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.github_backup().is_none());
    // Nothing keeps the closed page (and its job thread) alive.
    pump_until(&main, "the closed page is freed", || {
        weak.upgrade().is_none()
    });
    assert!(with_role(&ui, "Connect GitHub", AccessibleRole::Button).is_none());
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.github_backup().is_none());
}
