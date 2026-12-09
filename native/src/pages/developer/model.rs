//! What the Developer page shows, decided as today's `DeveloperView`
//! (`app/src/views/Developer.tsx`) decides it, with no toolkit in it.
//!
//! The "Window resolution" card is drawn from the window's own size in
//! Slint and has no state here. What is here is the "Developer hotkeys"
//! card: whether it shows (Scribe Dev only), whether its button is busy
//! ("Loading..."), and the line under it after a load (today's
//! `defaultsNotice`): the success sentence, or the refusal's words.

use scribe_core::error::CommandError;

/// Today's notice after the production binds loaded.
pub const LOADED: &str = "Loaded your production binds. Quit stable Scribe to avoid conflicts.";

/// Today's `commandErrorMessage` for this command: its friendly text for the
/// one code it can return that has one (the data folder), else the message,
/// else the code.
pub fn error_text(error: &CommandError) -> String {
    if error.code == "app_data_dir_unavailable" {
        return "Scribe could not locate its app data folder. Check Windows profile permissions and restart."
            .to_string();
    }
    if error.code == "app_database_error" {
        return "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder."
            .to_string();
    }
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

/// The notice after a load that saved the production binds but could not
/// register `count` of them (another app holds them, or the system refused).
/// Today's page says [`LOADED`] whatever registered; the native page does
/// not claim binds it does not hold.
pub fn unregistered_text(count: usize) -> String {
    let binds = if count == 1 { "bind" } else { "binds" };
    format!(
        "Saved your production binds, but {count} {binds} could not be registered. The Hotkeys page says why."
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The load worked (today's success sentence, or the unregistered one).
    Done(String),
    /// The load was refused, in today's words.
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeveloperModel {
    /// Scribe Dev: the "Developer hotkeys" card shows (today's
    /// `isDevFlavor`, false until known).
    pub dev_flavor: bool,
    /// This copy takes no global hotkeys (the native shell without
    /// `--hotkeys`): the button is off and the card says why.
    pub hotkeys_off: bool,
    /// A load is running: the button says "Loading..." and waits.
    pub loading: bool,
    /// The line under the button after the last load, until the next one
    /// starts or the page closes.
    pub notice: Option<Notice>,
}

impl DeveloperModel {
    /// The button was pressed: `true` when a load is to run (none is
    /// running), as today's disabled button allows one at a time. A copy
    /// without hotkeys never loads.
    pub fn load(&mut self) -> bool {
        if self.loading || !self.dev_flavor || self.hotkeys_off {
            return false;
        }
        self.loading = true;
        self.notice = None;
        true
    }

    /// The load's answer: how many binds could not be registered, or the
    /// refusal.
    pub fn loaded(&mut self, answer: Result<usize, CommandError>) {
        self.loading = false;
        self.notice = Some(match answer {
            Ok(0) => Notice::Done(LOADED.to_string()),
            Ok(count) => Notice::Done(unregistered_text(count)),
            Err(error) => Notice::Failed(error_text(&error)),
        });
    }
}
