//! What the Home page asks of the engine: today's `getDashboardData`
//! (`get_app_state`, `get_settings`, `get_last_transcript`,
//! `get_basic_stats`), `list_microphones`, `list_models`,
//! `get_engine_status`, `get_hotkey_status`, `get_replacements`,
//! `probe_gpu_devices`, `paste_last_transcript`, `copy_last_transcript`,
//! `clear_last_transcript` and `patch_settings`
//! (`app/src-tauri/src/commands/`). Every one of those commands is a thin
//! wrapper over an engine function; [`CoreHome`] calls the same functions.
//! A proof run gets the fixture engine (`fixtures::FixtureHome`) and the
//! tests their own.

use scribe_core::{
    app_state::AppStatus,
    core::Core,
    dictation_worker::{DictationCommand, Outcome},
    error::CommandError,
    hotkeys::HotkeyAction,
    output::OutputResult,
    settings::{AppSettings, GpuAcceleration},
    speech_engine::EngineStatus,
    stats::BasicStats,
    transcript::Transcript,
};

/// `DashboardData` without the recent transcripts (Home never shows them).
#[derive(Clone, Debug)]
pub struct Dashboard {
    pub status: AppStatus,
    pub settings: AppSettings,
    pub last: Option<Transcript>,
    pub stats: BasicStats,
}

/// A microphone as Home needs it (`MicrophoneInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Microphone {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// A speech model as Home needs it (`ModelInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub selected: bool,
    /// `isModelDownloaded`: downloaded, selected, loaded or update available.
    pub downloaded: bool,
}

/// What Home takes from `get_hotkey_status` (`useHotkeyHealth`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotkeyHealth {
    /// Actions whose shortcut is bound but not registered.
    pub failed: Vec<HotkeyAction>,
    /// The desktop's GlobalShortcuts portal owns the keys (Wayland).
    pub managed_by_desktop: bool,
    /// The keys the desktop assigned, by action, when it owns them.
    pub system_triggers: Vec<(HotkeyAction, String)>,
}

/// What Home takes from `get_replacements`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Replacements {
    pub rows: usize,
    pub skipped: usize,
}

/// What Home takes from `probe_gpu_devices`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gpu {
    pub available: bool,
    /// The recommended card's name, else the first one's.
    pub name: Option<String>,
}

/// The one-click fixes Home saves (`actions.updateSettings`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// "Make this my microphone": `selectedMicId`.
    Microphone(String),
    /// GPU "Turn on": `gpuAcceleration: "auto"`.
    GpuOn,
    /// Live transcription "Turn on": `incrementalTranscriptionEnabled`.
    LiveOn,
}

impl Fix {
    /// The setting's camelCase name and value, as the frontend patches it.
    pub fn patch(&self) -> (&'static str, serde_json::Value) {
        match self {
            Fix::Microphone(id) => ("selectedMicId", id.clone().into()),
            Fix::GpuOn => ("gpuAcceleration", "auto".into()),
            Fix::LiveOn => ("incrementalTranscriptionEnabled", true.into()),
        }
    }

    /// Applies the fix to `settings` (shown at once, as today's).
    pub fn apply(&self, settings: &mut AppSettings) {
        match self {
            Fix::Microphone(id) => settings.selected_mic_id = Some(id.clone()),
            Fix::GpuOn => settings.gpu_acceleration = GpuAcceleration::Auto,
            Fix::LiveOn => settings.incremental_transcription_enabled = true,
        }
    }

    /// Puts the fixed setting back from `before`.
    pub fn undo(&self, settings: &mut AppSettings, before: &AppSettings) {
        match self {
            Fix::Microphone(_) => settings.selected_mic_id = before.selected_mic_id.clone(),
            Fix::GpuOn => settings.gpu_acceleration = before.gpu_acceleration,
            Fix::LiveOn => {
                settings.incremental_transcription_enabled =
                    before.incremental_transcription_enabled;
            }
        }
    }

    /// Whether the fix changes anything (today's `changedSettings`).
    pub fn changes(&self, settings: &AppSettings) -> bool {
        let mut after = settings.clone();
        self.apply(&mut after);
        match self {
            Fix::Microphone(_) => after.selected_mic_id != settings.selected_mic_id,
            Fix::GpuOn => after.gpu_acceleration != settings.gpu_acceleration,
            Fix::LiveOn => {
                after.incremental_transcription_enabled
                    != settings.incremental_transcription_enabled
            }
        }
    }

    /// For the log: which setting, never its value (a microphone's id can
    /// name the device).
    pub fn describe(&self) -> &'static str {
        self.patch().0
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them off the interface thread (`HomeController`): the database reads on
/// its job thread, the microphones, the GPU probe and the clipboard on
/// threads of their own.
pub trait HomeEngine: Send + Sync + 'static {
    fn dashboard(&self) -> Result<Dashboard, CommandError>;
    fn microphones(&self) -> Result<Vec<Microphone>, CommandError>;
    fn models(&self) -> Result<Vec<Model>, CommandError>;
    fn engine_status(&self) -> Result<EngineStatus, CommandError>;
    fn hotkeys(&self) -> Result<HotkeyHealth, CommandError>;
    fn replacements(&self) -> Result<Replacements, CommandError>;
    fn gpu(&self) -> Result<Gpu, CommandError>;
    fn paste_last(&self) -> Result<OutputResult, CommandError>;
    fn copy_last(&self) -> Result<OutputResult, CommandError>;
    fn clear_last(&self) -> Result<(), CommandError>;
    /// `patch_settings` with the one field: the stored settings after it.
    fn fix(&self, fix: &Fix) -> Result<AppSettings, CommandError>;
}

/// `useHotkeyHealth` over a `HotkeyStatus`.
pub fn health_of(status: &scribe_core::hotkeys::HotkeyStatus) -> HotkeyHealth {
    HotkeyHealth {
        failed: status
            .bindings
            .iter()
            .filter(|b| !b.registered && b.disabled_reason.is_none())
            .map(|b| b.action)
            .collect(),
        managed_by_desktop: status.backend == "portal",
        system_triggers: status
            .bindings
            .iter()
            .filter_map(|b| b.system_trigger.clone().map(|keys| (b.action, keys)))
            .collect(),
    }
}

/// `probe_gpu_devices`' answer as Home reads it (`SetupStrip`'s `gpuName`).
pub fn gpu_of(probe: &scribe_core::gpu::GpuProbe) -> Gpu {
    let name = probe
        .devices
        .iter()
        .find(|d| Some(d.index) == probe.recommended_index)
        .or_else(|| probe.devices.first())
        .map(|d| d.name.clone());
    Gpu {
        available: probe.available,
        name,
    }
}

/// The real engine's answers: the bodies of today's commands.
pub struct CoreHome(pub Core);

impl HomeEngine for CoreHome {
    fn dashboard(&self) -> Result<Dashboard, CommandError> {
        let state = self.0.backend();
        let status = state.app_state()?.snapshot().status;
        let db = state.db()?;
        Ok(Dashboard {
            status,
            settings: db.get_settings()?,
            last: state.last_transcript()?,
            stats: db.get_basic_stats()?,
        })
    }

    fn microphones(&self) -> Result<Vec<Microphone>, CommandError> {
        Ok(scribe_core::audio::list_microphones(&self.0)?
            .into_iter()
            .map(|m| Microphone {
                id: m.id,
                name: m.name,
                is_default: m.is_default,
            })
            .collect())
    }

    fn models(&self) -> Result<Vec<Model>, CommandError> {
        use scribe_core::models::ModelStatus;
        let state = self.0.backend();
        let db = state.db()?;
        let models = scribe_core::model_manager::list_models(
            self.0.host().as_ref(),
            &db,
            state.model_downloads(),
        )?;
        Ok(models
            .into_iter()
            .map(|m| Model {
                downloaded: matches!(
                    m.status,
                    ModelStatus::Downloaded
                        | ModelStatus::Selected
                        | ModelStatus::Loaded
                        | ModelStatus::UpdateAvailable
                ),
                id: m.id,
                name: m.name,
                selected: m.selected,
            })
            .collect())
    }

    fn engine_status(&self) -> Result<EngineStatus, CommandError> {
        Ok(self.0.warm_transcriber().status())
    }

    fn hotkeys(&self) -> Result<HotkeyHealth, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        let status = scribe_core::hotkeys::status(&self.0, &settings.hotkeys)?;
        Ok(health_of(&status))
    }

    fn replacements(&self) -> Result<Replacements, CommandError> {
        let info = self.0.replacements().current();
        Ok(Replacements {
            rows: info.rows.len(),
            skipped: info.skipped_lines.len(),
        })
    }

    fn gpu(&self) -> Result<Gpu, CommandError> {
        // Only Windows runs a probe (the bundled whisper-cli loads a model).
        let probe = scribe_core::gpu::probe(
            self.0.host().as_ref(),
            cfg!(windows).then_some(self.0.warm_transcriber()),
        );
        Ok(gpu_of(&probe))
    }

    fn paste_last(&self) -> Result<OutputResult, CommandError> {
        // Through the dictation worker, ordered with every hotkey, tray and
        // pill action, as today's `paste_last_transcript`.
        match self
            .0
            .dictation_worker()
            .call(DictationCommand::PasteLast)?
        {
            Outcome::Output(result) => Ok(result),
            _ => Err(CommandError::new(
                "paste_failed",
                "The last transcript could not be pasted.",
            )),
        }
    }

    fn copy_last(&self) -> Result<OutputResult, CommandError> {
        scribe_core::output::copy_last_transcript(&self.0)
    }

    fn clear_last(&self) -> Result<(), CommandError> {
        let state = self.0.backend();
        state.set_unsaved_last_transcript(None);
        state.db()?.clear_last_transcript()
    }

    fn fix(&self, fix: &Fix) -> Result<AppSettings, CommandError> {
        let (key, value) = fix.patch();
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), value);
        scribe_core::settings_store::patch_settings_now(&self.0, &patch)
    }
}
