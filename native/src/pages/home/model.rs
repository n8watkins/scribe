//! What the Home page shows, decided as today's window decides it, with no
//! toolkit in it: `DashboardView` (`app/src/views/Dashboard.tsx`) with its
//! `StatusCard`, `StatsRow` and `HotkeyList` (`components/layout.tsx`),
//! `LastTranscriptCard` and `LiveTranscriptCard`
//! (`components/transcript.tsx`), `SetupStrip` (`components/SetupStrip.tsx`)
//! and the words of `lib/format.ts` and `lib/engineStatus.ts`; and how its
//! actions are kept (the `actions` of `app/src/App.tsx`: the last
//! transcript's Insert, Copy and Clear, the settings fixes, the error line).
//!
//! Dictated text lives here only to be shown: nothing in this module logs.

use std::sync::Arc;

use chrono::NaiveDate;
use scribe_core::{
    app_state::AppStatus,
    error::CommandError,
    hotkeys::HotkeyAction,
    models::{DEFAULT_MODEL_ID, PARAKEET_V3_ID},
    output::{ClipboardPreservation, OutputResult},
    settings::{AppSettings, GpuAcceleration, OutputMode, PasteMethod},
    speech_engine::{EngineStatus, LoadState, memory_label},
    stats::BasicStats,
    transcript::Transcript,
    usage_stats::DictatedDays,
};

use super::engine::{Dashboard, Fix, Gpu, HotkeyHealth, Microphone, Model, Replacements};
use crate::nav::Page;
use crate::pages::history::model::{
    Zone, format_count, format_date_time, format_duration, format_number,
};
use crate::pages::hotkeys::model::audio_pastes;
use crate::pages::stats::model::{self as stats, HeatMap};

/// `HINT_CHAR_LIMIT` (`app/src/lib/promptBudget.ts`): the custom words
/// Whisper sees in full.
pub const HINT_CHAR_LIMIT: usize = 450;

/// The Microphone card with no microphone: today's "No microphone found"
/// (`lib/format.ts`) is cut off in a window 960 px wide.
pub const NO_MICROPHONE: &str = "None found";

/// `HOME_HOTKEYS`: the hotkeys Home always lists; any other shows up only
/// when it failed to register.
pub const HOME_HOTKEYS: [HotkeyAction; 6] = [
    HotkeyAction::HoldToTalk,
    HotkeyAction::ToggleDictation,
    HotkeyAction::PasteLastTranscript,
    HotkeyAction::DiscardDictation,
    HotkeyAction::OpenDashboard,
    HotkeyAction::TransformSelection,
];

/// `HOTKEY_LABELS`, in its order (the list's order).
pub const HOTKEY_ORDER: [HotkeyAction; 6] = [
    HotkeyAction::HoldToTalk,
    HotkeyAction::ToggleDictation,
    HotkeyAction::PasteLastTranscript,
    HotkeyAction::OpenDashboard,
    HotkeyAction::DiscardDictation,
    HotkeyAction::TransformSelection,
];

/// The line under Toggle dictation: what Q and A do while it records, short
/// enough for the card at its narrowest, 250 px, and what a screen reader
/// says for it. The Hotkeys page's line has room for more.
pub const LETTERS: [&str; 2] = [
    "While you talk: Q note, A audio",
    "In Toggle dictation, while you talk: Q saves a note, A pastes the audio. Press again for text.",
];
/// The same when no audio is pasted: A is an ordinary key then.
pub const LETTER_Q: [&str; 2] = [
    "While you talk: Q note",
    "In Toggle dictation, while you talk: Q saves a note. Press again for text.",
];

pub fn hotkey_label(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::HoldToTalk => "Hold to talk",
        HotkeyAction::ToggleDictation => "Toggle dictation",
        HotkeyAction::PasteLastTranscript => "Paste last transcript",
        HotkeyAction::OpenDashboard => "Open Scribe",
        HotkeyAction::DiscardDictation => "Discard recording",
        HotkeyAction::TransformSelection => "Transform selection",
    }
}

fn hotkey_value(settings: &AppSettings, action: HotkeyAction) -> &str {
    let h = &settings.hotkeys;
    match action {
        HotkeyAction::HoldToTalk => &h.hold_to_talk,
        HotkeyAction::ToggleDictation => &h.toggle_dictation,
        HotkeyAction::PasteLastTranscript => &h.paste_last_transcript,
        HotkeyAction::OpenDashboard => &h.open_dashboard,
        HotkeyAction::DiscardDictation => &h.discard_dictation,
        HotkeyAction::TransformSelection => &h.transform_selection,
    }
}

/// `formatHotkey`: "Ctrl + Alt + V", the backquote as "~ (tilde)".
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

/// `statusCardValue`.
pub fn status_value(status: &AppStatus) -> &'static str {
    match status {
        AppStatus::Recording => "Capturing audio",
        AppStatus::Stopping => "Finishing capture",
        AppStatus::Transcribing => "Transcribing locally",
        AppStatus::Pasting => "Inserting transcript",
        AppStatus::Ready => "Transcript ready",
        AppStatus::Error => "Needs attention",
        AppStatus::Paused => "Resume to record",
        AppStatus::Idle => "Ready for dictation",
    }
}

/// `cleanMicName`: "Microphone (Realtek(R) Audio)" reads "Realtek(R) Audio".
pub fn clean_mic_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed
        .get(.."microphone".len())
        .is_some_and(|head| head.eq_ignore_ascii_case("microphone"))
        && trimmed.ends_with(')')
        && let Some(open) = trimmed.find('(')
        && trimmed["microphone".len()..open].trim().is_empty()
    {
        let inner = trimmed[open + 1..trimmed.len() - 1].trim();
        if !inner.is_empty() {
            return inner.to_string();
        }
    }
    trimmed.to_string()
}

/// `resolveMicrophone`: which microphone a recording will use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Loading,
    None,
    Device {
        microphone: Microphone,
        fell_back: bool,
    },
}

pub fn resolve_microphone(mics: Option<&[Microphone]>, selected: Option<&str>) -> Resolved {
    let Some(mics) = mics else {
        return Resolved::Loading;
    };
    if let Some(selected) = selected
        && let Some(saved) = mics.iter().find(|m| m.id == selected || m.name == selected)
    {
        return Resolved::Device {
            microphone: saved.clone(),
            fell_back: false,
        };
    }
    match mics.iter().find(|m| m.is_default).or_else(|| mics.first()) {
        None => Resolved::None,
        Some(fallback) => Resolved::Device {
            microphone: fallback.clone(),
            fell_back: selected.is_some(),
        },
    }
}

/// Whether a dictation started now has its speech model, by the engine's own
/// rule (`model_manager::dictation_blocker`, which has the last word when it
/// starts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Speech {
    /// It is here, or the list is still being read: no false alarm.
    Ready,
    /// The model with this name is downloading: the chosen one, or the first
    /// one here, which becomes the chosen one when it is done.
    Downloading(String),
    /// The chosen model is not here; another one is.
    Choose,
    /// No model is here.
    Needed,
}

/// With no model chosen, the engine uses the default one.
pub fn speech(models: Option<&[Model]>, selected: Option<&str>) -> Speech {
    let Some(models) = models else {
        return Speech::Ready;
    };
    let chosen = selected.unwrap_or(DEFAULT_MODEL_ID);
    let chosen = models.iter().find(|m| m.id == chosen);
    if chosen.is_some_and(|m| m.downloaded) {
        return Speech::Ready;
    }
    if let Some(m) = chosen.filter(|m| m.downloading) {
        return Speech::Downloading(m.name.clone());
    }
    if models.iter().any(|m| m.downloaded) {
        return Speech::Choose;
    }
    match models.iter().find(|m| m.downloading) {
        Some(m) => Speech::Downloading(m.name.clone()),
        None => Speech::Needed,
    }
}

/// The banner over the status cards while there is no speech model to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub title: String,
    pub detail: String,
    pub button: &'static str,
}

/// `engineStateLabel`.
pub fn engine_state_label(status: &EngineStatus) -> String {
    match status.state {
        LoadState::Loaded => match status.memory.as_ref().and_then(memory_label) {
            Some(memory) => format!("Loaded · {memory}"),
            None => "Loaded".into(),
        },
        LoadState::Loading => "Loading...".into(),
        LoadState::NotLoaded => "Not loaded, loads on next dictation".into(),
        LoadState::PerDictation => "Loads for each dictation".into(),
    }
}

/// `clipboardStatus`: what the settings will do with the clipboard.
pub fn clipboard_status(settings: &AppSettings) -> &'static str {
    match settings.output_mode {
        OutputMode::SaveOnly => "Clipboard untouched",
        OutputMode::CopyClipboard | OutputMode::CopyAndPaste => "On your clipboard",
        OutputMode::AutoPaste => {
            if settings.paste_method == PasteMethod::DirectInsert {
                "Types it out"
            } else {
                "Clipboard restored"
            }
        }
    }
}

/// `clipboardOutcome`: what an output did with the clipboard.
pub fn clipboard_outcome(result: &OutputResult) -> &'static str {
    match result.clipboard_preservation {
        ClipboardPreservation::RestoredAfterPaste => "Clipboard restored",
        ClipboardPreservation::Untouched => {
            if result.pasted {
                "Typed out"
            } else {
                "Clipboard untouched"
            }
        }
        _ => "On your clipboard",
    }
}

/// `formatOptionalDuration`.
pub fn optional_duration(ms: Option<f64>) -> String {
    match ms {
        None => "None".into(),
        Some(ms) if ms < 1000.0 => format!("{} ms", ms.round()),
        Some(ms) => format!("{:.1}s", ms / 1000.0),
    }
}

/// Today's `commandErrorMessage` for these actions: the friendly text for
/// the code, else the message, else the code.
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

/// A status dot (`.status-dot`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dot {
    #[default]
    None,
    Neutral,
    Success,
    Warning,
}

/// One status card (`StatusCard`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub label: &'static str,
    pub value: String,
    pub detail: String,
    pub dot: Dot,
    /// The quiet fix under the card ("Make this my microphone"), or empty.
    pub quiet: String,
    /// The card's `title`: what clicking it does.
    pub action: &'static str,
    pub target: Option<Page>,
}

/// A setup cell's tone (`.setup-cell.is-warn`, `.is-muted`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Warn,
    Muted,
}

/// One cell of the setup strip (`SetupStrip`'s `Cell`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub key: &'static str,
    pub label: &'static str,
    pub value: String,
    pub tone: Tone,
    pub target: Page,
    pub title: String,
    pub fix: Option<(&'static str, Fix)>,
}

/// One number of the stats row: "148 wpm" is a big 148 and a small unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub label: &'static str,
    pub number: String,
    pub unit: String,
}

/// One hotkey row (`HotkeyList`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyRow {
    pub label: &'static str,
    pub keys: String,
    pub failed: bool,
    /// The row's `title` when it failed, or empty.
    pub tip: &'static str,
    /// Not a hotkey of its own but a line that belongs to the row above, with
    /// no keys: `label` is drawn and `tip` is what a screen reader says.
    pub under: bool,
}

/// An action on the last transcript, while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Paste,
    Copy,
    Clear,
}

/// "Your last 6 months": worked out once per read of the dashboard and
/// shared, as the page's model is copied for every word of a dictation.
#[derive(Clone, Debug, PartialEq)]
pub struct HalfYear {
    pub map: HeatMap,
    /// "6-day streak", or what there is to say without one.
    pub note: String,
}

impl HalfYear {
    fn of(dictated: &DictatedDays, today: NaiveDate) -> Self {
        let days = stats::days(&dictated.totals);
        let note = if days.is_empty() {
            "Fills in as you dictate".into()
        } else {
            stats::streak_text(&days, today)
        };
        Self {
            map: stats::heat_map(&days, today, stats::HOME_WEEKS, NaiveDate::MIN),
            note,
        }
    }
}

/// Everything the page knows. Each part arrives on its own, as today's
/// window gathers it from several commands and events.
#[derive(Clone, Debug, Default)]
pub struct HomeModel {
    /// The dashboard data has arrived once (today's page waits for it).
    pub loaded: bool,
    pub status: Option<AppStatus>,
    pub settings: AppSettings,
    pub last: Option<Transcript>,
    pub stats: BasicStats,
    /// The last six months; `None` when they could not be read.
    pub half_year: Option<Arc<HalfYear>>,
    /// `None` while loading.
    pub microphones: Option<Vec<Microphone>>,
    pub models: Option<Vec<Model>>,
    pub engine: Option<EngineStatus>,
    pub hotkeys: HotkeyHealth,
    pub replacements: Option<Replacements>,
    pub gpu: Option<Gpu>,
    /// The words of a dictation while it runs (`scribe:partial-transcript`).
    pub live: Option<String>,
    /// The last Insert, Copy or dictation output (`lastOutput`).
    pub last_output: Option<OutputResult>,
    pub busy: Option<Busy>,
    /// A settings fix is being saved (`savingSettings`).
    pub saving: bool,
    /// Today's `saveError`, shown with Refresh until the next action.
    pub error: Option<String>,
    pub zone: Zone,
}

/// A settings fix that is running, and the settings to put back.
#[derive(Clone, Debug)]
pub struct Save {
    pub fix: Fix,
    pub before: AppSettings,
}

impl HomeModel {
    pub fn new(zone: Zone) -> Self {
        Self {
            zone,
            ..Self::default()
        }
    }

    pub fn status(&self) -> AppStatus {
        self.status.clone().unwrap_or(AppStatus::Idle)
    }

    /// Recording, stopping or transcribing: the live card takes the last
    /// transcript's place.
    pub fn dictating(&self) -> bool {
        matches!(
            self.status(),
            AppStatus::Recording | AppStatus::Stopping | AppStatus::Transcribing
        )
    }

    /// The dashboard data arrived (the page opened, Refresh, an event).
    pub fn follow(&mut self, dashboard: Dashboard) {
        // An error shown before the first read (the read failed) goes
        // with the page it stood in for.
        if !self.loaded {
            self.error = None;
        }
        self.loaded = true;
        self.status = Some(dashboard.status);
        if !self.saving {
            self.settings = dashboard.settings;
        }
        self.last = dashboard.last;
        self.stats = dashboard.stats;
        self.half_year = dashboard
            .days
            .map(|days| Arc::new(HalfYear::of(&days, dashboard.today)));
    }

    /// The engine's state moved (`scribe:app-state`).
    pub fn status_changed(&mut self, status: AppStatus) {
        if status == AppStatus::Idle {
            self.live = None;
        }
        self.status = Some(status);
    }

    /// The stored settings changed elsewhere. A save that is running wins.
    pub fn settings_changed(&mut self, settings: AppSettings) {
        if !self.saving {
            self.settings = settings;
        }
    }

    /// An action on the last transcript starts: nothing when one runs or
    /// there is none.
    pub fn begin(&mut self, busy: Busy) -> bool {
        if self.busy.is_some() || self.last.is_none() {
            return false;
        }
        self.busy = Some(busy);
        self.error = None;
        true
    }

    /// Insert or Copy answered.
    pub fn output(&mut self, answer: Result<OutputResult, CommandError>) {
        self.busy = None;
        match answer {
            Ok(result) => {
                if let Some(error) = &result.clipboard_restore_error {
                    self.error = Some(error.clone());
                }
                self.last_output = Some(result);
            }
            Err(error) => self.error = Some(error_text(&error)),
        }
    }

    /// Clear answered.
    pub fn cleared(&mut self, answer: Result<(), CommandError>) {
        self.busy = None;
        if let Err(error) = answer {
            self.error = Some(error_text(&error));
        }
    }

    /// A fix was clicked: shown at once, and the save to run, or `None`
    /// when nothing changes or a save runs.
    pub fn fix(&mut self, fix: Fix) -> Option<Save> {
        if self.saving || !self.loaded || !fix.changes(&self.settings) {
            return None;
        }
        let before = self.settings.clone();
        self.error = None;
        self.saving = true;
        fix.apply(&mut self.settings);
        Some(Save { fix, before })
    }

    /// A job of the page's stopped unexpectedly (a panic, contained): what
    /// it was running ends, and the error line offers Refresh, which reads
    /// everything again (the stored settings included).
    pub fn job_failed(&mut self) {
        self.busy = None;
        self.saving = false;
        self.error = Some(crate::friendly_error::NOTHING_TO_SHOW.to_string());
    }

    /// The fix's answer: the stored settings, or the refusal (the setting
    /// goes back and the error line says why).
    pub fn saved(&mut self, save: Save, answer: Result<AppSettings, CommandError>) {
        self.saving = false;
        match answer {
            Ok(stored) => self.settings = stored,
            Err(error) => {
                save.fix.undo(&mut self.settings, &save.before);
                self.error = Some(error_text(&error));
            }
        }
    }

    // ---- what is shown ---------------------------------------------------

    pub fn speech(&self) -> Speech {
        speech(
            self.models.as_deref(),
            self.settings.selected_model_id.as_deref(),
        )
    }

    /// The banner, once the page has loaded.
    pub fn banner(&self) -> Option<Banner> {
        if !self.loaded {
            return None;
        }
        match self.speech() {
            Speech::Ready => None,
            Speech::Downloading(name) => Some(Banner {
                title: format!("{name} is downloading"),
                detail: "You can dictate as soon as it's done.".into(),
                button: "See progress",
            }),
            Speech::Choose => Some(Banner {
                title: "Choose a speech model to start dictating".into(),
                detail: "The chosen model is not on this device, but another one is.".into(),
                button: "Choose a model",
            }),
            Speech::Needed => Some(Banner {
                title: "Download a model to start dictating".into(),
                detail: "Transcription needs a local speech model on this device.".into(),
                button: "Get a model",
            }),
        }
    }

    /// The Status card: what the engine is doing, or, before a dictation,
    /// what one still needs. A value longer than "Ready for dictation" is
    /// cut off in a window 960 px wide (the `compact` pictures).
    fn status_card(&self, microphone: &Resolved) -> Card {
        let status = self.status();
        let waiting = matches!(
            status,
            AppStatus::Idle | AppStatus::Ready | AppStatus::Error
        );
        let needs = |value: &str, action, target| Card {
            label: "Status",
            value: value.into(),
            dot: Dot::Warning,
            action,
            target: Some(target),
            ..Card::default()
        };
        const MODELS: &str = "Open Models and language";
        match self.speech() {
            Speech::Needed | Speech::Choose if waiting => {
                needs("Needs a model", MODELS, Page::ModelsLanguage)
            }
            Speech::Downloading(_) if waiting => {
                needs("Getting the model", MODELS, Page::ModelsLanguage)
            }
            _ if waiting && *microphone == Resolved::None => {
                needs("No microphone", "Open Microphone", Page::Microphone)
            }
            _ => Card {
                label: "Status",
                value: status_value(&status).into(),
                action: "Open Dictation settings",
                target: Some(Page::Dictation),
                ..Card::default()
            },
        }
    }

    fn parakeet(&self) -> bool {
        self.settings.selected_model_id.as_deref() == Some(PARAKEET_V3_ID)
    }

    /// The four status cards, in today's order.
    pub fn cards(&self) -> [Card; 4] {
        let microphone = resolve_microphone(
            self.microphones.as_deref(),
            self.settings.selected_mic_id.as_deref(),
        );
        let (mic_value, dot, fell_back, quiet) = match &microphone {
            Resolved::Loading => ("-".to_string(), Dot::Neutral, false, String::new()),
            Resolved::None => (
                NO_MICROPHONE.to_string(),
                Dot::Warning,
                false,
                String::new(),
            ),
            Resolved::Device {
                microphone,
                fell_back,
            } => (
                clean_mic_name(&microphone.name),
                Dot::Success,
                *fell_back,
                if *fell_back {
                    "Make this my microphone".to_string()
                } else {
                    String::new()
                },
            ),
        };
        let selected = self.settings.selected_model_id.as_deref();
        let engine = self
            .engine
            .as_ref()
            .filter(|e| e.model_id.as_deref() == selected && selected.is_some());
        let model_name = engine
            .and_then(|e| e.model_name.clone())
            .or_else(|| {
                self.models
                    .as_ref()
                    .and_then(|m| m.iter().find(|m| Some(m.id.as_str()) == selected))
                    .map(|m| m.name.clone())
            })
            .or_else(|| selected.map(str::to_string))
            .unwrap_or_else(|| "Choose a model".into());
        let engine_name = if self.parakeet() {
            "Parakeet"
        } else {
            "Whisper"
        };
        // About the model the card names, which another one's download is not.
        let downloading = self
            .models
            .iter()
            .flatten()
            .any(|m| Some(m.id.as_str()) == selected && m.downloading);
        let model_detail = match (self.speech(), engine) {
            (Speech::Ready, Some(e)) => format!("{engine_name} · {}", engine_state_label(e)),
            (Speech::Ready, None) => engine_name.to_string(),
            _ if selected.is_none() => String::new(),
            _ if downloading => "Downloading".into(),
            _ => "Not downloaded".into(),
        };
        let after = match self.settings.output_mode {
            OutputMode::AutoPaste | OutputMode::CopyAndPaste => "Insert at cursor",
            OutputMode::CopyClipboard => "Copy only",
            OutputMode::SaveOnly => "Save only",
        };
        [
            self.status_card(&microphone),
            Card {
                label: "Microphone",
                value: mic_value,
                detail: if fell_back {
                    "Saved mic not connected".into()
                } else {
                    String::new()
                },
                dot,
                quiet,
                action: "Open Microphone",
                target: Some(Page::Microphone),
            },
            Card {
                label: "Model",
                value: model_name,
                detail: model_detail,
                action: "Open Models and language",
                target: Some(Page::ModelsLanguage),
                ..Card::default()
            },
            Card {
                label: "After dictation",
                value: after.into(),
                action: "Open Dictation settings",
                target: Some(Page::Dictation),
                ..Card::default()
            },
        ]
    }

    /// The microphone "Make this my microphone" saves: the one in use.
    pub fn fallback_microphone(&self) -> Option<String> {
        match resolve_microphone(
            self.microphones.as_deref(),
            self.settings.selected_mic_id.as_deref(),
        ) {
            Resolved::Device {
                microphone,
                fell_back: true,
            } => Some(microphone.id),
            _ => None,
        }
    }

    /// The five setup cells (`SetupStrip`).
    pub fn cells(&self) -> Vec<Cell> {
        let s = &self.settings;
        let gpu_off = s.gpu_acceleration == GpuAcceleration::Off;
        let gpu_available = self.gpu.as_ref().is_some_and(|g| g.available);
        let gpu_name = self.gpu.as_ref().and_then(|g| g.name.clone());
        let hint = s.vocabulary_prompt.trim().chars().count();
        let replacements = self.replacements.unwrap_or_default();
        let keep = if self.parakeet() {
            s.keep_parakeet_loaded
        } else {
            s.keep_whisper_loaded
        };
        let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
        let words = if self.parakeet() {
            Cell {
                key: "words",
                label: "Custom words",
                value: "Not used".into(),
                tone: Tone::Muted,
                target: Page::Words,
                title: "Parakeet can't take a word list. Replacements still work.".into(),
                fix: None,
            }
        } else {
            Cell {
                key: "words",
                label: "Custom words",
                value: if hint > 0 {
                    format!("{hint} / {HINT_CHAR_LIMIT}")
                } else {
                    "None".into()
                },
                tone: if hint > HINT_CHAR_LIMIT {
                    Tone::Warn
                } else {
                    Tone::Plain
                },
                target: Page::Words,
                title: if hint > HINT_CHAR_LIMIT {
                    "Too long: Whisper won't see the end.".into()
                } else {
                    "Names and jargon Whisper expects.".into()
                },
                fix: None,
            }
        };
        vec![
            Cell {
                key: "gpu",
                label: "GPU",
                value: on_off(!gpu_off),
                tone: Tone::Plain,
                target: Page::ModelsLanguage,
                title: if gpu_off && gpu_available {
                    format!(
                        "{} is available and much faster for the bigger models.",
                        gpu_name.as_deref().unwrap_or("A graphics card")
                    )
                } else if gpu_off {
                    "Transcribing on the processor.".into()
                } else {
                    "Transcribing on the graphics card when it can.".into()
                },
                fix: (gpu_off && gpu_available).then_some(("Turn on", Fix::GpuOn)),
            },
            words,
            Cell {
                key: "replacements",
                label: "Replacements",
                value: replacements.rows.to_string(),
                tone: if replacements.skipped > 0 {
                    Tone::Warn
                } else {
                    Tone::Plain
                },
                target: Page::Words,
                title: "Fixes applied to every transcript, with any model.".into(),
                fix: None,
            },
            Cell {
                key: "loaded",
                label: "Model kept loaded",
                value: on_off(keep),
                tone: Tone::Plain,
                target: Page::ModelsLanguage,
                title: if keep {
                    "Dictation starts at once.".into()
                } else {
                    "Saves memory; the first dictation after a pause is slower.".into()
                },
                fix: None,
            },
            Cell {
                key: "live",
                label: "Live transcription",
                value: on_off(s.incremental_transcription_enabled),
                tone: Tone::Plain,
                target: Page::Microphone,
                title: "Transcribes while you talk, so text is ready when you stop.".into(),
                fix: (!s.incremental_transcription_enabled).then_some(("Turn on", Fix::LiveOn)),
            },
        ]
    }

    /// The six numbers (`StatsRow`).
    pub fn stats(&self) -> Vec<Stat> {
        let st = &self.stats;
        let items: [(&'static str, String); 6] = [
            ("Words today", format_number(u64::from(st.words_today))),
            (
                "Dictations today",
                format_number(u64::from(st.dictations_today)),
            ),
            (
                "Speaking speed",
                match st.average_wpm {
                    None => "None".into(),
                    Some(wpm) => format!("{} wpm", format_number(wpm.round().max(0.0) as u64)),
                },
            ),
            (
                "Transcribe time",
                optional_duration(st.average_transcription_latency_ms),
            ),
            (
                "Recording time",
                optional_duration(st.average_recording_duration_ms),
            ),
            ("Total words", format_number(st.total_words_transcribed)),
        ];
        items
            .into_iter()
            .map(|(label, value)| {
                let (number, unit) = split_unit(&value);
                Stat {
                    label,
                    number,
                    unit,
                }
            })
            .collect()
    }

    /// The Last transcript card's heading.
    pub fn last_heading(&self) -> String {
        match &self.last {
            Some(_) => format!(
                "Paste it again with {}",
                format_hotkey(&self.settings.hotkeys.paste_last_transcript)
            ),
            None => "Nothing yet".into(),
        }
    }

    /// The card's badge: what happened to this transcript when known, else
    /// what the settings will do. None without a transcript: nothing was
    /// done with a clipboard.
    pub fn clipboard_label(&self) -> &'static str {
        match (&self.last, &self.last_output) {
            (None, _) => "",
            (Some(t), Some(out)) if out.transcript_id == t.id => clipboard_outcome(out),
            _ => clipboard_status(&self.settings),
        }
    }

    /// The four chips under the transcript.
    pub fn meta(&self) -> Vec<String> {
        let Some(t) = &self.last else {
            return Vec::new();
        };
        vec![
            format_count(u64::from(t.word_count), "word"),
            format_duration(t.duration_ms),
            t.model_id
                .clone()
                .unwrap_or_else(|| "No model recorded".into()),
            format_date_time(t.created_at, self.zone),
        ]
    }

    /// The hotkey rows Home lists, and what Q and A do under Toggle dictation,
    /// which is the only one both are true of: with Hold to talk's Ctrl+Win
    /// down Windows keeps Q for itself. A copy without global hotkeys
    /// takes no letters.
    pub fn hotkey_rows(&self) -> Vec<HotkeyRow> {
        let mut rows = self.action_rows();
        let toggle = hotkey_label(HotkeyAction::ToggleDictation);
        if !self.hotkeys.off
            && !self.hotkeys.managed_by_desktop
            && let Some(at) = rows.iter().position(|r| r.label == toggle)
        {
            let [label, tip] = if audio_pastes(&self.settings) {
                LETTERS
            } else {
                LETTER_Q
            };
            rows.insert(
                at + 1,
                HotkeyRow {
                    label,
                    keys: String::new(),
                    failed: false,
                    tip,
                    under: true,
                },
            );
        }
        rows
    }

    /// The rows of the engine's own hotkeys.
    fn action_rows(&self) -> Vec<HotkeyRow> {
        let s = &self.settings;
        let desktop = self.hotkeys.managed_by_desktop;
        HOTKEY_ORDER
            .into_iter()
            .filter(|a| *a != HotkeyAction::TransformSelection || s.notes_analysis_enabled)
            .filter(|a| HOME_HOTKEYS.contains(a) || self.hotkey_failed(*a))
            .map(|action| {
                let failed = self.hotkey_failed(action);
                let keys = if desktop {
                    self.hotkeys
                        .system_triggers
                        .iter()
                        .find(|(a, _)| *a == action)
                        .map(|(_, k)| k.clone())
                        .unwrap_or_else(|| "Not set".into())
                } else {
                    format_hotkey(hotkey_value(s, action))
                };
                HotkeyRow {
                    label: hotkey_label(action),
                    keys,
                    failed,
                    tip: match (failed, desktop) {
                        (false, _) => "",
                        (true, true) => "Your desktop hasn't assigned keys to this yet.",
                        (true, false) => {
                            "Not registered. Another app may already use this shortcut."
                        }
                    },
                    under: false,
                }
            })
            .collect()
    }

    /// Whether `action`'s shortcut failed to register. In a copy that takes
    /// no global hotkeys none did: nothing else holds them.
    fn hotkey_failed(&self, action: HotkeyAction) -> bool {
        !self.hotkeys.off && self.hotkeys.failed.contains(&action)
    }

    /// Whether the note under the hotkeys is a warning (a shortcut that
    /// failed); the line of a copy without global hotkeys is not.
    pub fn hotkey_note_warns(&self) -> bool {
        !self.hotkeys.off && !self.hotkeys.failed.is_empty()
    }

    /// `failedHotkeysNote`, or empty; in a copy that takes no global
    /// hotkeys, the Hotkeys page's line for it instead (today's app always
    /// takes them, so it has no such line).
    pub fn hotkey_note(&self) -> String {
        if self.hotkeys.off {
            return crate::pages::hotkeys::model::HOTKEYS_OFF.into();
        }
        let count = self.hotkeys.failed.len();
        match (count, self.hotkeys.managed_by_desktop) {
            (0, _) => String::new(),
            (1, true) => "One hotkey has no keys from your desktop yet. See Hotkeys.".into(),
            (n, true) => format!("{n} hotkeys have no keys from your desktop yet. See Hotkeys."),
            (1, false) => "One hotkey isn't working. Another app may use it.".into(),
            (n, false) => format!("{n} hotkeys aren't working. Another app may use them."),
        }
    }

    /// Whether the GPU probe is worth asking for (only when the GPU is off).
    pub fn wants_gpu(&self) -> bool {
        self.loaded && self.settings.gpu_acceleration == GpuAcceleration::Off && self.gpu.is_none()
    }
}

/// "148 wpm" -> ("148", "wpm"), as today's `/^([\d.,]+)\s*([a-z]+)$/i`;
/// anything else is all number.
pub fn split_unit(value: &str) -> (String, String) {
    let digits: String = value
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .collect();
    let rest = value[digits.len()..].trim_start();
    if !digits.is_empty() && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphabetic()) {
        (digits, rest.to_string())
    } else {
        (value.to_string(), String::new())
    }
}
