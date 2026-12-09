use std::sync::Arc;

use scribe_core::{error::CommandError, events::CoreEvent, settings::AppSettings};

use super::GeneralController;
use super::engine::{GeneralSettings, Switch};
use super::fixtures::FixtureGeneral;
use super::model::GeneralModel;

#[test]
fn every_switch_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge.
    for switch in Switch::ALL {
        let mut patch = serde_json::Map::new();
        patch.insert(switch.key().into(), true.into());
        let merged = scribe_core::settings_store::merge_patch(&AppSettings::default(), &patch)
            .unwrap_or_else(|e| panic!("{}: {}", switch.key(), e.message));
        assert!(
            GeneralSettings::from_settings(&merged).get(switch),
            "{switch:?}"
        );
    }
}

#[test]
fn a_flip_shows_at_once_and_waits_while_it_saves() {
    let mut model = GeneralModel::default();
    let before = model.settings.sounds;
    let flip = model.flip(Switch::Sounds, !before).expect("a save");
    assert_eq!(model.settings.sounds, !before);
    assert!(model.saving);
    // A second flip while one saves does nothing, as today's disabled
    // switches.
    assert!(
        model
            .flip(Switch::Notifications, !model.settings.notifications)
            .is_none()
    );
    // Another window's change does not undo the running save.
    model.follow(GeneralSettings::default());
    assert_eq!(model.settings.sounds, !before);
    let mut stored = model.settings;
    stored.developer = true;
    model.saved(flip, Ok(stored));
    assert!(!model.saving);
    assert_eq!(model.settings, stored);
    // The same value again asks nothing.
    assert!(model.flip(Switch::Sounds, !before).is_none());
}

#[test]
fn a_refused_save_puts_the_switch_back_and_says_why_until_the_next_save() {
    let mut model = GeneralModel::default();
    // The engine's default is on only on Windows.
    let before = model.settings.launch_at_startup;
    let flip = model.flip(Switch::LaunchAtStartup, !before).unwrap();
    model.saved(
        flip,
        Err(CommandError::new(
            "autostart_failed",
            "Could not add Scribe to startup.",
        )),
    );
    assert_eq!(model.settings.launch_at_startup, before);
    assert_eq!(
        model.error.as_deref(),
        crate::friendly_error::friendly_text("autostart_failed")
    );
    // Refresh keeps it (today's `refresh` leaves `saveError`).
    model.follow(GeneralSettings::default());
    assert!(model.error.is_some());
    // The next save clears it.
    model.flip(Switch::Sounds, !model.settings.sounds).unwrap();
    assert!(model.error.is_none());
}

#[test]
fn the_controller_saves_through_the_engine_and_follows_its_events() {
    let engine = Arc::new(FixtureGeneral::new(None));
    let page = GeneralController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    page.flip(Switch::Developer, true);
    page.wait_idle();
    assert!(page.model().settings.developer);
    assert!(engine.stored().developer);
    assert!(
        engine
            .calls()
            .contains(&"set developerSettingsEnabled=true".to_string())
    );

    engine.fail_next("The settings could not be saved.");
    page.flip(
        Switch::MinimizeToTray,
        !page.model().settings.minimize_to_tray,
    );
    page.wait_idle();
    assert_eq!(
        page.model().settings.minimize_to_tray,
        engine.stored().minimize_to_tray
    );
    assert_eq!(
        page.model().error.as_deref(),
        Some("The settings could not be saved.")
    );

    let settings = AppSettings {
        launch_at_startup: true,
        ..AppSettings::default()
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert!(page.model().settings.launch_at_startup);
}

#[test]
fn a_save_still_queued_when_the_page_goes_reaches_the_engine() {
    let engine = Arc::new(FixtureGeneral::new(None));
    let page = GeneralController::new(engine.clone());
    page.start();
    page.wait_idle();
    // The engine thread is held, so the save waits in the queue. The hold is
    // sent as is (not through `run`, which skips a job when the page has gone
    // before the thread reaches it), so it runs whenever the page goes.
    let (go, held) = std::sync::mpsc::channel::<()>();
    page.send(Box::new(move || {
        let _ = held.recv();
    }));
    page.flip(Switch::Developer, true);
    assert!(page.model().settings.developer, "shown as done at once");
    // The user leaves the page (or closes the window) before it ran.
    drop(page);
    go.send(()).unwrap();
    let saved = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        engine.stored().developer
    });
    assert!(saved, "the save was skipped: {:?}", engine.calls());
    assert!(
        engine
            .calls()
            .contains(&"set developerSettingsEnabled=true".to_string())
    );
}
