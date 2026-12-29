//! A fixture engine for the Hotkeys page's proofs and tests: hotkeys kept
//! in memory, never registered with the system, so no proof and no test
//! ever takes or presses a real global hotkey. A proof run (`--frame-proof`)
//! gets it instead of the real engine; every command it hears is written,
//! one per line, to its journal (`hotkeys-calls.txt` in the data folder).
//!
//! It answers as the engine does: the same checks and words
//! (`scribe_core::hotkeys::validate_hotkeys`), a shortcut "Windows refuses"
//! ([`FixtureHotkeys::refuse`]) failing with the engine's words and the
//! working one kept, and the keys released while a row records.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::{
    error::CommandError,
    hotkeys::{
        self, HotkeyAction, HotkeyBindingStatus, HotkeyRegistrationFailure, HotkeyStatus, NOTE_KEY,
        NoteKeyStatus,
    },
    settings::{AppSettings, HotkeySettings, TriggerEdge},
};

use super::engine::HotkeysEngine;
use super::model::ACTIONS;
use crate::demo_text::not_in_demo;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Today's Windows defaults, the same on every system the tests run on.
pub fn windows_defaults() -> HotkeySettings {
    HotkeySettings {
        hold_to_talk: "Ctrl+Win".into(),
        toggle_dictation: "Backquote".into(),
        paste_last_transcript: "Ctrl+Alt+V".into(),
        open_dashboard: "Ctrl+Alt+F".into(),
        discard_dictation: "Ctrl+Alt+X".into(),
        transform_selection: "Ctrl+Alt+R".into(),
        toggle_dictation_trigger: TriggerEdge::Release,
        paste_last_transcript_trigger: TriggerEdge::Press,
        open_dashboard_trigger: TriggerEdge::Press,
        discard_dictation_trigger: TriggerEdge::Press,
        transform_selection_trigger: TriggerEdge::Press,
    }
}

struct State {
    hotkeys: HotkeySettings,
    /// The other settings, the app's defaults (their `hotkeys` unused).
    settings: AppSettings,
    local_ai: bool,
    suspended: bool,
    /// Shortcuts "Windows refuses" (another app holds them).
    refused: HashSet<String>,
    /// Bindings that failed at their last registration.
    failed: HashSet<HotkeyAction>,
    fail_next: Option<String>,
    panic_next: bool,
}

pub struct FixtureHotkeys {
    state: Mutex<State>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureHotkeys {
    /// Today's Windows defaults with Local AI off, every binding registered.
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(State {
                hotkeys: windows_defaults(),
                settings: AppSettings::default(),
                local_ai: false,
                suspended: false,
                refused: HashSet::new(),
                failed: HashSet::new(),
                fail_next: None,
                panic_next: false,
            }),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    pub fn set_hotkeys(&self, hotkeys: HotkeySettings) {
        lock(&self.state).hotkeys = hotkeys;
    }

    pub fn stored_hotkeys(&self) -> HotkeySettings {
        lock(&self.state).hotkeys.clone()
    }

    /// Changes the settings other than the hotkeys, as another page would,
    /// and returns what is stored now (for the engine's event).
    pub fn edit_settings(&self, edit: impl FnOnce(&mut AppSettings)) -> AppSettings {
        edit(&mut lock(&self.state).settings);
        self.stored_settings()
    }

    fn stored_settings(&self) -> AppSettings {
        let state = lock(&self.state);
        AppSettings {
            hotkeys: state.hotkeys.clone(),
            ..state.settings.clone()
        }
    }

    /// Local AI on registers Transform selection too.
    pub fn set_local_ai(&self, on: bool) {
        lock(&self.state).local_ai = on;
    }

    /// `shortcut` (as stored, `Ctrl+Alt+K`) can be registered again.
    pub fn allow(&self, shortcut: &str) {
        lock(&self.state).refused.remove(shortcut);
    }

    /// `shortcut` (as stored, `Ctrl+Alt+K`) cannot be registered from now
    /// on; a binding already on it shows as failed.
    pub fn refuse(&self, shortcut: &str) {
        let mut state = lock(&self.state);
        state.refused.insert(shortcut.to_string());
        let failed: Vec<HotkeyAction> = ACTIONS
            .into_iter()
            .filter(|a| a.shortcut(&state.hotkeys) == shortcut)
            .collect();
        state.failed.extend(failed);
    }

    /// The hotkeys are released for a recording right now.
    pub fn suspended(&self) -> bool {
        lock(&self.state).suspended
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        lock(&self.state).fail_next = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    /// The next rebind panics (after its call is recorded), as an engine
    /// bug would.
    pub fn panic_next_rebind(&self) {
        lock(&self.state).panic_next = true;
    }

    /// Records `call`; the next failure asked for is the answer.
    fn record(&self, call: String) -> Result<(), CommandError> {
        self.note(call);
        match lock(&self.state).fail_next.take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }

    /// Records `call` in the list and the journal.
    fn note(&self, call: String) {
        log::info!("Fixture hotkeys engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture hotkeys engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
    }

    /// Registers `hotkeys` as the engine does, binding by binding; the
    /// bindings refused.
    fn register(state: &mut State, hotkeys: &HotkeySettings) -> Vec<HotkeyAction> {
        let failed: Vec<HotkeyAction> = ACTIONS
            .into_iter()
            .filter(|a| *a != HotkeyAction::TransformSelection || state.local_ai)
            .filter(|a| state.refused.contains(a.shortcut(hotkeys)))
            .collect();
        state.failed = failed.iter().copied().collect();
        state.suspended = false;
        failed
    }

    /// As the engine's: a hotkey the person set on the same keys keeps them.
    fn note_key_of(state: &State) -> NoteKeyStatus {
        let used_by = ACTIONS
            .into_iter()
            .find(|action| action.shortcut(&state.hotkeys) == NOTE_KEY);
        let taken = state.refused.contains(NOTE_KEY);
        NoteKeyStatus {
            shortcut: NOTE_KEY.into(),
            registered: used_by.is_none() && !taken && !state.suspended,
            used_by,
            error: (taken && used_by.is_none())
                .then(|| CommandError::note_key_registration_failed(NOTE_KEY).message),
        }
    }

    fn status_of(state: &State) -> HotkeyStatus {
        let hotkeys = &state.hotkeys;
        let bindings = ACTIONS
            .into_iter()
            .map(|action| {
                let shortcut = action.shortcut(hotkeys).to_string();
                let off = action == HotkeyAction::TransformSelection && !state.local_ai;
                let failed = state.failed.contains(&action);
                HotkeyBindingStatus {
                    action,
                    normalized_shortcut: Some(shortcut.clone()),
                    trigger: action.trigger(hotkeys),
                    registered: !off && !failed && !state.suspended,
                    error: (failed && !off)
                        .then(|| CommandError::hotkey_registration_failed(&shortcut).message),
                    disabled_reason: off.then(|| {
                        "Off while Local AI is off. Turn on Local AI to use it.".to_string()
                    }),
                    system_trigger: None,
                    shortcut,
                }
            })
            .collect();
        HotkeyStatus {
            bindings,
            note_chord_active: hotkeys.toggle_dictation_trigger == TriggerEdge::Release
                && !hotkeys.toggle_dictation.contains('+'),
            note_chord_supported: true,
            hold_release_verification_required: true,
            backend: "native",
            portal_state: None,
            portal_configurable: false,
            control_command: None,
            note_key: Some(Self::note_key_of(state)),
        }
    }
}

impl HotkeysEngine for FixtureHotkeys {
    fn stored(&self) -> Result<AppSettings, CommandError> {
        self.record("stored".into())?;
        Ok(self.stored_settings())
    }

    fn status(&self) -> Result<HotkeyStatus, CommandError> {
        self.record("status".into())?;
        Ok(Self::status_of(&lock(&self.state)))
    }

    fn rebind(&self, action: HotkeyAction, shortcut: &str) -> Result<HotkeyStatus, CommandError> {
        self.record(format!("rebind {}={shortcut}", action.event_name()))?;
        if std::mem::take(&mut lock(&self.state).panic_next) {
            panic!(
                "{}",
                not_in_demo!("the fixture's rebind panics, as asked", "the rebind panics")
            );
        }
        let mut state = lock(&self.state);
        let previous = state.hotkeys.clone();
        let mut next = previous.clone();
        action.set_shortcut(&mut next, shortcut.to_string());
        hotkeys::validate_hotkeys(&next)?;
        let failed = Self::register(&mut state, &next);
        if failed.contains(&action) {
            // The working set is registered again.
            Self::register(&mut state, &previous);
            return Err(CommandError::hotkey_registration_failed(shortcut));
        }
        state.hotkeys = next;
        Ok(Self::status_of(&state))
    }

    fn set_trigger(
        &self,
        action: HotkeyAction,
        trigger: TriggerEdge,
    ) -> Result<HotkeyStatus, CommandError> {
        let edge = match trigger {
            TriggerEdge::Press => "press",
            TriggerEdge::Release => "release",
        };
        self.record(format!("trigger {}={edge}", action.event_name()))?;
        let mut state = lock(&self.state);
        let mut next = state.hotkeys.clone();
        if !action.set_trigger(&mut next, trigger) {
            return Err(CommandError::new(
                "invalid_hotkey_trigger",
                "Hold-to-Talk is push-to-talk; it has no press/release option.",
            ));
        }
        Self::register(&mut state, &next);
        state.hotkeys = next;
        Ok(Self::status_of(&state))
    }

    fn reset(&self) -> Result<HotkeyStatus, CommandError> {
        self.record("reset".into())?;
        let mut state = lock(&self.state);
        let defaults = windows_defaults();
        Self::register(&mut state, &defaults);
        state.hotkeys = defaults;
        Ok(Self::status_of(&state))
    }

    fn suspend(&self) {
        self.note("suspend".into());
        lock(&self.state).suspended = true;
    }

    fn hotkeys_enabled(&self) -> bool {
        true
    }

    fn resume(&self) -> Vec<HotkeyRegistrationFailure> {
        if !lock(&self.state).suspended {
            return Vec::new();
        }
        self.note("resume".into());
        let mut state = lock(&self.state);
        let hotkeys = state.hotkeys.clone();
        Self::register(&mut state, &hotkeys)
            .into_iter()
            .map(|action| {
                let shortcut = action.shortcut(&hotkeys).to_string();
                HotkeyRegistrationFailure {
                    action,
                    message: CommandError::hotkey_registration_failed(&shortcut).message,
                    shortcut,
                }
            })
            .collect()
    }
}
