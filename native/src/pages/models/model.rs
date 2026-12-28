//! What the Models and language page shows, with no toolkit in it: today's
//! `ModelsView` (`app/src/views/Models.tsx`), `LanguageSettings`
//! (`views/Settings.tsx`) and `GpuSettings` (`views/Audio.tsx`), their
//! state and the words they show (`lib/format.ts`, `lib/engineStatus.ts`,
//! `lib/modelGuide.ts`, `lib/deleteConfirm.ts`), in one place: Slint draws
//! the [`View`] and holds no user-facing text of its own but the fixed
//! labels of its buttons and headings.

use std::collections::HashMap;

use scribe_core::{
    error::CommandError,
    gpu::GpuProbe,
    model_manager::ModelDownloadProgress,
    models::{EngineKind, ModelInfo, ModelSource, ModelStatus, PARAKEET_V3_ID},
    settings::{LANGUAGE_AUTO, SUPPORTED_LANGUAGES, UNLOAD_MODEL_AFTER_MINUTES},
    speech_engine::{EngineStatus, LoadState, format_bytes, memory_label},
};

use super::engine::{Change, ModelsSettings};
use crate::friendly_error::friendly_message;
use crate::pages::settings_sync::SettingsSync;

/// What follows a save's answer ([`ModelsModel::saved`]).
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    /// A dismissal of the suggestion that waited for the save, to save next.
    pub next: Option<Save>,
    /// The selected model changed: the list is read again.
    pub moved: bool,
    /// A read of the settings was dropped while the save ran and must be
    /// made again.
    pub read_again: bool,
}

/// The catalog's "Show" filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    English,
    Multilingual,
}

impl Filter {
    /// In the order of the list's entries ("All models", "English-only",
    /// "Multilingual", `ui/pages/models.slint`).
    pub const ALL: [Filter; 3] = [Filter::All, Filter::English, Filter::Multilingual];

    pub fn index(self) -> usize {
        Filter::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Filter::ALL.get(index).copied().unwrap_or_default()
    }
}

/// A settings save on its way: the change and the values it replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub change: Change,
    pub before: ModelsSettings,
}

/// The download stopped because the user cancelled it: no error to show.
pub fn is_cancelled(error: &CommandError) -> bool {
    error.code == "model_download_cancelled"
}

/// The words of a row's trash button and of the delete dialog's confirm.
pub const DELETE_LABEL: &str = "Delete model";

/// `isModelDownloaded`: the file is on this device.
pub fn is_downloaded(status: ModelStatus) -> bool {
    matches!(
        status,
        ModelStatus::Downloaded
            | ModelStatus::Selected
            | ModelStatus::Loaded
            | ModelStatus::UpdateAvailable
    )
}

/// The kinds of `.pill` the page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pill {
    Ready,
    #[default]
    Pending,
    Error,
    Selected,
    Preserve,
}

/// `modelStatusLabel` and `modelStatusClass`: the download-state pill, shown
/// only for the states a row's buttons do not explain.
pub fn status_pill(status: ModelStatus) -> Option<(&'static str, Pill)> {
    match status {
        ModelStatus::Downloading => Some(("Downloading", Pill::Pending)),
        ModelStatus::Failed => Some(("Failed", Pill::Error)),
        ModelStatus::UpdateAvailable => Some(("Update available", Pill::Pending)),
        _ => None,
    }
}

/// `diskUsedLabel`.
pub fn disk_used_label(total_bytes: u64) -> String {
    if total_bytes == 0 {
        return "0 MiB".into();
    }
    let gib = total_bytes as f64 / 1024f64.powi(3);
    if gib >= 1.0 {
        // `Number(gib.toFixed(1))`: no trailing ".0".
        let text = format!("{gib:.1}");
        let text = text.strip_suffix(".0").unwrap_or(&text);
        return format!("{text} GiB");
    }
    let mib = total_bytes as f64 / 1024f64.powi(2);
    format!("{} MiB", (mib.round() as u64).max(1))
}

/// `progressPercent`, as a share from 0 to 1.
pub fn progress_share(model: &ModelInfo, progress: Option<&ModelDownloadProgress>) -> f32 {
    if let Some(percent) = progress.and_then(|p| p.percent) {
        return (percent.clamp(0.0, 100.0) / 100.0) as f32;
    }
    if is_downloaded(model.status) {
        1.0
    } else {
        0.0
    }
}

/// `modelGuide`: accuracy and speed from 1 to 5, and whether the model is
/// the recommended one.
pub fn guide(id: &str, engine: EngineKind) -> Option<(u8, u8, bool)> {
    if engine == EngineKind::Parakeet {
        return Some((3, 5, false));
    }
    let sizes = [
        ("tiny", 1, 5),
        ("base", 2, 4),
        ("small", 3, 3),
        ("medium", 4, 2),
        ("large", 5, 1),
    ];
    let (_, accuracy, speed) = sizes
        .into_iter()
        .find(|(size, _, _)| id.starts_with(size))?;
    Some((accuracy, speed, id == "small.en-q5_1"))
}

/// `engineSupport`: what an engine does with your settings.
pub fn support(engine: EngineKind) -> [(&'static str, bool); 3] {
    [
        ("Custom words", engine != EngineKind::Parakeet),
        ("Replacements", true),
        ("Filler removal", true),
    ]
}

/// `deleteModelMessage`.
pub fn delete_message(model: &ModelInfo, selected_model_id: Option<&str>) -> String {
    let frees = if model.disk_size_label.is_empty() {
        "This frees its space on this device.".to_string()
    } else {
        format!("This frees {} on this device.", model.disk_size_label)
    };
    let in_use = if Some(model.id.as_str()) == selected_model_id {
        " It's the model Scribe uses now, so pick another one before dictating."
    } else {
        ""
    };
    format!("{frees} You can download it again any time.{in_use}")
}

/// `formatLoadSeconds`.
fn load_seconds(ms: u64) -> String {
    format!("{:.1} s", (ms as f64 / 1000.0).max(0.1))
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

/// What "Keep the speech model loaded" does as it is set now, and what
/// turning it off would do. (The Tauri app's `keepLoadedCaveat` says what
/// Off does whichever it is.)
pub fn keep_loaded_caveat(status: &EngineStatus) -> String {
    if status.state == LoadState::PerDictation {
        return "On this system Whisper loads the model for each dictation, so it holds no memory between dictations.".into();
    }
    let memory = status.measured.and_then(|m| m.memory).or(status.memory);
    let load_ms = status.measured.and_then(|m| m.load_ms);
    let mut freed = Vec::new();
    if let Some(ram) = memory.and_then(|m| m.ram_bytes) {
        freed.push(format!("{} of RAM", format_bytes(ram)));
    }
    if let Some(gpu) = memory.and_then(|m| m.gpu_bytes).filter(|b| *b > 0) {
        freed.push(format!("{} of graphics memory", format_bytes(gpu)));
    }
    let freed = (!freed.is_empty()).then(|| format!("about {}", freed.join(" and ")));
    let slower = match load_ms {
        Some(ms) => format!(
            "first dictation after a pause can take up to {} longer.",
            load_seconds(ms)
        ),
        None => "first dictation after a pause takes longer while the model loads.".to_string(),
    };
    if status.keep_loaded {
        let freed = freed.as_deref().unwrap_or("the model's memory");
        format!(
            "Dictation starts at once. Turning this off frees {freed} while you're not dictating, but the {slower}"
        )
    } else {
        let freed = freed.as_deref().unwrap_or("its memory");
        format!(
            "The model is unloaded while you're not dictating, which frees {freed}. The {slower}"
        )
    }
}

/// `keepLoadedMore`: empty when there is none.
pub fn keep_loaded_more(status: &EngineStatus) -> String {
    if status.state == LoadState::PerDictation {
        return String::new();
    }
    let commit = status
        .measured
        .and_then(|m| m.memory)
        .and_then(|m| m.commit_bytes)
        .or(status.memory.and_then(|m| m.commit_bytes));
    match commit {
        Some(commit) => format!(
            "Windows also sets aside {} for it, shown as Commit size in Task Manager's Details tab. That is memory Windows promises it, in RAM or the page file, not RAM in use; it is freed too.",
            format_bytes(commit)
        ),
        None => String::new(),
    }
}

/// The 25 languages Parakeet v3 detects, as today's `PARAKEET_V3_LANGUAGES`
/// (`app/src/backend.ts`) names them.
pub const PARAKEET_LANGUAGE_NAMES: [&str; 25] = [
    "Bulgarian",
    "Croatian",
    "Czech",
    "Danish",
    "Dutch",
    "English",
    "Estonian",
    "Finnish",
    "French",
    "German",
    "Greek",
    "Hungarian",
    "Italian",
    "Latvian",
    "Lithuanian",
    "Maltese",
    "Polish",
    "Portuguese",
    "Romanian",
    "Russian",
    "Slovak",
    "Slovenian",
    "Spanish",
    "Swedish",
    "Ukrainian",
];

/// A setting's description and the words behind its "More".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct More {
    pub text: String,
    pub more: String,
}

impl More {
    fn new(text: &str, more: &str) -> Self {
        Self {
            text: text.into(),
            more: more.into(),
        }
    }
}

/// "Language", with a Whisper model.
pub fn language_more() -> More {
    More::new(
        "The language you speak.",
        "Auto-detect and anything but English need a multilingual model.",
    )
}

/// "Translate to English".
pub fn translate_more() -> More {
    More::new(
        "Get English text from any language.",
        "Needs a multilingual model.",
    )
}

/// "Use GPU acceleration".
pub fn gpu_more() -> More {
    More::new(
        "Transcribe on your graphics card.",
        "A big speedup for the larger models. Scribe falls back to the processor if the card isn't available.",
    )
}

/// "Language", with Parakeet: it detects the language itself.
pub fn parakeet_more() -> More {
    More::new(
        "Parakeet detects which of its 25 languages you speak.",
        &format!(
            "{}. For other languages, or to translate into English, pick a Whisper model (99 languages).",
            PARAKEET_LANGUAGE_NAMES.join(", ")
        ),
    )
}

/// The language list's entries: Auto-detect, then the curated languages.
pub fn language_options() -> Vec<String> {
    std::iter::once("Auto-detect".to_string())
        .chain(
            SUPPORTED_LANGUAGES
                .iter()
                .map(|(_, name)| (*name).to_string()),
        )
        .collect()
}

/// The stored language's code at an entry of [`language_options`].
pub fn language_code(index: usize) -> Option<String> {
    if index == 0 {
        return Some(LANGUAGE_AUTO.to_string());
    }
    SUPPORTED_LANGUAGES
        .get(index - 1)
        .map(|(code, _)| (*code).to_string())
}

/// Where `code` is in [`language_options`]; an unknown code shows the first.
pub fn language_index(code: &str) -> usize {
    if code == LANGUAGE_AUTO {
        return 0;
    }
    SUPPORTED_LANGUAGES
        .iter()
        .position(|(c, _)| *c == code)
        .map_or(0, |i| i + 1)
}

/// "1 minute", "5 minutes": the "Unload the model after" choices.
pub fn unload_options() -> Vec<String> {
    UNLOAD_MODEL_AFTER_MINUTES
        .iter()
        .map(|m| {
            if *m == 1 {
                "1 minute".to_string()
            } else {
                format!("{m} minutes")
            }
        })
        .collect()
}

/// The GPU probe as the card knows it.
#[derive(Clone, Debug, Default)]
pub struct Gpu {
    /// The probe runs (`gpuProbing`); true until its first answer.
    pub probing: bool,
    /// Its answer; `None` when it failed.
    pub probe: Option<GpuProbe>,
}

/// One row of the catalog, as drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub recommended: bool,
    /// Accuracy and speed bars (1 to 5); 0 when the model has no guide.
    pub accuracy: u8,
    pub speed: u8,
    pub support: Vec<(String, bool)>,
    /// "181 MiB · English-only · ggml-small.en-q5_1.bin".
    pub sub: String,
    pub credit: String,
    pub license: String,
    pub license_url: String,
    pub downloading: bool,
    pub progress: f32,
    pub selected: bool,
    pub can_select: bool,
    pub pill: Option<(String, Pill)>,
    pub show_download: bool,
    pub download_label: String,
    pub show_retry: bool,
    pub show_cancel: bool,
    pub show_delete: bool,
    /// The row's actions wait (`isBusy`).
    pub busy: bool,
}

/// The "Try Small English" suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub from_id: String,
    pub to_id: String,
    pub text: String,
    pub accept: String,
    pub keep: String,
    pub enabled: bool,
}

/// The "Keep the speech model loaded" row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepRow {
    pub on: bool,
    pub enabled: bool,
    pub caveat: String,
    pub more: String,
    pub parakeet: bool,
}

/// What the page draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub save_error: String,
    pub error: String,
    pub refreshing: bool,
    pub suggestion: Option<Suggestion>,
    pub dictating: bool,
    pub active_name: String,
    pub engine_line: String,
    pub storage: String,
    pub storage_count: String,
    pub keep: Option<KeepRow>,
    /// "Unload the model after": the chosen entry, when shown.
    pub unload: Option<usize>,
    pub saving: bool,
    pub catalog_open: bool,
    pub catalog_meta: String,
    pub loading: bool,
    pub empty: String,
    pub filter: usize,
    pub show_filter: bool,
    pub rows: Vec<Row>,
    // Language.
    pub parakeet: bool,
    pub language: usize,
    pub translate: bool,
    pub multilingual_notice: bool,
    // GPU.
    pub gpu_badge: (String, Pill),
    pub gpu_on: bool,
    pub gpu_line: String,
    pub gpu_devices: Vec<String>,
    pub gpu_device: usize,
}

/// The page's state.
#[derive(Clone, Debug)]
pub struct ModelsModel {
    pub settings: ModelsSettings,
    pub models: Vec<ModelInfo>,
    /// `modelsLoading`: the list is being read.
    pub loading: bool,
    /// `modelsError`: the last model command's error, in the Models card.
    pub error: Option<String>,
    /// The last refused settings save (today's `saveError`, above the page).
    pub save_error: Option<String>,
    /// A settings save is running (`savingSettings`).
    pub saving: bool,
    /// The suggestion was dismissed while a save ran: it is hidden now and
    /// saved when that save answers.
    pub dismiss_waits: bool,
    pub progress: HashMap<String, ModelDownloadProgress>,
    /// `busyModelId`: a model command is running for this model.
    pub busy: Option<String>,
    pub catalog_open: bool,
    /// The catalog opened by itself once, or the user moved it.
    pub auto_expanded: bool,
    pub filter: Filter,
    pub engine: Option<EngineStatus>,
    pub gpu: Gpu,
    /// A dictation is recording, stopping or transcribing.
    pub dictating: bool,
    /// The settings events heard, against stale reads and save answers
    /// (`pages::settings_sync`).
    sync: SettingsSync<ModelsSettings>,
    /// The number of the read `models` came from ([`ListRead::number`]).
    list_shown: u64,
}

/// A read of the list, numbered just before it started, so it saw every
/// change made before it was numbered. Each change is followed by a read,
/// and that read or a higher number always wins.
pub struct ListRead {
    pub number: u64,
    pub answer: Result<Vec<ModelInfo>, CommandError>,
}

impl Default for ModelsModel {
    fn default() -> Self {
        Self {
            settings: ModelsSettings::default(),
            models: Vec::new(),
            loading: true,
            error: None,
            save_error: None,
            saving: false,
            dismiss_waits: false,
            progress: HashMap::new(),
            busy: None,
            catalog_open: false,
            auto_expanded: false,
            filter: Filter::All,
            engine: None,
            gpu: Gpu {
                probing: true,
                probe: None,
            },
            dictating: false,
            sync: SettingsSync::default(),
            list_shown: 0,
        }
    }
}

impl ModelsModel {
    /// `effectiveStatus`: the live progress event's state, else the list's.
    pub fn status_of(&self, model: &ModelInfo) -> ModelStatus {
        self.progress
            .get(&model.id)
            .map_or(model.status, |p| p.status)
    }

    /// `isSelectedModel`.
    pub fn is_selected(&self, model: &ModelInfo) -> bool {
        model.selected || self.settings.selected_model_id.as_deref() == Some(model.id.as_str())
    }

    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn selected_model(&self) -> Option<&ModelInfo> {
        self.models.iter().find(|m| self.is_selected(m))
    }

    fn downloaded_count(&self) -> usize {
        self.models
            .iter()
            .filter(|m| is_downloaded(self.status_of(m)))
            .count()
    }

    // ---- the list ----

    /// `loadModels` began.
    pub fn loading(&mut self) {
        self.loading = true;
        self.error = None;
    }

    /// `loadModels` answered. A read older than the list shown changes
    /// nothing, its failure included: that list is newer than what it says.
    /// A read that failed does not count as shown, so an older list that
    /// arrives after it is still taken, beside its error.
    pub fn listed(&mut self, read: ListRead) {
        // Whatever the answer: "loading" never waits for a dropped read.
        self.loading = false;
        if read.number < self.list_shown {
            return;
        }
        match read.answer {
            Ok(models) => {
                self.list_shown = read.number;
                self.models = models;
                // The catalog opens by itself once, when nothing is
                // downloaded yet; the user's own toggles win after.
                if !self.auto_expanded && !self.models.is_empty() {
                    self.auto_expanded = true;
                    if self.downloaded_count() == 0 {
                        self.catalog_open = true;
                    }
                }
            }
            Err(error) => self.error = Some(friendly_message(&error)),
        }
    }

    // ---- a model command (`runModelAction`) ----

    /// A command for `id` starts: its row waits and the error goes.
    pub fn begin(&mut self, id: &str) {
        self.busy = Some(id.to_string());
        self.error = None;
    }

    /// The command for `id` ended: the row's live progress goes (so a stale
    /// state cannot shadow the list, which is read again after it), and a
    /// failure says why.
    pub fn ended(&mut self, id: &str, answer: Result<(), CommandError>) {
        self.progress.remove(id);
        // The user's own Cancel is no error, as today's page treats it
        // (`model_download_cancelled` has no friendly text).
        if let Err(error) = &answer
            && !is_cancelled(error)
        {
            self.error = Some(friendly_message(error));
        }
        if self.busy.as_deref() == Some(id) {
            self.busy = None;
        }
    }

    /// A `model://download-progress` event. Returns true when the list
    /// should be read again (the download ended).
    pub fn progressed(&mut self, progress: ModelDownloadProgress) -> bool {
        let id = progress.model_id.clone();
        let status = progress.status;
        if let Some(model) = self.models.iter_mut().find(|m| m.id == id) {
            model.status = status;
        }
        // The download runs: its Cancel no longer waits for the command
        // that started it (today's stays disabled until the download ends;
        // docs/PARITY.md).
        if status == ModelStatus::Downloading && self.busy.as_deref() == Some(id.as_str()) {
            self.busy = None;
        }
        // A download that failed or was cancelled has no progress left to
        // show, and what it said must not shadow the list.
        if matches!(status, ModelStatus::Failed | ModelStatus::NotDownloaded) {
            self.progress.remove(&id);
        } else {
            self.progress.insert(id, progress);
        }
        status != ModelStatus::Downloading
    }

    pub fn toggle_catalog(&mut self) {
        self.auto_expanded = true;
        self.catalog_open = !self.catalog_open;
    }

    // ---- settings ----

    /// Shows `settings`. Returns true when the selected model changed (the
    /// list is read again, as today's effect on `settings.selectedModelId`).
    fn show_settings(&mut self, settings: ModelsSettings) -> bool {
        let moved = settings.selected_model_id != self.settings.selected_model_id;
        self.settings = settings;
        moved
    }

    /// The engine announced the stored settings (a save of this page, the
    /// tray, another window). While a save runs it is kept for the save's
    /// answer (`pages::settings_sync`). Returns true when the selected
    /// model changed.
    pub fn follow(&mut self, settings: ModelsSettings) -> bool {
        match self.sync.event(settings, self.saving) {
            Some(settings) => self.show_settings(settings),
            None => false,
        }
    }

    /// The number a read of the settings is asked with (see [`Self::loaded`]).
    pub fn heard(&self) -> u64 {
        self.sync.heard()
    }

    /// A read of the stored settings (the page opened), asked for when
    /// [`Self::heard`] was `asked`: an event heard since is newer and stays,
    /// and so does a running save. Returns true when the selected model
    /// changed.
    pub fn loaded(&mut self, settings: ModelsSettings, asked: u64) -> bool {
        match self.sync.read(settings, asked, self.saving) {
            Some(settings) => self.show_settings(settings),
            None => false,
        }
    }

    /// After a save's answer: whether the settings must be read again (a
    /// read was dropped while it ran, it was refused and no event came).
    pub fn read_again(&mut self) -> bool {
        !self.saving && self.sync.read_again()
    }

    /// A control changed a setting: shown at once, saved after. `None` while
    /// another save runs (today's controls are disabled then) or when
    /// nothing changes. The suggestion's buttons stay enabled during a
    /// save, so a dismissal then waits for it ([`Self::saved`]) instead.
    pub fn change(&mut self, change: Change) -> Option<Save> {
        if self.saving {
            if change == Change::DismissSuggestion {
                self.dismiss_waits = true;
            }
            return None;
        }
        let next = self.settings.with(&change);
        if next == self.settings {
            return None;
        }
        let before = std::mem::replace(&mut self.settings, next);
        self.saving = true;
        self.sync.save_started();
        self.save_error = None;
        Some(Save { change, before })
    }

    /// A save's answer: the stored settings, or the change rolled back and
    /// the reason shown. The last settings event heard while it ran is shown
    /// in place of the answer, as it is never older (`pages::settings_sync`).
    pub fn saved(&mut self, save: Save, answer: Result<ModelsSettings, CommandError>) -> Saved {
        self.saving = false;
        let stored = match answer {
            Ok(stored) => Some(stored),
            Err(error) => {
                self.settings = save.before;
                self.save_error = Some(friendly_message(&error));
                None
            }
        };
        let moved = match self.sync.answered(stored) {
            Some(settings) => self.show_settings(settings),
            None => false,
        };
        let next = if std::mem::take(&mut self.dismiss_waits) {
            self.change(Change::DismissSuggestion)
        } else {
            None
        };
        Saved {
            next,
            moved,
            read_again: self.read_again(),
        }
    }

    // ---- what is drawn ----

    fn suggestion(&self) -> Option<Suggestion> {
        if self.settings.suggestion_dismissed || self.dismiss_waits {
            return None;
        }
        let from = self.selected_model()?;
        if from.id != "tiny.en" && from.id != "base.en" {
            return None;
        }
        let to = self.model("small.en-q5_1")?;
        let downloaded = is_downloaded(self.status_of(to));
        Some(Suggestion {
            from_id: from.id.clone(),
            to_id: to.id.clone(),
            text: format!(
                "More accurate than {}, a {} download.",
                from.name, to.disk_size_label
            ),
            accept: if downloaded {
                "Switch to Small English".into()
            } else {
                "Download and switch".into()
            },
            keep: format!("Keep {}", from.name),
            enabled: self.busy.is_none(),
        })
    }

    fn row(&self, model: &ModelInfo) -> Row {
        let status = self.status_of(model);
        let selected = self.is_selected(model);
        let downloaded = is_downloaded(status);
        let downloading = status == ModelStatus::Downloading;
        let busy = self.busy.as_deref() == Some(model.id.as_str());
        let (accuracy, speed, recommended) =
            guide(&model.id, model.engine).unwrap_or((0, 0, false));
        let has_guide = accuracy > 0;
        let languages = if model.engine == EngineKind::Parakeet {
            "25 European languages"
        } else if model.multilingual {
            "Multilingual"
        } else {
            "English-only"
        };
        let external = if model.source == Some(ModelSource::ExternalCache) {
            " · external model dir"
        } else {
            ""
        };
        Row {
            id: model.id.clone(),
            name: model.name.clone(),
            recommended,
            accuracy,
            speed,
            support: if has_guide {
                support(model.engine)
                    .iter()
                    .map(|(label, on)| {
                        let text = if *on {
                            (*label).to_string()
                        } else {
                            format!("{label} (not used)")
                        };
                        (text, *on)
                    })
                    .collect()
            } else {
                Vec::new()
            },
            sub: format!(
                "{} · {} · {}{}",
                model.disk_size_label, languages, model.filename, external
            ),
            credit: model.credit.map(|c| c.text.to_string()).unwrap_or_default(),
            license: model
                .credit
                .map(|c| c.license.to_string())
                .unwrap_or_default(),
            license_url: model
                .credit
                .map(|c| c.license_url.to_string())
                .unwrap_or_default(),
            downloading,
            progress: progress_share(model, self.progress.get(&model.id)),
            selected,
            can_select: downloaded && !busy && !selected,
            pill: status_pill(status).map(|(label, kind)| (label.to_string(), kind)),
            show_download: !downloaded && !downloading && status != ModelStatus::Failed,
            download_label: if busy {
                "Starting...".into()
            } else {
                "Download".into()
            },
            show_retry: status == ModelStatus::Failed,
            show_cancel: downloading,
            show_delete: downloaded && model.source == Some(ModelSource::AppData),
            busy,
        }
    }

    /// The rows in the catalog's order: downloaded models first, then the
    /// catalog's, with the filter applied.
    fn rows(&self) -> Vec<Row> {
        let mut ordered: Vec<&ModelInfo> = self.models.iter().collect();
        // A stable sort keeps the catalog's order within each group.
        ordered.sort_by_key(|m| !is_downloaded(self.status_of(m)));
        ordered
            .into_iter()
            .filter(|m| match self.filter {
                Filter::All => true,
                Filter::English => !m.multilingual,
                Filter::Multilingual => m.multilingual,
            })
            .map(|m| self.row(m))
            .collect()
    }

    fn engine_line(&self) -> String {
        let Some(selected) = self.selected_model() else {
            return "Select a downloaded model below".into();
        };
        if !is_downloaded(self.status_of(selected)) {
            return "Download this model to use it".into();
        }
        match &self.engine {
            Some(status) if status.model_id.as_deref() == Some(selected.id.as_str()) => {
                engine_state_label(status)
            }
            _ => "Ready for dictation".into(),
        }
    }

    fn gpu_view(&self) -> ((String, Pill), String, Vec<String>, usize) {
        let gpu = &self.gpu;
        let available = gpu.probe.as_ref().is_some_and(|p| p.available);
        let badge = if gpu.probing {
            ("Detecting".to_string(), Pill::Pending)
        } else if available {
            ("GPU".to_string(), Pill::Ready)
        } else {
            ("CPU".to_string(), Pill::Preserve)
        };
        let line = if gpu.probing {
            "Detecting your graphics card...".to_string()
        } else {
            match &gpu.probe {
                Some(probe) if probe.probed && probe.available => format!(
                    "Detected: {}",
                    probe
                        .devices
                        .iter()
                        .map(|d| d.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some(probe) if probe.probed => {
                    "No supported graphics card found, so Scribe uses the processor.".into()
                }
                _ => "Couldn't check yet. Download a model first.".into(),
            }
        };
        let devices = match &gpu.probe {
            Some(probe) if probe.devices.len() > 1 => std::iter::once("Automatic".to_string())
                .chain(probe.devices.iter().map(|d| {
                    if d.integrated {
                        format!("{} (integrated)", d.name)
                    } else {
                        d.name.clone()
                    }
                }))
                .collect(),
            _ => Vec::new(),
        };
        let current = match (self.settings.gpu_device, &gpu.probe) {
            (Some(index), Some(probe)) => probe
                .devices
                .iter()
                .position(|d| d.index == index)
                .map_or(0, |i| i + 1),
            _ => 0,
        };
        (badge, line, devices, current)
    }

    pub fn view(&self) -> View {
        let selected = self.selected_model();
        let downloaded = self.downloaded_count();
        let total: u64 = self
            .models
            .iter()
            .filter(|m| is_downloaded(self.status_of(m)))
            .filter_map(|m| m.size_bytes)
            .sum();
        let keep = self.engine.as_ref().map(|status| KeepRow {
            on: status.keep_loaded,
            enabled: !self.saving && status.state != LoadState::PerDictation,
            caveat: keep_loaded_caveat(status),
            more: keep_loaded_more(status),
            parakeet: status.engine == EngineKind::Parakeet,
        });
        let unload = self
            .engine
            .as_ref()
            .filter(|s| !s.keep_loaded && s.state != LoadState::PerDictation)
            .map(|_| {
                UNLOAD_MODEL_AFTER_MINUTES
                    .iter()
                    .position(|m| *m == self.settings.unload_after_minutes)
                    .unwrap_or(0)
            });
        let rows = self.rows();
        let empty = if !self.loading && self.models.is_empty() {
            "No speech models are available from the local catalog."
        } else if !self.models.is_empty() && rows.is_empty() {
            "No models match this filter."
        } else {
            ""
        };
        // The language notice: non-English work asked of an English-only
        // model; nothing while the list loads.
        let wants_multilingual = self.settings.translate
            || self.settings.language == LANGUAGE_AUTO
            || (self.settings.language != "en" && !self.settings.language.is_empty());
        let multilingual_notice = wants_multilingual && selected.is_some_and(|m| !m.multilingual);
        let (gpu_badge, gpu_line, gpu_devices, gpu_device) = self.gpu_view();
        View {
            save_error: self.save_error.clone().unwrap_or_default(),
            error: self.error.clone().unwrap_or_default(),
            refreshing: self.loading,
            suggestion: self.suggestion(),
            dictating: self.dictating,
            active_name: selected
                .map(|m| m.name.clone())
                .or_else(|| self.settings.selected_model_id.clone())
                .unwrap_or_else(|| "No model selected".into()),
            engine_line: self.engine_line(),
            storage: disk_used_label(total),
            storage_count: if downloaded == 1 {
                "1 model downloaded".into()
            } else {
                format!("{downloaded} models downloaded")
            },
            keep,
            unload,
            saving: self.saving,
            catalog_open: self.catalog_open,
            catalog_meta: format!("{downloaded} of {} downloaded", self.models.len()),
            loading: self.loading,
            empty: empty.into(),
            filter: self.filter.index(),
            show_filter: !self.models.is_empty(),
            rows,
            parakeet: self.settings.selected_model_id.as_deref() == Some(PARAKEET_V3_ID),
            language: language_index(&self.settings.language),
            translate: self.settings.translate,
            multilingual_notice,
            gpu_badge,
            gpu_on: self.settings.gpu,
            gpu_line,
            gpu_devices,
            gpu_device,
        }
    }
}
