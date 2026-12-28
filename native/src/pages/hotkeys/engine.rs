//! What the Hotkeys page asks of the engine: today's `get_hotkey_status`,
//! `rebind_hotkey`, `set_hotkey_trigger` and `reset_hotkeys_to_defaults`
//! (`app/src-tauri/src/commands/hotkeys.rs`, whose bodies live in
//! `scribe_core::hotkeys`), the stored settings (which today's page is
//! given), and the release of the hotkeys while a new combination is
//! recorded (`scribe_core::hotkeys::suspend_for_capture`). [`CoreHotkeys`]
//! is the real engine; a proof run gets the fixture engine
//! (`fixtures::FixtureHotkeys`) and the tests their own.

use scribe_core::{
    core::Core,
    error::CommandError,
    hotkeys::{self, HotkeyAction, HotkeyRegistrationFailure, HotkeyStatus},
    settings::{AppSettings, TriggerEdge},
};

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`HotkeysController`).
pub trait HotkeysEngine: Send + Sync + 'static {
    /// The stored settings: the hotkeys (the rows shown when the status
    /// cannot be read), and what "Paste your voice" depends on.
    fn stored(&self) -> Result<AppSettings, CommandError>;
    /// `get_hotkey_status`.
    fn status(&self) -> Result<HotkeyStatus, CommandError>;
    /// `rebind_hotkey`: on a binding Windows refuses, the working shortcut
    /// is registered again and the refusal returned.
    fn rebind(&self, action: HotkeyAction, shortcut: &str) -> Result<HotkeyStatus, CommandError>;
    /// `set_hotkey_trigger`.
    fn set_trigger(
        &self,
        action: HotkeyAction,
        trigger: TriggerEdge,
    ) -> Result<HotkeyStatus, CommandError>;
    /// `reset_hotkeys_to_defaults`.
    fn reset(&self) -> Result<HotkeyStatus, CommandError>;
    /// Releases every hotkey while a new combination is recorded.
    fn suspend(&self);
    /// Registers them again, from the set the engine released (no database
    /// read); nothing when a rebind already did. The bindings that could not
    /// be registered again (another app took one meanwhile).
    fn resume(&self) -> Vec<HotkeyRegistrationFailure>;
    /// Whether this copy takes global hotkeys (`--hotkeys`); without them
    /// no row is registered, which is no failure.
    fn hotkeys_enabled(&self) -> bool;
}

/// The real engine's answers.
pub struct CoreHotkeys(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl HotkeysEngine for CoreHotkeys {
    fn stored(&self) -> Result<AppSettings, CommandError> {
        self.0.backend().db()?.get_settings()
    }

    fn status(&self) -> Result<HotkeyStatus, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        hotkeys::status(&self.0, &settings.hotkeys)
    }

    fn rebind(&self, action: HotkeyAction, shortcut: &str) -> Result<HotkeyStatus, CommandError> {
        hotkeys::rebind(&self.0, action, shortcut.to_string())
    }

    fn set_trigger(
        &self,
        action: HotkeyAction,
        trigger: TriggerEdge,
    ) -> Result<HotkeyStatus, CommandError> {
        hotkeys::set_trigger(&self.0, action, trigger)
    }

    fn reset(&self) -> Result<HotkeyStatus, CommandError> {
        hotkeys::reset_to_defaults(&self.0)
    }

    fn suspend(&self) {
        hotkeys::suspend_for_capture(&self.0);
    }

    fn resume(&self) -> Vec<HotkeyRegistrationFailure> {
        hotkeys::resume_after_capture(&self.0)
    }

    fn hotkeys_enabled(&self) -> bool {
        self.0.host().hotkeys_enabled()
    }
}
