//! What the Local AI page asks of the engine: the stored settings and
//! today's `patch_settings` (`app/src-tauri/src/commands/data.rs`), the one
//! command the page's switch and fields send through
//! `actions.updateSettings` (`app/src/App.tsx`); `llm_status`
//! (`commands/sync.rs`), the "Test connection" probe; and
//! `transform_selection` (`commands/output.rs`), the typed Transform
//! selection. [`CoreLocalAi`] is the real engine, calling the same
//! `scribe-core` functions those commands call; a proof run gets the
//! fixture engine (`fixtures::FixtureLocalAi`) and the tests their own.

use scribe_core::{core::Core, error::CommandError, settings::AppSettings};

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAiSettings {
    /// "Use local AI" (`notesAnalysisEnabled`).
    pub enabled: bool,
    /// "Server address" (`notesAnalysisEndpoint`).
    pub endpoint: String,
    /// "Model" (`notesAnalysisModel`); empty is the server's loaded one.
    pub model: String,
    /// "Analysis prompt" (`notesAnalysisPrompt`).
    pub prompt: String,
    /// The Transform selection hotkey, shown in the feature row and the
    /// card (`hotkeys.transformSelection`).
    pub hotkey: String,
}

impl LocalAiSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            enabled: settings.notes_analysis_enabled,
            endpoint: settings.notes_analysis_endpoint.clone(),
            model: settings.notes_analysis_model.clone(),
            prompt: settings.notes_analysis_prompt.clone(),
            hotkey: settings.hotkeys.transform_selection.clone(),
        }
    }
}

impl Default for LocalAiSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// One setting the page saves, with its new value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Patch {
    Enabled(bool),
    Endpoint(String),
    Model(String),
    Prompt(String),
}

impl Patch {
    /// The setting's camelCase name, as the frontend patches it.
    pub fn key(&self) -> &'static str {
        match self {
            Patch::Enabled(_) => "notesAnalysisEnabled",
            Patch::Endpoint(_) => "notesAnalysisEndpoint",
            Patch::Model(_) => "notesAnalysisModel",
            Patch::Prompt(_) => "notesAnalysisPrompt",
        }
    }

    /// The one-field patch `patch_settings` takes.
    pub fn to_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let value = match self {
            Patch::Enabled(on) => (*on).into(),
            Patch::Endpoint(text) | Patch::Model(text) | Patch::Prompt(text) => text.clone().into(),
        };
        let mut map = serde_json::Map::new();
        map.insert(self.key().to_string(), value);
        map
    }

    /// `settings` with this patch applied.
    pub fn apply(&self, settings: &mut LocalAiSettings) {
        match self {
            Patch::Enabled(on) => settings.enabled = *on,
            Patch::Endpoint(text) => settings.endpoint = text.clone(),
            Patch::Model(text) => settings.model = text.clone(),
            Patch::Prompt(text) => settings.prompt = text.clone(),
        }
    }

    /// The same setting's value in `settings` (to put back if the save is
    /// refused).
    pub fn current(&self, settings: &LocalAiSettings) -> Patch {
        match self {
            Patch::Enabled(_) => Patch::Enabled(settings.enabled),
            Patch::Endpoint(_) => Patch::Endpoint(settings.endpoint.clone()),
            Patch::Model(_) => Patch::Model(settings.model.clone()),
            Patch::Prompt(_) => Patch::Prompt(settings.prompt.clone()),
        }
    }
}

/// What "Test connection" found (today's `LlmStatus`): `reachable: false`
/// is an answer (the server is down, slow or answered nonsense), not an
/// error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub reachable: bool,
    /// The address probed, as the engine normalized it (no trailing `/`).
    pub endpoint: String,
    pub models: Vec<String>,
    pub error: Option<String>,
}

impl From<scribe_core::note_analysis::LlmStatus> for Probe {
    fn from(status: scribe_core::note_analysis::LlmStatus) -> Self {
        Self {
            reachable: status.reachable,
            endpoint: status.endpoint,
            models: status.models,
            error: status.error,
        }
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// settings calls on a thread of its own and each network call on a thread
/// of its own (`LocalAiController`).
pub trait LocalAiEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<LocalAiSettings, CommandError>;
    /// `patch_settings` with the one field: the stored settings after it.
    fn patch(&self, patch: &Patch) -> Result<LocalAiSettings, CommandError>;
    /// `llm_status` for `endpoint`: `GET {endpoint}/models` with the
    /// engine's 5 second timeout, never following a redirect. Never fails.
    fn status(&self, endpoint: &str) -> Probe;
    /// `transform_selection`: hands the focus back to the app the user was
    /// in, copies its selection, rewrites it with the local AI per
    /// `instruction` (the engine's 30 second timeout) and pastes the result
    /// over it. The result's message.
    fn transform(&self, instruction: &str) -> Result<String, CommandError>;
}

/// The real engine's answers: the bodies of today's commands, which live
/// in `scribe-core` (`note_analysis::check_status`,
/// `selection_transform::transform_selection_blocking`).
pub struct CoreLocalAi(pub Core);

impl LocalAiEngine for CoreLocalAi {
    fn settings(&self) -> Result<LocalAiSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(LocalAiSettings::from_settings(&settings))
    }

    fn patch(&self, patch: &Patch) -> Result<LocalAiSettings, CommandError> {
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &patch.to_map())?;
        Ok(LocalAiSettings::from_settings(&stored))
    }

    fn status(&self, endpoint: &str) -> Probe {
        scribe_core::note_analysis::check_status(endpoint).into()
    }

    fn transform(&self, instruction: &str) -> Result<String, CommandError> {
        scribe_core::selection_transform::transform_selection_blocking(&self.0, instruction)
            .map(|result| result.message)
    }
}
