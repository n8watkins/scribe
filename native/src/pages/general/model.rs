//! What the General page shows, decided as today's window decides it, with
//! no toolkit in it: the six switches of the "App" card
//! (`AppBehaviorSettings`, `app/src/views/Settings.tsx`) and how a flip is
//! saved (`updateSettings` in `app/src/App.tsx`): the switch moves at once,
//! every switch waits while the save runs, the stored settings come back,
//! and a refused save puts the switch back and says why on the error line
//! (today's `saveError`, with its Refresh).

use scribe_core::error::CommandError;

use super::engine::{GeneralSettings, Switch};

/// The words under each switch's name. The native shell runs on Windows
/// only, so "Launch at startup" has today's Windows sentence.
pub fn description(switch: Switch) -> &'static str {
    match switch {
        Switch::LaunchAtStartup => {
            "Start Scribe in the tray when you sign in to Windows. Also in the tray menu and in Windows Settings > Apps > Startup."
        }
        Switch::MinimizeToTray => "Closing the window keeps Scribe in the tray.",
        Switch::OpenHides => "The Open Scribe hotkey also hides this window.",
        Switch::Notifications => "A short message when a dictation finishes or fails.",
        Switch::Sounds => "Play a tone when recording starts and stops.",
        Switch::Developer => "Adds a Developer page with diagnostics.",
    }
}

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
pub struct GeneralModel {
    pub settings: GeneralSettings,
    /// A save is running: every switch waits (`savingSettings`).
    pub saving: bool,
    /// The last save's refusal; it stays until the next save starts, as
    /// today's `saveError` does (Refresh reads the settings again and
    /// keeps it).
    pub error: Option<String>,
}

/// What a flip asks of the engine, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flip {
    pub switch: Switch,
    pub on: bool,
    /// The value to put back if the save is refused.
    pub before: bool,
}

impl GeneralModel {
    /// The user flipped `switch` to `on`: shown at once, and the save to
    /// run, or `None` when nothing changes or a save is already running.
    pub fn flip(&mut self, switch: Switch, on: bool) -> Option<Flip> {
        let before = self.settings.get(switch);
        if self.saving || before == on {
            return None;
        }
        self.error = None;
        self.saving = true;
        self.settings.set(switch, on);
        Some(Flip { switch, on, before })
    }

    /// The save's answer: the stored settings, or the refusal.
    pub fn saved(&mut self, flip: Flip, answer: Result<GeneralSettings, CommandError>) {
        self.saving = false;
        match answer {
            Ok(stored) => self.settings = stored,
            Err(error) => {
                self.settings.set(flip.switch, flip.before);
                self.error = Some(error_text(&error));
            }
        }
    }

    /// The stored settings changed elsewhere (the tray, another window,
    /// Windows' Startup apps switch). A save that is running wins: its
    /// answer comes next.
    pub fn follow(&mut self, settings: GeneralSettings) {
        if !self.saving {
            self.settings = settings;
        }
    }
}
