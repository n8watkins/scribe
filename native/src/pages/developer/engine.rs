//! What the Developer page asks of the engine. Today's `DeveloperView`
//! (`app/src/views/Developer.tsx`) asks two things: whether this is Scribe
//! Dev (`getName()` containing "Dev"), which decides whether the "Developer
//! hotkeys" card shows, and `load_production_hotkey_defaults`
//! (`app/src-tauri/src/commands/hotkeys.rs`), whose body is the engine's
//! `hotkeys::load_production_defaults`. The "Window resolution" card reads
//! the window's own size and asks the engine nothing.
//!
//! [`CoreDeveloper`] is the real engine; a proof run gets the fixture engine
//! (`fixtures::FixtureDeveloper`) and the tests their own.

use scribe_core::{core::Core, error::CommandError};

/// The engine's commands behind the page. Every call may block; the page
/// runs them on a thread of its own (`DeveloperController`).
pub trait DeveloperEngine: Send + Sync + 'static {
    /// Whether this build is Scribe Dev (today's `isDevFlavor`).
    fn dev_flavor(&self) -> bool;
    /// `load_production_hotkey_defaults`: the production binds in place of
    /// the stored ones, saved.
    fn load_production_defaults(&self) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreDeveloper(pub Core);

impl DeveloperEngine for CoreDeveloper {
    fn dev_flavor(&self) -> bool {
        self.0.flavor().is_dev()
    }

    fn load_production_defaults(&self) -> Result<(), CommandError> {
        scribe_core::hotkeys::load_production_defaults(&self.0).map(|_| ())
    }
}
