//! What the Local AI page shows, decided as today's window decides it, with
//! no toolkit in it: `LocalAiPage` (`app/src/views/pages.tsx`), its "Local
//! AI server" card (`LocalAiSettings` and `LlmConnectionCard`,
//! `views/Settings.tsx`), the "What it powers" card and the Transform
//! selection card (`TransformSelectionPanel.tsx`).
//!
//! How a change is saved is `updateSettings` in `app/src/App.tsx`: the
//! change shows at once, "Use local AI" waits while any save runs
//! (`savingSettings`), the stored settings come back, and a refused save
//! puts the old value back and says why on the error line (`saveError`,
//! with Refresh). The text fields save when they lose the focus, and what
//! was typed and not saved is saved when the page closes, as today's
//! `BlurSavedInput` and `BlurSavedTextArea` save on unmount.

use scribe_core::ai_address::{self, Place};
use scribe_core::error::CommandError;

use super::engine::{LocalAiSettings, Patch, Probe};
use crate::pages::settings_sync::SettingsSync;

/// Today's `commandErrorMessage` (`crate::friendly_error`).
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

/// Today's `formatHotkey` (`app/src/lib/format.ts`): the parts joined with
/// " + ", "Backquote" said as "~ (tilde)".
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

/// A row whose "More" can be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    /// "Use local AI": "Text goes only to the server below."
    Enabled,
    /// "Server address": "LM Studio uses http://127.0.0.1:1234/v1."
    Address,
}

/// The three text fields, each saved when it loses the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Endpoint,
    Model,
    Prompt,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Endpoint, Field::Model, Field::Prompt];

    fn patch(self, text: String) -> Patch {
        match self {
            Field::Endpoint => Patch::Endpoint(text),
            Field::Model => Patch::Model(text),
            Field::Prompt => Patch::Prompt(text),
        }
    }

    fn stored(self, settings: &LocalAiSettings) -> &str {
        match self {
            Field::Endpoint => &settings.endpoint,
            Field::Model => &settings.model,
            Field::Prompt => &settings.prompt,
        }
    }
}

/// "Test connection": not asked yet, running, or its answer. It stays until
/// the next test or until the page closes, as today's card keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Test {
    #[default]
    Idle,
    Checking,
    Done(Probe),
}

/// A save on its way to the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub patch: Patch,
    /// The value to put back if the save is refused.
    pub before: Patch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAiModel {
    /// The stored settings, with a save that is running shown as done.
    pub settings: LocalAiSettings,
    /// What each text field shows: the stored value, or what was typed.
    pub endpoint: String,
    pub model: String,
    pub prompt: String,
    /// Saves running: "Use local AI" waits while any does.
    pub saving: usize,
    /// The last save's refusal; it stays until the next save starts, as
    /// today's `saveError` does.
    pub error: Option<String>,
    /// The rows whose "More" is open.
    pub more: Vec<More>,
    pub test: Test,
    /// The Transform selection instruction being typed. Not a setting:
    /// it goes when the page closes, as today's.
    pub instruction: String,
    pub transforming: bool,
    /// The last transform's failure, under its button.
    pub transform_error: Option<String>,
    /// The settings events heard (`pages::settings_sync`): an older answer
    /// or read does not undo another window's save.
    sync: SettingsSync<LocalAiSettings>,
}

impl Default for LocalAiModel {
    fn default() -> Self {
        let settings = LocalAiSettings::default();
        Self {
            endpoint: settings.endpoint.clone(),
            model: settings.model.clone(),
            prompt: settings.prompt.clone(),
            settings,
            saving: 0,
            error: None,
            more: Vec::new(),
            test: Test::Idle,
            instruction: String::new(),
            transforming: false,
            transform_error: None,
            sync: SettingsSync::default(),
        }
    }
}

impl LocalAiModel {
    /// What `field` shows.
    pub fn draft(&self, field: Field) -> &str {
        match field {
            Field::Endpoint => &self.endpoint,
            Field::Model => &self.model,
            Field::Prompt => &self.prompt,
        }
    }

    fn draft_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Endpoint => &mut self.endpoint,
            Field::Model => &mut self.model,
            Field::Prompt => &mut self.prompt,
        }
    }

    /// New stored settings: a field whose stored value changed shows it
    /// (today's `useEffect(() => setDraft(value), [value])`); one whose
    /// value is the same keeps what is typed in it. Local AI turned off
    /// takes the Transform selection card away with its instruction and
    /// its failure, as today's panel unmounts and loses its own state.
    fn store(&mut self, next: LocalAiSettings) {
        for field in Field::ALL {
            if field.stored(&next) != field.stored(&self.settings) {
                *self.draft_mut(field) = field.stored(&next).to_string();
            }
        }
        if self.settings.enabled && !next.enabled {
            self.instruction.clear();
            self.transform_error = None;
        }
        self.settings = next;
    }

    /// The engine announced the stored settings (another window, a save of
    /// this page). While saves run, the event is kept for the last one's
    /// answer, and the page keeps showing its own changes
    /// (`pages::settings_sync`).
    pub fn follow(&mut self, settings: LocalAiSettings) {
        if let Some(settings) = self.sync.event(settings, self.saving > 0) {
            self.store(settings);
        }
    }

    /// The number a read of the settings is asked with (see `loaded`).
    pub fn heard(&self) -> u64 {
        self.sync.heard()
    }

    /// A read of the stored settings (the page opened, Refresh), asked for
    /// when [`Self::heard`] was `asked`: an event heard since is newer and
    /// stays; so do running saves.
    pub fn loaded(&mut self, settings: LocalAiSettings, asked: u64) {
        if let Some(settings) = self.sync.read(settings, asked, self.saving > 0) {
            self.store(settings);
        }
    }

    /// After a save's answer: whether the settings must be read again (a
    /// read was dropped while saves ran, the last was refused and no event
    /// came, `pages::settings_sync`).
    pub fn read_again(&mut self) -> bool {
        self.saving == 0 && self.sync.read_again()
    }

    fn save(&mut self, patch: Patch) -> Option<Save> {
        let before = patch.current(&self.settings);
        if before == patch {
            return None;
        }
        self.error = None;
        if self.saving == 0 {
            self.sync.save_started();
        }
        self.saving += 1;
        let mut next = self.settings.clone();
        patch.apply(&mut next);
        self.store(next);
        Some(Save { patch, before })
    }

    /// "Use local AI" was flipped: shown at once, and the save to run, or
    /// `None` while a save runs (today's switch is disabled then) or when
    /// nothing changes.
    pub fn flip(&mut self, on: bool) -> Option<Save> {
        if self.saving > 0 {
            return None;
        }
        self.save(Patch::Enabled(on))
    }

    /// A text field was typed in.
    pub fn edit(&mut self, field: Field, text: &str) {
        *self.draft_mut(field) = text.to_string();
    }

    /// A text field lost the focus: what it shows is saved if it differs
    /// from the stored value.
    pub fn leave(&mut self, field: Field) -> Option<Save> {
        if self.draft(field) == field.stored(&self.settings) {
            return None;
        }
        let text = self.draft(field).to_string();
        self.save(field.patch(text))
    }

    /// A save's answer: the stored settings, or the refusal, which puts the
    /// old value back (and in its field) and says why. While later saves
    /// still run, a stored answer is not shown (it predates them); the last
    /// answer gives way to the last event heard while the saves ran, which
    /// is never older (`pages::settings_sync`).
    pub fn saved(&mut self, save: &Save, answer: Result<LocalAiSettings, CommandError>) {
        self.saving = self.saving.saturating_sub(1);
        let stored = match answer {
            Ok(stored) => Some(stored),
            Err(error) => {
                let mut next = self.settings.clone();
                save.before.apply(&mut next);
                self.store(next);
                self.error = Some(error_text(&error));
                None
            }
        };
        if self.saving > 0 {
            return;
        }
        if let Some(settings) = self.sync.answered(stored) {
            self.store(settings);
        }
    }

    /// What the fields show and was not saved: saved when the page closes.
    pub fn unsaved(&self) -> Vec<Patch> {
        Field::ALL
            .into_iter()
            .filter(|field| self.draft(*field) != field.stored(&self.settings))
            .map(|field| field.patch(self.draft(field).to_string()))
            .collect()
    }

    /// "Test connection": the address to probe (the stored one, as today's
    /// card tests the saved value), or `None` while a test runs.
    pub fn start_test(&mut self) -> Option<String> {
        if self.test == Test::Checking {
            return None;
        }
        self.test = Test::Checking;
        Some(self.settings.endpoint.clone())
    }

    pub fn tested(&mut self, probe: Probe) {
        self.test = Test::Done(probe);
    }

    /// Transform selection can run: something typed, nothing running.
    pub fn can_transform(&self) -> bool {
        !self.transforming && !self.instruction.trim().is_empty()
    }

    /// The button or Ctrl+Enter: the trimmed instruction to send, or `None`.
    pub fn start_transform(&mut self) -> Option<String> {
        if !self.can_transform() {
            return None;
        }
        self.transforming = true;
        self.transform_error = None;
        Some(self.instruction.trim().to_string())
    }

    pub fn transformed(&mut self, answer: Result<String, CommandError>) {
        self.transforming = false;
        if let Err(error) = answer {
            self.transform_error = Some(error_text(&error));
        }
    }

    /// The Transform selection hotkey as today's window writes it.
    pub fn hotkey(&self) -> String {
        format_hotkey(&self.settings.hotkey)
    }

    /// The "What it powers" row's line.
    pub fn transform_line(&self) -> String {
        format!(
            "Rewrite highlighted text in any app with {}.",
            self.hotkey()
        )
    }

    /// The Transform selection card's intro.
    pub fn transform_intro(&self) -> String {
        format!(
            "Highlight text in any app, press {} and say the change. Or type it here: Scribe switches back to that app and rewrites the text in place.",
            self.hotkey()
        )
    }

    /// Why the last test found no usable server, and what to do: one
    /// paragraph, in plain words. Most often nothing answered; a server
    /// that did, wrongly, keeps the engine's reason. Empty otherwise.
    pub fn down_line(&self) -> String {
        const LM_STUDIO: &str = "http://127.0.0.1:1234/v1";
        let Test::Done(probe) = &self.test else {
            return String::new();
        };
        if probe.reachable {
            return String::new();
        }
        let reason = probe.error.as_deref().unwrap_or_default();
        if reason == "No server endpoint is set." {
            return format!(
                "No server address is set. Enter one above; LM Studio uses {LM_STUDIO}."
            );
        }
        let endpoint = self.down_endpoint();
        let (reason, advice) = if reason.is_empty() || reason.starts_with("Could not reach") {
            (
                format!("Nothing answered at {endpoint}."),
                "Start LM Studio or Ollama, load a model, and turn on its local server.",
            )
        } else {
            (reason.to_string(), "Check the server address above.")
        };
        let usual = if endpoint == LM_STUDIO {
            String::new()
        } else {
            format!(" LM Studio uses {LM_STUDIO}.")
        };
        format!("{reason} {advice}{usual}")
    }

    /// The line over the model list of a reachable server.
    pub fn models_hint(&self) -> String {
        match self.settings.model.trim() {
            "" => "Available models (an empty Model field uses the loaded one):".to_string(),
            model => format!("Available models (set to \"{model}\"):"),
        }
    }

    /// Each listed model, and whether it is the one set.
    pub fn model_pills(&self) -> Vec<(String, bool)> {
        let Test::Done(probe) = &self.test else {
            return Vec::new();
        };
        let set = self.settings.model.trim();
        probe
            .models
            .iter()
            .map(|id| (id.clone(), id == set))
            .collect()
    }

    /// The address a "Not running" answer names: the one probed, else the
    /// stored one, else words. Without a password in it.
    pub fn down_endpoint(&self) -> String {
        let probed = match &self.test {
            Test::Done(probe) => probe.endpoint.as_str(),
            _ => "",
        };
        [probed, self.settings.endpoint.as_str()]
            .into_iter()
            .find(|text| !text.is_empty())
            .map(ai_address::without_secrets)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "the configured endpoint".to_string())
    }

    /// What to say under a saved address that is not this PC, by the rule
    /// the requests themselves follow (`ai_address`). Only said: the
    /// address is saved and used all the same.
    pub fn remote_warning(&self) -> &'static str {
        match ai_address::place(&self.settings.endpoint) {
            Place::Elsewhere { encrypted: true } => {
                "This server is not on this PC. Notes and selected text will be sent to it."
            }
            Place::Elsewhere { encrypted: false } => {
                "This server is not on this PC. Notes and selected text will be sent to it, and an http address sends them without encryption."
            }
            Place::ThisPc | Place::Empty | Place::Unusable => "",
        }
    }
}
