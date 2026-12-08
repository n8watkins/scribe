//! What the Dictation page asks of the engine: the stored settings and
//! today's `patch_settings` (`app/src-tauri/src/commands/data.rs`), the one
//! command the page's controls send through `actions.updateSettings`
//! (`app/src/App.tsx`), with only the fields that changed (today's
//! `changedSettings`). [`CoreDictation`] is the real engine, the body of
//! that command; a proof run gets the fixture engine
//! (`fixtures::FixtureDictation`) and the tests their own.

use scribe_core::{
    core::Core,
    error::CommandError,
    settings::{AppSettings, OutputMode, PasteMethod, PillDisplayMode},
};
use serde_json::{Map, Value};

/// "After dictation" (`AfterDictation` in `app/src/lib/format.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum After {
    Insert,
    Copy,
    Save,
}

impl After {
    /// The segmented control's options, in today's order.
    pub const ALL: [After; 3] = [After::Insert, After::Copy, After::Save];

    pub fn label(self) -> &'static str {
        match self {
            After::Insert => "Insert at cursor",
            After::Copy => "Copy only",
            After::Save => "Save only",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0)
    }
}

/// "Insert method" (`InsertMethod` in `app/src/lib/format.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    PasteRestore,
    PasteKeep,
    Type,
}

impl Method {
    /// The drop-down's options, in today's order.
    pub const ALL: [Method; 3] = [Method::PasteRestore, Method::PasteKeep, Method::Type];

    pub fn label(self) -> &'static str {
        match self {
            Method::PasteRestore => "Paste, keeps your clipboard",
            Method::PasteKeep => "Paste, leaves it on the clipboard",
            Method::Type => "Type it out",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }
}

/// "Pill style", today's drop-down's options in order.
pub const PILL_STYLES: [PillDisplayMode; 3] = [
    PillDisplayMode::Dot,
    PillDisplayMode::Visualizer,
    PillDisplayMode::VisualizerWithText,
];

pub fn pill_style_label(mode: &PillDisplayMode) -> &'static str {
    match mode {
        PillDisplayMode::Dot => "Dot",
        PillDisplayMode::Visualizer => "Waveform",
        PillDisplayMode::VisualizerWithText => "Waveform and text",
    }
}

pub fn pill_style_index(mode: &PillDisplayMode) -> usize {
    PILL_STYLES.iter().position(|m| m == mode).unwrap_or(2)
}

/// What the user changed on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    After(After),
    Method(Method),
    ShowPill(bool),
    PillStyle(PillDisplayMode),
}

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictationSettings {
    pub output_mode: OutputMode,
    pub paste_method: PasteMethod,
    pub show_pill: bool,
    pub pill_style: PillDisplayMode,
    /// The "Paste last transcript" hotkey as stored (`Ctrl+Alt+V`), named
    /// in two of the descriptions.
    pub paste_last: String,
}

impl DictationSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            output_mode: settings.output_mode.clone(),
            paste_method: settings.paste_method.clone(),
            show_pill: settings.show_floating_pill,
            pill_style: settings.pill_display_mode.clone(),
            paste_last: settings.hotkeys.paste_last_transcript.clone(),
        }
    }

    /// Today's `afterDictationOf`.
    pub fn after(&self) -> After {
        match self.output_mode {
            OutputMode::AutoPaste | OutputMode::CopyAndPaste => After::Insert,
            OutputMode::CopyClipboard => After::Copy,
            OutputMode::SaveOnly => After::Save,
        }
    }

    /// Today's `insertMethodOf`: copy and paste always pastes through the
    /// clipboard (the engine ignores the paste method there), so it reads as
    /// "paste and keep" either way.
    pub fn method(&self) -> Method {
        if self.output_mode == OutputMode::CopyAndPaste {
            return Method::PasteKeep;
        }
        match self.paste_method {
            PasteMethod::DirectInsert => Method::Type,
            PasteMethod::ClipboardPaste => Method::PasteRestore,
        }
    }

    /// The settings after `change`, as today's `outputSettingsFor` and the
    /// two pill controls make them. Copy only and Save only leave the paste
    /// method alone, because Paste Last and History's Insert still use it.
    pub fn with(&self, change: &Change) -> Self {
        let mut next = self.clone();
        let output = |after: After, method: Method, next: &mut Self| match after {
            After::Copy => next.output_mode = OutputMode::CopyClipboard,
            After::Save => next.output_mode = OutputMode::SaveOnly,
            After::Insert => match method {
                Method::PasteKeep => {
                    next.output_mode = OutputMode::CopyAndPaste;
                    next.paste_method = PasteMethod::ClipboardPaste;
                }
                Method::Type => {
                    next.output_mode = OutputMode::AutoPaste;
                    next.paste_method = PasteMethod::DirectInsert;
                }
                Method::PasteRestore => {
                    next.output_mode = OutputMode::AutoPaste;
                    next.paste_method = PasteMethod::ClipboardPaste;
                }
            },
        };
        match change {
            Change::After(after) => output(*after, self.method(), &mut next),
            Change::Method(method) => output(After::Insert, *method, &mut next),
            Change::ShowPill(on) => next.show_pill = *on,
            Change::PillStyle(style) => next.pill_style = style.clone(),
        }
        next
    }

    /// Today's `changedSettings`: only the fields that differ from `self`,
    /// as the frontend names them.
    pub fn patch_to(&self, next: &Self) -> Map<String, Value> {
        // The engine's enums serialize as the strings the frontend sends.
        let mut patch = Map::new();
        if self.output_mode != next.output_mode {
            let value = serde_json::to_value(&next.output_mode).unwrap_or(Value::Null);
            patch.insert("outputMode".into(), value);
        }
        if self.paste_method != next.paste_method {
            let value = serde_json::to_value(&next.paste_method).unwrap_or(Value::Null);
            patch.insert("pasteMethod".into(), value);
        }
        if self.show_pill != next.show_pill {
            patch.insert("showFloatingPill".into(), next.show_pill.into());
        }
        if self.pill_style != next.pill_style {
            let value = serde_json::to_value(&next.pill_style).unwrap_or(Value::Null);
            patch.insert("pillDisplayMode".into(), value);
        }
        patch
    }

    /// The stored settings with `patch` applied (a fixture's save).
    pub fn patched(&self, patch: &Map<String, Value>) -> Result<Self, CommandError> {
        let mut next = self.clone();
        for (key, value) in patch {
            let bad = |e: serde_json::Error| CommandError::invalid_settings(e.to_string());
            match key.as_str() {
                "outputMode" => {
                    next.output_mode = serde_json::from_value(value.clone()).map_err(bad)?
                }
                "pasteMethod" => {
                    next.paste_method = serde_json::from_value(value.clone()).map_err(bad)?
                }
                "showFloatingPill" => {
                    next.show_pill = serde_json::from_value(value.clone()).map_err(bad)?
                }
                "pillDisplayMode" => {
                    next.pill_style = serde_json::from_value(value.clone()).map_err(bad)?
                }
                other => {
                    return Err(CommandError::invalid_settings(format!(
                        "\"{other}\" is not a setting."
                    )));
                }
            }
        }
        Ok(next)
    }
}

impl Default for DictationSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`DictationController`).
pub trait DictationEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<DictationSettings, CommandError>;
    /// `patch_settings` with the changed fields: the stored settings after it.
    fn save(&self, patch: &Map<String, Value>) -> Result<DictationSettings, CommandError>;
}

/// The real engine's answers.
pub struct CoreDictation(pub Core);

impl DictationEngine for CoreDictation {
    fn settings(&self) -> Result<DictationSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(DictationSettings::from_settings(&settings))
    }

    fn save(&self, patch: &Map<String, Value>) -> Result<DictationSettings, CommandError> {
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, patch)?;
        Ok(DictationSettings::from_settings(&stored))
    }
}
