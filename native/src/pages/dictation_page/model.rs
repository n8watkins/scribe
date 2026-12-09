//! What the Dictation page shows, decided as today's window decides it,
//! with no toolkit in it: the "After you dictate" card
//! (`OutputSettingRows`, `app/src/components/OutputSettings.tsx`) and the
//! "Floating pill" card (`PillSettings`, `app/src/views/Settings.tsx`), and
//! how a change is saved (`persistSettings` in `app/src/App.tsx`): it shows
//! at once, every control waits while the save runs, only the changed
//! fields are sent, the stored settings come back, and a refused save puts
//! the fields back and says why on the error line (today's `saveError`).

use scribe_core::error::CommandError;
use serde_json::{Map, Value};

use super::engine::{After, Change, DictationSettings, Method};
use crate::pages::settings_sync::SettingsSync;

/// Today's `formatHotkey`: the parts joined with spaces around `+`, the
/// backquote key named as the tilde it is labeled with.
pub fn format_hotkey(value: &str) -> String {
    value
        .split('+')
        .map(|part| {
            if part == "Backquote" {
                "~ (tilde)"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The words under "After dictation", for the chosen option.
pub fn after_description(after: After, paste_last: &str) -> String {
    let keys = format_hotkey(paste_last);
    match after {
        After::Insert => "Your words go straight into the app you're typing in.".into(),
        After::Copy => {
            format!(
                "Your words go on the clipboard for you to paste. {keys} also pastes the last one."
            )
        }
        After::Save => {
            format!("Your words are saved in History only. Paste the last one with {keys}.")
        }
    }
}

/// The words under "Insert method". The native shell runs on Windows only,
/// so "keeps your clipboard" has today's Windows sentence after it.
pub fn method_description(method: Method) -> &'static str {
    match method {
        Method::PasteRestore => {
            "Scribe pastes the text, then puts back whatever was on your clipboard. Dictations stay out of Windows clipboard history."
        }
        Method::PasteKeep => {
            "Scribe pastes the text and leaves it on your clipboard, replacing what was there, so you can paste it again."
        }
        Method::Type => {
            "Scribe types the text out key by key. Use this for apps that block pasting, such as some terminals, remote desktops and games. Your clipboard is never touched."
        }
    }
}

/// The note under "Pill style" while the pill is off.
pub const PILL_OFF_NOTE: &str = "Not shown while Show floating pill is off.";

/// Today's `commandErrorMessage` for a settings save: the message, or the
/// code when there is none (its friendly texts are all about recording).
pub fn error_text(error: &CommandError) -> String {
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DictationModel {
    pub settings: DictationSettings,
    /// A save is running: every control waits (`savingSettings`).
    pub saving: bool,
    /// The last save's refusal; it stays until the next save starts, as
    /// today's `saveError` does (Refresh reads the settings again and
    /// keeps it).
    pub error: Option<String>,
    /// The engine's events against this page's own answers and reads
    /// (`pages::settings_sync`).
    sync: SettingsSync<DictationSettings>,
}

/// What a change asks of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    /// Only the fields that changed (today's `changedSettings`).
    pub patch: Map<String, Value>,
    /// The settings to put back if the save is refused.
    pub before: DictationSettings,
}

impl DictationModel {
    /// What the page shows for "After dictation" and "Insert method".
    pub fn after(&self) -> After {
        self.settings.after()
    }

    pub fn method(&self) -> Method {
        self.settings.method()
    }

    /// The "Insert method" row shows only while inserting, as today's.
    pub fn shows_method(&self) -> bool {
        self.after() == After::Insert
    }

    pub fn after_description(&self) -> String {
        after_description(self.after(), &self.settings.paste_last)
    }

    pub fn method_description(&self) -> &'static str {
        method_description(self.method())
    }

    /// The note under "Pill style", or none.
    pub fn pill_note(&self) -> &'static str {
        if self.settings.show_pill {
            ""
        } else {
            PILL_OFF_NOTE
        }
    }

    /// The user changed something: shown at once, and the save to run, or
    /// `None` when nothing changes or a save is already running.
    pub fn change(&mut self, change: &Change) -> Option<Save> {
        if self.saving {
            return None;
        }
        let next = self.settings.with(change);
        let patch = self.settings.patch_to(&next);
        if patch.is_empty() {
            return None;
        }
        let before = std::mem::replace(&mut self.settings, next);
        self.error = None;
        self.saving = true;
        self.sync.save_started();
        Some(Save { patch, before })
    }

    /// The save's answer: the stored settings, or the refusal. The last
    /// event heard while it ran is newer than the answer and is shown in
    /// its place; a refusal with no event puts the fields back.
    pub fn saved(&mut self, save: Save, answer: Result<DictationSettings, CommandError>) {
        self.saving = false;
        let stored = match answer {
            Ok(stored) => Some(stored),
            Err(error) => {
                self.error = Some(error_text(&error));
                None
            }
        };
        self.settings = self.sync.answered(stored).unwrap_or(save.before);
    }

    /// The stored settings changed (this page's save, the Hotkeys page's
    /// Paste last transcript, the tray, another window): shown, or kept
    /// for the running save's answer.
    pub fn follow(&mut self, settings: DictationSettings) {
        if let Some(settings) = self.sync.event(settings, self.saving) {
            self.settings = settings;
        }
    }

    /// The number a read of the settings is asked with (see `loaded`).
    pub fn heard(&self) -> u64 {
        self.sync.heard()
    }

    /// A read asked for when `heard` was `asked`: shown unless an event
    /// came since or a save runs (`pages::settings_sync`).
    pub fn loaded(&mut self, settings: DictationSettings, asked: u64) {
        if let Some(settings) = self.sync.read(settings, asked, self.saving) {
            self.settings = settings;
        }
    }

    /// After a save's answer: whether the settings must be read again (a
    /// read was dropped while it ran, it was refused and no event came).
    pub fn read_again(&mut self) -> bool {
        !self.saving && self.sync.read_again()
    }
}
