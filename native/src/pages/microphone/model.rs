//! What the Microphone page shows, decided as today's window decides it,
//! with no toolkit in it: today's `MicrophoneView` (`app/src/views/Audio.tsx`)
//! with the helpers it uses (`cleanMicName`, `resolveMicrophone` and
//! `microphoneDisplayName` in `lib/format.ts`, `commandErrorMessage` and
//! `isMicrophoneOffError` in `backend.ts`, `MsInput` and `formatMsReadable`),
//! the waveform (`Waveform` in `components/transcript.tsx`, the pill's engine
//! in `crate::wave`), and how a change is saved (`updateSettings` in
//! `App.tsx`): shown at once, every control waits while the save runs, a
//! refused save puts the setting back and says why on the error line.

use scribe_core::error::CommandError;

use super::engine::{Change, Field, Mic, MicSettings, Switch};
use crate::wave::{BAR_ATTACK, BAR_COUNT, BAR_DECAY, BAR_MIN_SCALE, envelope, perceptual_level};

/// How long a test clip records (`recordTestClip(1600)`).
pub const TEST_CLIP_MS: u64 = 1600;

/// The microphone-off codes the engine has already announced with its cue
/// and notification (`MICROPHONE_OFF_CODES` in `app/src/backend.ts`), so the
/// page says nothing more for them.
pub const MICROPHONE_OFF_CODES: [&str; 6] = [
    "microphone_muted",
    "microphone_access_off",
    "microphone_blocked",
    "no_microphone_selected",
    "microphone_silent",
    "microphone_lost",
];

pub fn is_microphone_off(error: &CommandError) -> bool {
    MICROPHONE_OFF_CODES.contains(&error.code.as_str())
}

/// Today's friendly words for an error code (`friendlyCommandErrorMessage`
/// in `app/src/backend.ts`), in their Windows wording: the native shell runs
/// on Windows only.
fn friendly(code: &str) -> Option<&'static str> {
    Some(match code {
        "no_microphone_selected" => {
            "Choose a microphone before recording, or switch back to the default input device."
        }
        "microphone_permission_denied" => {
            "Windows denied microphone access. Enable microphone permission for Scribe in Windows privacy settings."
        }
        "microphone_unavailable" => {
            "The selected microphone is unavailable. Reconnect it or choose another input device."
        }
        "recording_failed" => "Recording failed. Check the selected microphone, then try again.",
        "recording_not_active" => "No recording is currently active. Start a new dictation first.",
        "recording_not_transcribable" => {
            "This recording cannot be transcribed. Record again and let the capture finish normally."
        }
        "audio_too_short" => {
            "The recording was too short. Hold the hotkey a little longer and try again."
        }
        "whisper_model_missing" => {
            "The selected speech model is missing. Re-download the model or choose another downloaded model."
        }
        "missing_whisper_executable" => {
            "The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/windows/whisper-cli.exe."
        }
        "whisper_transcription_failed" => {
            "Whisper transcription failed. Try again or choose another model."
        }
        "empty_transcript" => {
            "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved."
        }
        "model_download_failed" => {
            "Model download failed. Check your connection and retry the download."
        }
        "model_checksum_mismatch" => {
            "The downloaded model failed verification. Delete it and retry the download."
        }
        "model_download_in_progress" => {
            "That model is already downloading. Wait for it to finish or cancel it first."
        }
        "autostart_failed" => {
            "Windows rejected the startup registration, so Launch at startup was not changed. Try again or check Windows startup settings."
        }
        "autostart_dev_build" => {
            "This is a development build, so Launch at startup was not changed. Install Scribe to use it."
        }
        "hotkey_registration_failed" => {
            "Could not register the hotkey. Another app may be using it; choose a different shortcut."
        }
        "paste_failed" => {
            "Paste failed. Focus the target app and try again, or switch paste method in Settings."
        }
        "clipboard_restore_failed" => {
            "The transcript was pasted, but clipboard restore failed. Check your clipboard contents before continuing."
        }
        "app_database_error" => {
            "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder."
        }
        "app_data_dir_unavailable" => {
            "Scribe could not locate its app data folder. Check Windows profile permissions and restart."
        }
        _ => return None,
    })
}

/// Today's `commandErrorMessage`: the friendly words for the code, else the
/// message, else the code.
pub fn error_text(error: &CommandError) -> String {
    if let Some(words) = friendly(&error.code) {
        return words.to_string();
    }
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

/// `cleanMicName`: Windows wraps capture devices as "Microphone (Realtek(R)
/// Audio)"; the inner name is shown.
pub fn clean_mic_name(name: &str) -> String {
    // `/^microphone\s*\((.+)\)\s*$/i` on the trimmed name.
    let trimmed = name.trim();
    if let Some(head) = trimmed.get(..10)
        && head.eq_ignore_ascii_case("microphone")
        && let Some(rest) = trimmed[10..].trim_start().strip_prefix('(')
        && let Some(inner) = rest.trim_end().strip_suffix(')')
        && !inner.is_empty()
    {
        return inner.trim().to_string();
    }
    trimmed.to_string()
}

/// Which microphone a recording will use (`resolveMicrophone`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// The list is not known yet, or could not be read.
    Loading,
    None,
    Device {
        mic: Mic,
        fell_back: bool,
    },
}

pub fn resolve(mics: Option<&[Mic]>, selected: Option<&str>) -> Resolved {
    let Some(mics) = mics else {
        return Resolved::Loading;
    };
    if let Some(selected) = selected
        && let Some(saved) = mics.iter().find(|m| m.id == selected || m.name == selected)
    {
        return Resolved::Device {
            mic: saved.clone(),
            fell_back: false,
        };
    }
    match mics.iter().find(|m| m.is_default).or(mics.first()) {
        None => Resolved::None,
        Some(mic) => Resolved::Device {
            mic: mic.clone(),
            fell_back: selected.is_some(),
        },
    }
}

/// `microphoneDisplayName`.
pub fn display_name(resolved: &Resolved) -> String {
    match resolved {
        Resolved::Loading => "-".into(),
        Resolved::None => "No microphone found".into(),
        Resolved::Device { mic, .. } => clean_mic_name(&mic.name),
    }
}

/// `formatMsReadable`: "1.6 s", "1 min 30 s", "10 min".
pub fn readable_ms(ms: f64) -> String {
    if !ms.is_finite() || ms <= 0.0 {
        return "0 s".into();
    }
    let seconds = ms / 1000.0;
    if seconds < 60.0 {
        // `Number(x.toFixed(1))`: one decimal, none when it is zero.
        let tenths = (seconds * 10.0).round() / 10.0;
        return if tenths.fract() == 0.0 {
            format!("{} s", tenths as u64)
        } else {
            format!("{tenths:.1} s")
        };
    }
    let minutes = (seconds / 60.0).floor();
    let rest = (seconds - minutes * 60.0).round();
    if rest > 0.0 {
        format!("{} min {} s", minutes as u64, rest as u64)
    } else {
        format!("{} min", minutes as u64)
    }
}

const OFF_AUTO_STOP: &str = "Off because Auto-stop on silence is off.";
const OFF_LIVE: &str = "Off because Live transcription is off.";
const OFF_SPLIT: &str = "Off because Split on pause is off.";

/// "Off because …" under a field another setting turns off (`blockedBy`).
pub fn field_blocked(field: Field, s: &MicSettings) -> Option<&'static str> {
    match field {
        Field::AutoStopPause | Field::AnyStop => (!s.auto_stop).then_some(OFF_AUTO_STOP),
        Field::SplitPause => {
            if !s.live {
                Some(OFF_LIVE)
            } else if !s.split_on_pause {
                Some(OFF_SPLIT)
            } else {
                None
            }
        }
        Field::LongestPhrase => (!s.live).then_some(OFF_LIVE),
        Field::Shortest | Field::HardStop => None,
    }
}

/// The same for a switch: only "Split on pause" has one.
pub fn switch_blocked(switch: Switch, s: &MicSettings) -> Option<&'static str> {
    match switch {
        Switch::SplitOnPause => (!s.live).then_some(OFF_LIVE),
        _ => None,
    }
}

/// A field's `min` and `max` (`MsInput`'s props).
pub fn bounds(field: Field, s: &MicSettings) -> (u32, Option<u32>) {
    match field {
        Field::AutoStopPause => (1000, None),
        Field::SplitPause => (200, Some(10_000)),
        Field::LongestPhrase => (10_000, Some(25_000)),
        Field::Shortest => (1, None),
        Field::AnyStop => (s.shortest_ms, None),
        Field::HardStop => (60_000, Some(3_600_000)),
    }
}

/// The words after a row's description, behind "More" (`more`).
pub fn more(field: Field) -> Option<&'static str> {
    match field {
        Field::SplitPause => Some(
            "Higher means fewer stray periods mid-sentence, with a little more delay (200 to 10000 ms).",
        ),
        Field::LongestPhrase => {
            Some("The speech model handles about 30 seconds at once (10000 to 25000 ms).")
        }
        Field::AnyStop => Some("Nobody is cut off while talking. 600000 ms is 10 minutes."),
        Field::HardStop => {
            Some("It stops even mid-sentence. 1800000 ms is 30 minutes (60000 to 3600000).")
        }
        _ => None,
    }
}

/// The waveform's bars: the pill's engine (`crate::wave`) as the page's
/// `Waveform` runs it, which empties the history (and only the history)
/// when a recording ends, so the bars ease back to rest.
#[derive(Clone, Debug, PartialEq)]
pub struct Bars {
    history: Vec<f32>,
    display: [f32; BAR_COUNT],
    env: [f32; BAR_COUNT],
}

impl Default for Bars {
    fn default() -> Self {
        Self {
            history: vec![0.0; BAR_COUNT],
            display: [0.0; BAR_COUNT],
            env: envelope(),
        }
    }
}

impl Bars {
    pub fn push_rms(&mut self, rms: f32) {
        self.history.push(perceptual_level(rms));
        if self.history.len() > BAR_COUNT {
            self.history.remove(0);
        }
    }

    /// The level history back to silence (a recording ended).
    pub fn rest(&mut self) {
        self.history.iter_mut().for_each(|v| *v = 0.0);
    }

    /// One animation frame; returns the scales, rounded as `toFixed(3)`.
    pub fn tick(&mut self) -> [f32; BAR_COUNT] {
        for i in 0..BAR_COUNT {
            let target = BAR_MIN_SCALE
                + self.history.get(i).copied().unwrap_or(0.0) * self.env[i] * (1.0 - BAR_MIN_SCALE);
            let current = self.display[i];
            let rate = if target > current {
                BAR_ATTACK
            } else {
                BAR_DECAY
            };
            self.display[i] = current + (target - current) * rate;
        }
        self.scales()
    }

    pub fn scales(&self) -> [f32; BAR_COUNT] {
        self.display.map(|v| (v * 1000.0).round() / 1000.0)
    }

    /// Nothing moves any more: every bar drawn at its resting height.
    pub fn settled(&self) -> bool {
        self.history.iter().all(|v| *v == 0.0)
            && self
                .scales()
                .iter()
                .all(|v| (*v - BAR_MIN_SCALE).abs() < 0.0005)
    }

    /// Drawn at rest from the start (what the first frames reach).
    pub fn at_rest() -> Self {
        Self {
            display: [BAR_MIN_SCALE; BAR_COUNT],
            ..Self::default()
        }
    }
}

/// A save to run, and how to undo it if the engine refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub change: Change,
    pub undo: Change,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MicrophoneModel {
    pub settings: MicSettings,
    /// A save is running: every control waits (`savingSettings`).
    pub saving: bool,
    /// The last save's refusal (today's `saveError`), until the next save.
    pub error: Option<String>,
    pub mics: Vec<Mic>,
    /// The list is being read (`microphonesLoading`; true when the page
    /// opens, as today's).
    pub mics_loading: bool,
    /// The list could not be read, a test failed, or the engine reported a
    /// recording error (`microphonesError`).
    pub mics_error: Option<String>,
    /// The meter's level, 0 to 100 (`audioLevel`).
    pub level: u32,
    pub testing: bool,
    /// A clip was recorded since the page opened (`hasTestClip`).
    pub has_clip: bool,
    pub playing: bool,
    /// Why the clip did not play (`testClipError`).
    pub clip_error: Option<String>,
    /// What each millisecond field holds while it is edited.
    pub drafts: [String; 6],
    pub bars: Bars,
}

impl Default for MicrophoneModel {
    fn default() -> Self {
        let settings = MicSettings::default();
        let drafts = Field::ALL.map(|f| settings.ms(f).to_string());
        Self {
            settings,
            saving: false,
            error: None,
            mics: Vec::new(),
            mics_loading: true,
            mics_error: None,
            level: 0,
            testing: false,
            has_clip: false,
            playing: false,
            clip_error: None,
            drafts,
            bars: Bars::at_rest(),
        }
    }
}

/// The badge beside "Input".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Ready,
    Scanning,
    NeedsAttention,
}

impl Badge {
    pub fn text(self) -> &'static str {
        match self {
            Badge::Ready => "Ready",
            Badge::Scanning => "Scanning",
            Badge::NeedsAttention => "Needs attention",
        }
    }
}

impl MicrophoneModel {
    /// Takes stored settings; a field whose value changed shows it (today's
    /// `MsInput` follows its `value`), the others keep what is typed.
    pub fn set_settings(&mut self, settings: MicSettings) {
        for field in Field::ALL {
            if settings.ms(field) != self.settings.ms(field) {
                self.drafts[field.index()] = settings.ms(field).to_string();
            }
        }
        self.settings = settings;
    }

    /// The user changed a setting: shown at once, and the save to run, or
    /// `None` when nothing changes or a save is already running.
    pub fn change(&mut self, change: Change) -> Option<Save> {
        if self.saving {
            return None;
        }
        let undo = match &change {
            Change::Mic(_) => Change::Mic(self.settings.selected_mic_id.clone()),
            Change::Switch(s, _) => Change::Switch(*s, self.settings.switch(*s)),
            Change::Ms(f, _) => Change::Ms(*f, self.settings.ms(*f)),
        };
        if undo == change {
            return None;
        }
        self.error = None;
        self.saving = true;
        let mut next = self.settings.clone();
        next.apply(&change);
        self.set_settings(next);
        Some(Save { change, undo })
    }

    /// The save's answer: the stored settings, or the refusal.
    pub fn saved(&mut self, save: &Save, answer: Result<MicSettings, CommandError>) {
        self.saving = false;
        match answer {
            Ok(stored) => self.set_settings(stored),
            Err(error) => {
                let mut back = self.settings.clone();
                back.apply(&save.undo);
                self.set_settings(back);
                self.error = Some(error_text(&error));
            }
        }
    }

    /// The stored settings changed elsewhere. A save that is running wins:
    /// its answer comes next.
    pub fn follow(&mut self, settings: MicSettings) {
        if !self.saving {
            self.set_settings(settings);
        }
    }

    /// A field's text as typed: digits only (`replace(/[^0-9]/g, "")`).
    pub fn edit(&mut self, field: Field, text: &str) -> String {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        self.drafts[field.index()] = digits.clone();
        digits
    }

    /// The field lost the focus or Enter was pressed (`MsInput`'s
    /// `commit`): an empty field shows the stored value again; a number is
    /// kept within the field's bounds and saved when it differs.
    pub fn commit(&mut self, field: Field) -> Option<Save> {
        let value = self.settings.ms(field);
        let text = self.drafts[field.index()].trim().to_string();
        let Ok(parsed) = text.parse::<u128>() else {
            self.drafts[field.index()] = value.to_string();
            return None;
        };
        let (min, max) = bounds(field, &self.settings);
        let mut next = parsed.max(u128::from(min));
        if let Some(max) = max {
            next = next.min(u128::from(max));
        }
        let next = u32::try_from(next).unwrap_or(u32::MAX);
        self.drafts[field.index()] = next.to_string();
        if next == value {
            return None;
        }
        self.change(Change::Ms(field, next))
    }

    /// What a recording will use, from the list as far as it is known.
    pub fn resolved(&self) -> Resolved {
        let known = self.mics_error.is_none() && !(self.mics_loading && self.mics.is_empty());
        resolve(
            known.then_some(self.mics.as_slice()),
            self.settings.selected_mic_id.as_deref(),
        )
    }

    /// "Default input device (FIFINE Microphone)".
    pub fn default_label(&self) -> String {
        match self.mics.iter().find(|m| m.is_default) {
            Some(mic) => format!("Default input device ({})", clean_mic_name(&mic.name)),
            None => "Default input device".into(),
        }
    }

    /// The line under "Input": the device a recording will use.
    pub fn shown_name(&self) -> String {
        let resolved = self.resolved();
        if matches!(resolved, Resolved::Device { .. }) && self.settings.selected_mic_id.is_none() {
            self.default_label()
        } else {
            display_name(&resolved)
        }
    }

    /// The note when the saved microphone is not connected.
    pub fn fallback(&self) -> Option<String> {
        match self.resolved() {
            Resolved::Device {
                mic,
                fell_back: true,
            } => Some(format!(
                "Your saved microphone isn't connected, so Scribe records with {} instead.",
                if mic.is_default {
                    "the default microphone"
                } else {
                    "the first microphone it finds"
                }
            )),
            _ => None,
        }
    }

    pub fn badge(&self) -> Badge {
        if self.mics_error.is_some() {
            Badge::NeedsAttention
        } else if self.mics_loading {
            Badge::Scanning
        } else {
            Badge::Ready
        }
    }

    /// The drop-down's options: the default device, then every device as
    /// the engine names it, " (default)" after the default one unless its
    /// name says so.
    pub fn options(&self) -> Vec<String> {
        let mut options = vec![self.default_label()];
        for mic in &self.mics {
            let tag = mic.is_default && !mic.name.to_lowercase().contains("default");
            options.push(if tag {
                format!("{} (default)", mic.name)
            } else {
                mic.name.clone()
            });
        }
        options
    }

    /// The option chosen: a saved, connected device, else the default.
    pub fn current(&self) -> usize {
        match (self.resolved(), &self.settings.selected_mic_id) {
            (
                Resolved::Device {
                    mic,
                    fell_back: false,
                },
                Some(_),
            ) => self
                .mics
                .iter()
                .position(|m| m.id == mic.id)
                .map_or(0, |i| i + 1),
            _ => 0,
        }
    }

    /// The device of option `index` (none for the default).
    pub fn option_id(&self, index: usize) -> Option<Option<String>> {
        match index {
            0 => Some(None),
            i => self.mics.get(i - 1).map(|m| Some(m.id.clone())),
        }
    }

    pub fn can_record(&self) -> bool {
        !self.testing && !self.mics_loading && self.mics_error.is_none()
    }

    pub fn can_play(&self) -> bool {
        self.has_clip && !self.playing && !self.testing
    }

    /// The meter's width, at least 4% (`Math.max(4, audioLevel)`).
    pub fn meter(&self) -> f32 {
        self.level.max(4) as f32 / 100.0
    }

    /// The engine's level, 0 to 1 (`Math.round(level * 100)`).
    pub fn set_level(&mut self, level: f32, rms: f32) {
        self.level = (level * 100.0).round().clamp(0.0, 100.0) as u32;
        self.bars.push_rms(rms);
    }

    /// The dictation state left Recording: the meter and the bars rest.
    pub fn rest(&mut self) {
        self.level = 0;
        self.bars.rest();
    }
}
