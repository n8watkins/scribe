//! A fixture engine for the General page's proofs and tests: settings kept
//! in memory, never the real ones. A proof run (`--frame-proof`) gets it
//! instead of the real engine; every command it hears is written, one per
//! line, to its journal (`general-calls.txt` in the data folder), so a proof
//! can tell that a switch reached the engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::error::CommandError;

use super::engine::{GeneralEngine, GeneralSettings, Switch};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct FixtureGeneral {
    settings: Mutex<GeneralSettings>,
    /// The next command fails with this message (a proof of the error
    /// line, or the native shell's refusal of "Launch at startup").
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureGeneral {
    /// Fixed values, the same on every system (the engine's own default for
    /// "Launch at startup" is on only on Windows): Launch at startup and
    /// Developer settings off, the other four on.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            settings: Mutex::new(GeneralSettings {
                launch_at_startup: false,
                minimize_to_tray: true,
                open_hides: true,
                notifications: true,
                sounds: true,
                developer: false,
            }),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    pub fn set_settings(&self, settings: GeneralSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> GeneralSettings {
        *lock(&self.settings)
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture general engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture general engine could not write {}: {error}",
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
}

impl GeneralEngine for FixtureGeneral {
    fn settings(&self) -> Result<GeneralSettings, CommandError> {
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn set(&self, switch: Switch, on: bool) -> Result<GeneralSettings, CommandError> {
        self.record(format!("set {}={on}", switch.key()))?;
        let mut settings = lock(&self.settings);
        settings.set(switch, on);
        Ok(*settings)
    }
}
