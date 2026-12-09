//! A fixture engine for the Developer page's proofs and tests: no real
//! hotkeys and no real settings. A proof run (`--frame-proof`) gets it
//! instead of the real engine; every command it hears is written, one per
//! line, to its journal (`developer-calls.txt` in the data folder), so a
//! proof can tell that the button reached the engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use scribe_core::error::CommandError;

use super::engine::DeveloperEngine;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct FixtureDeveloper {
    dev: AtomicBool,
    hotkeys: AtomicBool,
    /// How many binds the next loads leave unregistered.
    unregistered: AtomicUsize,
    /// The next load fails with this message.
    fail_next: Mutex<Option<String>>,
    /// While set, a load waits until [`Self::release`] (a test of the busy
    /// button, or of a load that outlives the page).
    held: Mutex<bool>,
    released: Condvar,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureDeveloper {
    /// A Scribe Dev build, as the native shell's own default flavor.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            dev: AtomicBool::new(true),
            hotkeys: AtomicBool::new(true),
            unregistered: AtomicUsize::new(0),
            fail_next: Mutex::new(None),
            held: Mutex::new(false),
            released: Condvar::new(),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    /// Whether the build is Scribe Dev, from the page's next opening on.
    pub fn set_dev(&self, dev: bool) {
        self.dev.store(dev, Ordering::SeqCst);
    }

    /// Whether this copy takes global hotkeys, from the page's next opening
    /// on.
    pub fn set_hotkeys(&self, enabled: bool) {
        self.hotkeys.store(enabled, Ordering::SeqCst);
    }

    /// Loads leave `count` binds unregistered.
    pub fn set_unregistered(&self, count: usize) {
        self.unregistered.store(count, Ordering::SeqCst);
    }

    /// The next load fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    /// Loads wait until [`Self::release`].
    pub fn hold(&self) {
        *lock(&self.held) = true;
    }

    pub fn release(&self) {
        *lock(&self.held) = false;
        self.released.notify_all();
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: &str) {
        log::info!("Fixture developer engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture developer engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call.to_string());
    }
}

impl DeveloperEngine for FixtureDeveloper {
    fn dev_flavor(&self) -> bool {
        self.record("flavor");
        self.dev.load(Ordering::SeqCst)
    }

    fn hotkeys_enabled(&self) -> bool {
        self.record("hotkeys enabled");
        self.hotkeys.load(Ordering::SeqCst)
    }

    fn load_production_defaults(&self) -> Result<usize, CommandError> {
        let mut held = lock(&self.held);
        while *held {
            held = self
                .released
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(held);
        self.record("load production defaults");
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(self.unregistered.load(Ordering::SeqCst)),
        }
    }
}
