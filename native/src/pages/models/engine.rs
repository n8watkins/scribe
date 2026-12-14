//! What the Models and language page asks of the engine: the stored
//! settings and today's `patch_settings` (`app/src-tauri/src/commands/data.rs`),
//! which the page's switches and lists send through `actions.updateSettings`
//! (`app/src/App.tsx`); the model commands (`commands/models.rs`: list,
//! download, retry, cancel, delete, select, the models folder, the speech
//! engine's status and the GPU probe); and `open_link`
//! (`commands/system.rs`), for a model's license. [`CoreModels`] is the real
//! engine: every model command is the engine's own `*_now` function, the
//! same one the Tauri command calls. A proof run gets the fixture engine
//! (`fixtures::FixtureModels`), never the network or the real models folder.

use scribe_core::{
    core::Core,
    error::CommandError,
    gpu::{self, GpuProbe},
    model_manager,
    models::ModelInfo,
    settings::{AppSettings, GpuAcceleration},
    settings_store,
    speech_engine::EngineStatus,
};

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsSettings {
    pub selected_model_id: Option<String>,
    /// The stored language code, `auto` for auto-detect.
    pub language: String,
    pub translate: bool,
    /// "Use GPU acceleration": `gpuAcceleration` is not `off`.
    pub gpu: bool,
    pub gpu_device: Option<u32>,
    pub keep_whisper_loaded: bool,
    pub keep_parakeet_loaded: bool,
    pub unload_after_minutes: u32,
    pub suggestion_dismissed: bool,
}

impl ModelsSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            selected_model_id: settings.selected_model_id.clone(),
            language: settings.language.code().to_string(),
            translate: settings.translate_to_english,
            gpu: !settings.gpu_acceleration.is_off(),
            gpu_device: settings.gpu_device_index,
            keep_whisper_loaded: settings.keep_whisper_loaded,
            keep_parakeet_loaded: settings.keep_parakeet_loaded,
            unload_after_minutes: settings.unload_model_after_minutes,
            suggestion_dismissed: settings.model_suggestion_dismissed,
        }
    }

    /// `change` applied, as the page shows it at once.
    pub fn with(&self, change: &Change) -> Self {
        let mut next = self.clone();
        match change {
            Change::Language(code) => next.language = code.clone(),
            Change::Translate(on) => next.translate = *on,
            Change::Gpu(on) => next.gpu = *on,
            Change::GpuDevice(index) => next.gpu_device = *index,
            Change::KeepWhisperLoaded(on) => next.keep_whisper_loaded = *on,
            Change::KeepParakeetLoaded(on) => next.keep_parakeet_loaded = *on,
            Change::UnloadAfter(minutes) => next.unload_after_minutes = *minutes,
            Change::DismissSuggestion => next.suggestion_dismissed = true,
        }
        next
    }
}

impl Default for ModelsSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// What one save changes: today's `updateSettings` patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// `{ language }`.
    Language(String),
    /// `{ translateToEnglish }`.
    Translate(bool),
    /// `{ gpuAcceleration: "auto" | "off" }`.
    Gpu(bool),
    /// `{ gpuDeviceIndex }`, `null` for Automatic.
    GpuDevice(Option<u32>),
    /// `{ keepWhisperLoaded }`.
    KeepWhisperLoaded(bool),
    /// `{ keepParakeetLoaded }`.
    KeepParakeetLoaded(bool),
    /// `{ unloadModelAfterMinutes }`.
    UnloadAfter(u32),
    /// `{ modelSuggestionDismissed: true }`.
    DismissSuggestion,
}

impl Change {
    /// The setting's camelCase name and value, as `patch_settings` takes it.
    pub fn patch(&self) -> serde_json::Map<String, serde_json::Value> {
        let (key, value): (&str, serde_json::Value) = match self {
            Change::Language(code) => ("language", code.clone().into()),
            Change::Translate(on) => ("translateToEnglish", (*on).into()),
            Change::Gpu(on) => (
                "gpuAcceleration",
                serde_json::to_value(if *on {
                    GpuAcceleration::Auto
                } else {
                    GpuAcceleration::Off
                })
                .unwrap_or_default(),
            ),
            Change::GpuDevice(index) => ("gpuDeviceIndex", (*index).into()),
            Change::KeepWhisperLoaded(on) => ("keepWhisperLoaded", (*on).into()),
            Change::KeepParakeetLoaded(on) => ("keepParakeetLoaded", (*on).into()),
            Change::UnloadAfter(minutes) => ("unloadModelAfterMinutes", (*minutes).into()),
            Change::DismissSuggestion => ("modelSuggestionDismissed", true.into()),
        };
        let mut patch = serde_json::Map::new();
        patch.insert(key.into(), value);
        patch
    }

    /// What the change is, for the log and the fixture's journal.
    pub fn describe(&self) -> String {
        let patch = self.patch();
        patch
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The engine's commands behind the page. Every call blocks (a download for
/// its whole transfer, a selection while it hashes the model file); the page
/// runs each on a thread (`ModelsController`), never the interface thread.
pub trait ModelsEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<ModelsSettings, CommandError>;
    /// `patch_settings` with the change: the stored settings after it.
    fn change(&self, change: &Change) -> Result<ModelsSettings, CommandError>;
    /// `list_models`.
    fn models(&self) -> Result<Vec<ModelInfo>, CommandError>;
    /// `download_model`: returns when the download ended; its progress
    /// arrives meanwhile as `CoreEvent::ModelDownloadProgress`.
    fn download(&self, model_id: &str) -> Result<ModelInfo, CommandError>;
    /// `retry_model_download`.
    fn retry(&self, model_id: &str) -> Result<ModelInfo, CommandError>;
    /// `cancel_model_download`.
    fn cancel(&self, model_id: &str) -> Result<(), CommandError>;
    /// `delete_model`.
    fn delete(&self, model_id: &str) -> Result<ModelInfo, CommandError>;
    /// `select_model`.
    fn select(&self, model_id: &str) -> Result<ModelInfo, CommandError>;
    /// `open_models_folder`.
    fn open_folder(&self) -> Result<(), CommandError>;
    /// `get_engine_status`.
    fn engine_status(&self) -> Result<EngineStatus, CommandError>;
    /// `probe_gpu_devices`.
    fn probe_gpu(&self) -> GpuProbe;
    /// `open_link`: a model's license in the browser.
    fn open_link(&self, url: &str) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreModels(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl ModelsEngine for CoreModels {
    fn settings(&self) -> Result<ModelsSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(ModelsSettings::from_settings(&settings))
    }

    fn change(&self, change: &Change) -> Result<ModelsSettings, CommandError> {
        let stored = settings_store::patch_settings_now(&self.0, &change.patch())?;
        Ok(ModelsSettings::from_settings(&stored))
    }

    fn models(&self) -> Result<Vec<ModelInfo>, CommandError> {
        model_manager::list_models_now(&self.0)
    }

    fn download(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        model_manager::download_model_now(&self.0, model_id)
    }

    fn retry(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        model_manager::retry_model_download_now(&self.0, model_id)
    }

    fn cancel(&self, model_id: &str) -> Result<(), CommandError> {
        model_manager::cancel_model_download_now(&self.0, model_id)
    }

    fn delete(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        model_manager::delete_model_now(&self.0, model_id)
    }

    fn select(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        model_manager::select_model_now(&self.0, model_id)
    }

    fn open_folder(&self) -> Result<(), CommandError> {
        model_manager::open_models_folder(self.0.host().as_ref())
    }

    fn engine_status(&self) -> Result<EngineStatus, CommandError> {
        Ok(self.0.warm_transcriber().status())
    }

    fn probe_gpu(&self) -> GpuProbe {
        gpu::probe_app(&self.0)
    }

    /// Through the host, which opens only `https` links
    /// (`scribe_desktop::open::link`, as today's `open_link`).
    fn open_link(&self, url: &str) -> Result<(), CommandError> {
        self.0
            .host()
            .open_url(url)
            .map_err(|error| CommandError::new("open_url_failed", error))
    }
}
