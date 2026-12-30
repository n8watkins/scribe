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
    error::CommandError,
    hotkeys::HotkeyAction,
    output::OutputResult,
    settings::{AppSettings, GpuAcceleration},
    speech_engine::EngineStatus,
    stats::BasicStats,
    transcript::Transcript,
    usage_stats::DictatedDays,
};

/// `DashboardData` without the recent transcripts (Home never shows them).
#[derive(Clone, Debug)]
pub struct Dashboard {
    pub status: AppStatus,
    pub settings: AppSettings,
    pub last: Option<Transcript>,
    pub stats: BasicStats,
    /// The words of each day, for the map of the last six months; `None`
    /// when they could not be read, which is no reason to show nothing else.
    pub days: Option<DictatedDays>,
    /// The day it is.
    pub today: chrono::NaiveDate,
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
    /// Its download is running.
    pub downloading: bool,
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
    /// This copy takes no global hotkeys (the native shell started without
    /// `--hotkeys`, `Host::hotkeys_enabled`): every binding reads as not
    /// registered, and none of them failed. Today's app always takes them.
    pub off: bool,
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
    /// Usage stats "Turn on": `keepUsageStats`.
    StatsOn,
}

impl Fix {
    /// The setting's camelCase name and value, as the frontend patches it.
    pub fn patch(&self) -> (&'static str, serde_json::Value) {
        match self {
            Fix::Microphone(id) => ("selectedMicId", id.clone().into()),
            Fix::GpuOn => ("gpuAcceleration", "auto".into()),
            Fix::LiveOn => ("incrementalTranscriptionEnabled", true.into()),
            Fix::StatsOn => ("keepUsageStats", true.into()),
        }
    }

    /// Applies the fix to `settings` (shown at once, as today's).
    pub fn apply(&self, settings: &mut AppSettings) {
        match self {
            Fix::Microphone(id) => settings.selected_mic_id = Some(id.clone()),
            Fix::GpuOn => settings.gpu_acceleration = GpuAcceleration::Auto,
            Fix::LiveOn => settings.incremental_transcription_enabled = true,
            Fix::StatsOn => settings.keep_usage_stats = true,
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
            Fix::StatsOn => settings.keep_usage_stats = before.keep_usage_stats,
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
            Fix::StatsOn => after.keep_usage_stats != settings.keep_usage_stats,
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

/// `useHotkeyHealth` over a `HotkeyStatus`. A key Scribe gives by itself is
/// left out: only the Hotkeys page says that another app holds it.
pub fn health_of(status: &scribe_core::hotkeys::HotkeyStatus) -> HotkeyHealth {
    HotkeyHealth {
        failed: status
            .bindings
            .iter()
            .filter(|b| !b.registered && b.disabled_reason.is_none() && !b.action.can_be_unset())
            .map(|b| b.action)
            .collect(),
        managed_by_desktop: status.backend == "portal",
        system_triggers: status
            .bindings
            .iter()
            .filter_map(|b| b.system_trigger.clone().map(|keys| (b.action, keys)))
            .collect(),
        off: false,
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

/// The real engine's answers: the engine functions today's commands call
/// (`hotkeys::saved_status`, `gpu::probe_app`, `dictation_worker::
/// paste_last`, `data_hygiene::clear_last_transcript` and the rest).
pub struct CoreHome(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl HomeEngine for CoreHome {
    fn dashboard(&self) -> Result<Dashboard, CommandError> {
        // Today's `getDashboardData`: four commands, each taking the
        // database on its own. `last_transcript` takes it itself, so no
        // read may hold it then (a second lock of the same mutex never
        // answers).
        let state = self.0.backend();
        let status = state.app_state()?.snapshot().status;
        let settings = state.db()?.get_settings()?;
        let last = state.last_transcript()?;
        let stats = state.db()?.get_basic_stats()?;
        let days = scribe_core::usage_stats::read_days(&self.0)
            .inspect_err(|error| log::warn!("Home could not read the days: {}", error.code))
            .ok();
        Ok(Dashboard {
            status,
            settings,
            last,
            stats,
            days,
            today: chrono::Local::now().date_naive(),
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
                downloading: m.status == ModelStatus::Downloading,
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
        let mut health = health_of(&scribe_core::hotkeys::saved_status(&self.0)?);
        health.off = !self.0.host().hotkeys_enabled();
        Ok(health)
    }

    fn replacements(&self) -> Result<Replacements, CommandError> {
        let info = self.0.replacements().current();
        Ok(Replacements {
            rows: info.rows.len(),
            skipped: info.skipped_lines.len(),
        })
    }

    fn gpu(&self) -> Result<Gpu, CommandError> {
        Ok(gpu_of(&scribe_core::gpu::probe_app(&self.0)))
    }

    fn paste_last(&self) -> Result<OutputResult, CommandError> {
        scribe_core::dictation_worker::paste_last_blocking(&self.0)
    }

    fn copy_last(&self) -> Result<OutputResult, CommandError> {
        scribe_core::output::copy_last_transcript(&self.0)
    }

    fn clear_last(&self) -> Result<(), CommandError> {
        scribe_core::data_hygiene::clear_last_transcript(self.0.backend())
    }

    fn fix(&self, fix: &Fix) -> Result<AppSettings, CommandError> {
        let (key, value) = fix.patch();
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), value);
        scribe_core::settings_store::patch_settings_now(&self.0, &patch)
    }
}
