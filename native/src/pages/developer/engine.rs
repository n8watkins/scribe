//! What the Developer page asks of the engine. Today's `DeveloperView`
//! (`app/src/views/Developer.tsx`) asks two things: whether this is Scribe
//! Dev (`getName()` containing "Dev"), which decides whether the "Developer
//! hotkeys" card shows, and `load_production_hotkey_defaults`
//! (`app/src-tauri/src/commands/hotkeys.rs`), whose body is the engine's
//! `hotkeys::store_default_set` with the production defaults. The native
//! page also asks whether this copy takes global hotkeys at all (the shell's
//! `--hotkeys`), which today's app always does. The "Window resolution"
//! card reads the window's own size and asks the engine nothing.
//!
//! [`CoreDeveloper`] is the real engine; a proof run gets the fixture engine
//! (`fixtures::FixtureDeveloper`) and the tests their own.

use scribe_core::{core::Core, error::CommandError, settings::AppSettings};

/// The engine's commands behind the page. Every call may block; the page
/// runs them on a thread of its own (`DeveloperController`).
pub trait DeveloperEngine: Send + Sync + 'static {
    /// Whether this build is Scribe Dev (today's `isDevFlavor`).
    fn dev_flavor(&self) -> bool;
    /// Whether this copy registers global hotkeys (`Host::hotkeys_enabled`).
    fn hotkeys_enabled(&self) -> bool;
    /// `load_production_hotkey_defaults`: the production binds in place of
    /// the stored ones, saved. The answer is how many binds with a key could
    /// not be registered: none in a copy that takes no global hotkeys, which
    /// registers nothing on purpose (otherwise every keyed bind would count).
    fn load_production_defaults(&self) -> Result<usize, CommandError>;
}

/// The real engine's answers.
pub struct CoreDeveloper(pub Core);

impl DeveloperEngine for CoreDeveloper {
    fn dev_flavor(&self) -> bool {
        self.0.flavor().is_dev()
    }

    fn hotkeys_enabled(&self) -> bool {
        self.0.host().hotkeys_enabled()
    }

    fn load_production_defaults(&self) -> Result<usize, CommandError> {
        let status =
            scribe_core::hotkeys::store_default_set(&self.0, AppSettings::default().hotkeys)?;
        if !self.hotkeys_enabled() {
            return Ok(0);
        }
        Ok(status
            .bindings
            .iter()
            .filter(|binding| {
                binding.disabled_reason.is_none()
                    && !binding.shortcut.is_empty()
                    && !binding.registered
            })
            .count())
    }
}
