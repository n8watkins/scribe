use std::sync::{Arc, Mutex};

use scribe_core::{error::CommandError, events::CoreEvent, settings::AppSettings};

use super::engine::{GeneralEngine, GeneralSettings, Switch};
use super::fixtures::FixtureGeneral;
use super::model::GeneralModel;
use super::{GeneralController, WeakGeneral};
use crate::pages::settings_sync::pause::{Pause, stopped};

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
    model.follow(GeneralSettings {
        developer: true,
        ..GeneralSettings::default()
    });
    assert_eq!(model.settings.sounds, !before);
    // The engine announces the save (after the other window's) before it
    // answers; the answer is shown when nothing was announced meanwhile.
    let stored = model.settings;
    let mut announced = stored;
    announced.developer = true;
    model.follow(announced);
    assert_eq!(model.settings.sounds, !before);
    model.saved(flip, Ok(stored));
    assert!(!model.saving);
    assert_eq!(model.settings, announced, "the last event heard is stored");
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
    model.loaded(GeneralSettings::default(), model.heard());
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

/// An engine that stores in memory and announces every save to the page,
/// as the real engine does (in the order of the saves), and can stop once
/// after a read or a save, with its answer made.
#[derive(Default)]
struct Announcing {
    settings: Mutex<AppSettings>,
    page: Mutex<Option<WeakGeneral>>,
    after_read: Pause,
    after_set: Pause,
    /// The next save is refused, storing and announcing nothing.
    refuse_next: Mutex<bool>,
}

impl Announcing {
    fn page() -> (Arc<Announcing>, GeneralController) {
        let engine = Arc::new(Announcing::default());
        let page = GeneralController::new(engine.clone());
        *engine.page.lock().unwrap() = Some(page.downgrade());
        (engine, page)
    }

    /// A save, this page's or another window's (the tray's "Launch at
    /// startup"): stored and announced.
    fn save(&self, switch: Switch, on: bool) -> GeneralSettings {
        let mut settings = self.settings.lock().unwrap();
        let mut patch = serde_json::Map::new();
        patch.insert(switch.key().into(), on.into());
        *settings = scribe_core::settings_store::merge_patch(&settings, &patch).unwrap();
        let open = self.page.lock().unwrap().as_ref().and_then(|p| p.upgrade());
        if let Some(page) = open {
            page.on_event(&CoreEvent::SettingsChanged(settings.clone()));
        }
        GeneralSettings::from_settings(&settings)
    }

    fn stored(&self) -> GeneralSettings {
        GeneralSettings::from_settings(&self.settings.lock().unwrap())
    }
}

impl GeneralEngine for Announcing {
    fn settings(&self) -> Result<GeneralSettings, CommandError> {
        let read = self.stored();
        self.after_read.here();
        Ok(read)
    }
    fn set(&self, switch: Switch, on: bool) -> Result<GeneralSettings, CommandError> {
        if std::mem::take(&mut *self.refuse_next.lock().unwrap()) {
            return Err(CommandError::new("db", "The settings could not be saved."));
        }
        let answer = self.save(switch, on);
        self.after_set.here();
        Ok(answer)
    }
}

/// The page's read (it opened, or Refresh) made before the tray's "Launch
/// at startup" was saved must not undo it when it comes back after.
#[test]
fn a_late_read_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    let (stop, go) = engine.after_read.arm();
    let before = engine.stored().launch_at_startup;
    page.start();
    stopped(&stop);
    engine.save(Switch::LaunchAtStartup, !before);
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.launch_at_startup, !before);
}

/// A switch saved here while the tray saves "Launch at startup": the
/// switch's answer was made before, so the tray's change is shown.
#[test]
fn a_saves_older_answer_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_set.arm();
    let before = engine.stored().launch_at_startup;
    page.flip(Switch::Sounds, !engine.stored().sounds);
    stopped(&stop);
    engine.save(Switch::LaunchAtStartup, !before);
    go.send(()).unwrap();
    page.wait_idle();
    assert!(!page.model().saving);
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.launch_at_startup, !before);
}

/// A flip made before the page's first read lands drops that read; when
/// the save is refused and no event came, the page reads again rather than
/// keep showing the defaults.
#[test]
fn a_refused_save_reads_again_when_it_dropped_the_first_read() {
    let (engine, page) = Announcing::page();
    let developer = !GeneralSettings::default().developer;
    engine.settings.lock().unwrap().developer_settings_enabled = developer;
    let (stop, go) = engine.after_read.arm();
    page.start();
    stopped(&stop);
    *engine.refuse_next.lock().unwrap() = true;
    page.flip(Switch::Sounds, !page.model().settings.sounds);
    go.send(()).unwrap();
    page.wait_idle();
    page.wait_idle();
    assert!(page.model().error.is_some());
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.developer, developer);
}
