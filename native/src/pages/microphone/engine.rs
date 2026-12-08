//! What the Microphone page asks of the engine: the stored settings and
//! today's `patch_settings` (`app/src-tauri/src/commands/data.rs`, sent by
//! `actions.updateSettings` in `app/src/App.tsx`), and the three commands of
//! `app/src-tauri/src/commands/audio.rs` the page calls: `list_microphones`,
//! `record_test_clip` and `get_test_clip_audio`. [`CoreMicrophone`] is the
//! real engine, the bodies of those commands; a proof run gets the fixture
//! engine (`fixtures::FixtureMicrophone`) and the tests their own.

use scribe_core::{audio::MicrophoneInfo, core::Core, error::CommandError, settings::AppSettings};

/// An input device as the page shows it (`MicrophoneInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mic {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_available: bool,
}

impl Mic {
    pub fn from_info(info: &MicrophoneInfo) -> Self {
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            is_default: info.is_default,
            is_available: info.is_available,
        }
    }
}

/// The "Recording" card's switches, in today's order (the three rows, then
/// "Split on pause" under "Advanced timing").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Switch {
    SilenceTrim,
    AutoStop,
    Live,
    SplitOnPause,
}

impl Switch {
    pub const ALL: [Switch; 4] = [
        Switch::SilenceTrim,
        Switch::AutoStop,
        Switch::Live,
        Switch::SplitOnPause,
    ];

    /// The setting's camelCase name, as the frontend patches it.
    pub fn key(self) -> &'static str {
        match self {
            Switch::SilenceTrim => "silenceTrimEnabled",
            Switch::AutoStop => "silenceAutoStopEnabled",
            Switch::Live => "incrementalTranscriptionEnabled",
            Switch::SplitOnPause => "segmentPauseEnabled",
        }
    }

    /// The row's name, which is also the switch's accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Switch::SilenceTrim => "Silence trim",
            Switch::AutoStop => "Auto-stop on silence",
            Switch::Live => "Live transcription",
            Switch::SplitOnPause => "Split on pause",
        }
    }
}

/// The six millisecond fields under "Advanced timing", in today's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    AutoStopPause,
    SplitPause,
    LongestPhrase,
    Shortest,
    AnyStop,
    HardStop,
}

impl Field {
    pub const ALL: [Field; 6] = [
        Field::AutoStopPause,
        Field::SplitPause,
        Field::LongestPhrase,
        Field::Shortest,
        Field::AnyStop,
        Field::HardStop,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Field::AutoStopPause => "silenceAutoStopMs",
            Field::SplitPause => "segmentPauseMs",
            Field::LongestPhrase => "segmentMaxMs",
            Field::Shortest => "minRecordingMs",
            Field::AnyStop => "maxRecordingMs",
            Field::HardStop => "recordingCeilingMs",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Field::AutoStopPause => "Auto-stop pause (ms)",
            Field::SplitPause => "Pause before splitting (ms)",
            Field::LongestPhrase => "Longest phrase (ms)",
            Field::Shortest => "Shortest recording (ms)",
            Field::AnyStop => "Silence stops any recording after (ms)",
            Field::HardStop => "Hard stop (ms)",
        }
    }

    /// The field's own accessible name (today's `ariaLabel`).
    pub fn input_label(self) -> &'static str {
        match self {
            Field::AutoStopPause => "Auto-stop pause length in milliseconds",
            Field::SplitPause => "Pause length before splitting a phrase, in milliseconds",
            Field::LongestPhrase => "Maximum phrase length before forced split, in milliseconds",
            Field::Shortest => "Minimum duration in milliseconds",
            Field::AnyStop => "Length after which silence stops any recording, in milliseconds",
            Field::HardStop => "Hard stop length in milliseconds",
        }
    }

    pub fn index(self) -> usize {
        Field::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }
}

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicSettings {
    pub selected_mic_id: Option<String>,
    pub silence_trim: bool,
    pub auto_stop: bool,
    pub live: bool,
    pub split_on_pause: bool,
    pub auto_stop_ms: u32,
    pub split_pause_ms: u32,
    pub longest_phrase_ms: u32,
    pub shortest_ms: u32,
    pub any_stop_ms: u32,
    pub hard_stop_ms: u32,
}

impl MicSettings {
    pub fn from_settings(s: &AppSettings) -> Self {
        Self {
            selected_mic_id: s.selected_mic_id.clone(),
            silence_trim: s.silence_trim_enabled,
            auto_stop: s.silence_auto_stop_enabled,
            live: s.incremental_transcription_enabled,
            split_on_pause: s.segment_pause_enabled,
            auto_stop_ms: s.silence_auto_stop_ms,
            split_pause_ms: s.segment_pause_ms,
            longest_phrase_ms: s.segment_max_ms,
            shortest_ms: s.min_recording_ms,
            any_stop_ms: s.max_recording_ms,
            hard_stop_ms: s.recording_ceiling_ms,
        }
    }

    pub fn switch(&self, switch: Switch) -> bool {
        match switch {
            Switch::SilenceTrim => self.silence_trim,
            Switch::AutoStop => self.auto_stop,
            Switch::Live => self.live,
            Switch::SplitOnPause => self.split_on_pause,
        }
    }

    pub fn ms(&self, field: Field) -> u32 {
        match field {
            Field::AutoStopPause => self.auto_stop_ms,
            Field::SplitPause => self.split_pause_ms,
            Field::LongestPhrase => self.longest_phrase_ms,
            Field::Shortest => self.shortest_ms,
            Field::AnyStop => self.any_stop_ms,
            Field::HardStop => self.hard_stop_ms,
        }
    }

    /// Shows `change` (what a save does at once, before the engine answers).
    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::Mic(id) => self.selected_mic_id = id.clone(),
            Change::Switch(switch, on) => {
                let field = match switch {
                    Switch::SilenceTrim => &mut self.silence_trim,
                    Switch::AutoStop => &mut self.auto_stop,
                    Switch::Live => &mut self.live,
                    Switch::SplitOnPause => &mut self.split_on_pause,
                };
                *field = *on;
            }
            Change::Ms(field, value) => {
                let slot = match field {
                    Field::AutoStopPause => &mut self.auto_stop_ms,
                    Field::SplitPause => &mut self.split_pause_ms,
                    Field::LongestPhrase => &mut self.longest_phrase_ms,
                    Field::Shortest => &mut self.shortest_ms,
                    Field::AnyStop => &mut self.any_stop_ms,
                    Field::HardStop => &mut self.hard_stop_ms,
                };
                *slot = *value;
            }
        }
    }
}

impl Default for MicSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// One save, as today's page patches one setting at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// `selectedMicId`: a device's id, or none for the default device.
    Mic(Option<String>),
    Switch(Switch, bool),
    Ms(Field, u32),
}

impl Change {
    /// The setting's camelCase name.
    pub fn key(&self) -> &'static str {
        match self {
            Change::Mic(_) => "selectedMicId",
            Change::Switch(switch, _) => switch.key(),
            Change::Ms(field, _) => field.key(),
        }
    }

    /// What the frontend sends to `patch_settings`.
    pub fn patch(&self) -> serde_json::Map<String, serde_json::Value> {
        let value = match self {
            Change::Mic(id) => id.clone().map_or(serde_json::Value::Null, Into::into),
            Change::Switch(_, on) => (*on).into(),
            Change::Ms(_, ms) => (*ms).into(),
        };
        let mut patch = serde_json::Map::new();
        patch.insert(self.key().to_string(), value);
        patch
    }

    /// How a journal writes it: `set selectedMicId=usb`.
    pub fn describe(&self) -> String {
        let value = match self {
            Change::Mic(id) => id.clone().unwrap_or_else(|| "null".into()),
            Change::Switch(_, on) => on.to_string(),
            Change::Ms(_, ms) => ms.to_string(),
        };
        format!("set {}={value}", self.key())
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`MicrophoneController`).
pub trait MicrophoneEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<MicSettings, CommandError>;
    /// `patch_settings` with the one field: the stored settings after it.
    fn save(&self, change: &Change) -> Result<MicSettings, CommandError>;
    /// `list_microphones`.
    fn microphones(&self) -> Result<Vec<Mic>, CommandError>;
    /// `record_test_clip` of `ms` (it returns once the clip is recorded).
    fn record_test(&self, ms: u64) -> Result<(), CommandError>;
    /// `get_test_clip_audio`: the last test clip, a WAV file's bytes.
    fn test_clip(&self) -> Result<Vec<u8>, CommandError>;
}

/// The real engine's answers.
pub struct CoreMicrophone(pub Core);

impl MicrophoneEngine for CoreMicrophone {
    fn settings(&self) -> Result<MicSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(MicSettings::from_settings(&settings))
    }

    fn save(&self, change: &Change) -> Result<MicSettings, CommandError> {
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &change.patch())?;
        Ok(MicSettings::from_settings(&stored))
    }

    fn microphones(&self) -> Result<Vec<Mic>, CommandError> {
        let list = scribe_core::audio::list_microphones(&self.0)?;
        Ok(list.iter().map(Mic::from_info).collect())
    }

    fn record_test(&self, ms: u64) -> Result<(), CommandError> {
        scribe_core::audio::record_test_clip(&self.0, Some(ms)).map(|_| ())
    }

    fn test_clip(&self) -> Result<Vec<u8>, CommandError> {
        use base64::Engine as _;
        let encoded = scribe_core::audio::get_test_clip_audio(&self.0)?;
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| {
                CommandError::new(
                    "no_test_clip",
                    format!("The test clip could not be read. {error}"),
                )
            })
    }
}
