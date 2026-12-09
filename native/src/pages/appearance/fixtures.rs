//! A fixture engine for the Appearance page's proofs and tests: settings
//! kept in memory, never the real ones. A proof run (`--frame-proof`) gets
//! it instead of the real engine; every command it hears is written, one
//! per line, to its journal (`appearance-calls.txt` in the data folder), so
//! a proof can tell that a control reached the engine.
//!
//! As the real engine does, a save is announced as `SettingsChanged`
//! through the host's own event path (`emit`, which the window hands it:
//! the shell's state), so the window repaints in the theme picked, as it
//! does for the real engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use scribe_core::{
    error::CommandError,
    events::CoreEvent,
    settings::{AppSettings, CustomTheme},
    settings_store,
};

use super::engine::{AppearanceEngine, AppearanceSettings, Change};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Emit = Arc<dyn Fn(&CoreEvent) + Send + Sync>;

pub struct FixtureAppearance {
    settings: Mutex<AppSettings>,
    /// The next command fails with this message (a proof of the error
    /// lines).
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
    emit: Option<Emit>,
}

impl FixtureAppearance {
    /// The engine's default settings: Midnight, the default custom colors
    /// and pill colors.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(AppSettings::default()),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
            emit: None,
        }
    }

    /// Announces each save through `emit`, as the real engine's host does.
    pub fn with_emit(mut self, emit: impl Fn(&CoreEvent) + Send + Sync + 'static) -> Self {
        self.emit = Some(Arc::new(emit));
        self
    }

    pub fn stored(&self) -> AppSettings {
        lock(&self.settings).clone()
    }

    pub fn set_settings(&self, settings: AppSettings) {
        *lock(&self.settings) = settings;
    }

    /// The stored custom colors (a proof's look, beside today's in the
    /// same colors).
    pub fn set_custom(&self, custom: CustomTheme) {
        lock(&self.settings).custom_theme = custom;
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture appearance engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture appearance engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }

    /// Another window's save: `settings` stored and announced, as the
    /// engine stores and announces every save.
    pub fn save_elsewhere(&self, settings: AppSettings) {
        let mut stored = lock(&self.settings);
        *stored = settings;
        self.announce(&stored);
    }

    /// Announces `settings`. Called with the settings held, as the real
    /// engine emits under its settings write lock: the announcements come
    /// in the order of the saves, so the last one heard is what is stored.
    fn announce(&self, settings: &AppSettings) {
        if let Some(emit) = &self.emit {
            emit(&CoreEvent::SettingsChanged(settings.clone()));
        }
    }
}

impl AppearanceEngine for FixtureAppearance {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        self.record("settings".into())?;
        Ok(AppearanceSettings::from_settings(&self.stored()))
    }

    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        // As the real engine: the patch is made from the stored settings,
        // which stay held until the save is announced.
        let mut settings = lock(&self.settings);
        let merged = settings_store::merge_patch(&settings, &change.patch(&settings))?;
        // The journal names a custom color save by all five colors it
        // stores, as the proofs read it.
        let call = match change {
            Change::Custom(..) => {
                let c = &merged.custom_theme;
                format!(
                    "set customTheme={} {} {} {} {}",
                    c.background, c.surface, c.accent, c.text, c.text_muted
                )
            }
            _ => format!("set {}", change.describe()),
        };
        self.record(call)?;
        *settings = merged.clone();
        self.announce(&settings);
        Ok(AppearanceSettings::from_settings(&merged))
    }

    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError> {
        self.record(format!("window-size {}x{}", size.0, size.1))?;
        let mut settings = lock(&self.settings);
        settings.window_width = Some(size.0 as i32);
        settings.window_height = Some(size.1 as i32);
        settings.window_size_logical = true;
        self.announce(&settings);
        Ok(())
    }
}
