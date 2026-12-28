//! A fixture engine for the Models and language page's proofs and tests:
//! models, settings, the speech engine's status and the GPU probe kept in
//! memory, never the network and never a real models folder. A download
//! moves in steps a test can hold and release, stops when cancelled, and can
//! be made to fail; any command can be held (to prove it blocks nothing
//! else) or made to fail. Every command it hears is written, one per line,
//! to its journal (`models-calls.txt` in the data folder for a proof run).
//! It announces what the real engine announces (download progress, the
//! settings after a save or a selection) through its `emit` hook.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use scribe_core::{
    error::CommandError,
    events::CoreEvent,
    gpu::{GpuProbe, VulkanDevice},
    model_manager::ModelDownloadProgress,
    models::{EngineKind, ModelCredit, ModelInfo, ModelSource, ModelStatus, PARAKEET_V3_ID},
    process_info::ProcessMemory,
    settings::{AppSettings, GpuAcceleration, Language},
    speech_engine::{EngineStatus, LoadState, Measurement},
};

use super::engine::{Change, ModelsEngine, ModelsSettings};
use crate::demo_text::not_in_demo;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Emit = Box<dyn Fn(&CoreEvent) + Send + Sync>;

/// The catalog the gallery's mock of today's app answers with
/// (`native/gallery/web/mock-ipc.js`), so the pictures of both sides show
/// the same list: id, name, file, size label, multilingual.
const CATALOG: [(&str, &str, &str, &str, bool); 11] = [
    (
        "tiny.en",
        "Tiny English",
        "ggml-tiny.en.bin",
        "75 MiB",
        false,
    ),
    (
        "base.en",
        "Base English",
        "ggml-base.en.bin",
        "142 MiB",
        false,
    ),
    (
        "small.en",
        "Small English",
        "ggml-small.en.bin",
        "466 MiB",
        false,
    ),
    (
        "small.en-q5_1",
        "Small English Q5_1",
        "ggml-small.en-q5_1.bin",
        "181 MiB",
        false,
    ),
    (
        "medium.en",
        "Medium English",
        "ggml-medium.en.bin",
        "1.5 GiB",
        false,
    ),
    (
        "tiny",
        "Tiny (Multilingual)",
        "ggml-tiny.bin",
        "75 MiB",
        true,
    ),
    (
        "base",
        "Base (Multilingual)",
        "ggml-base.bin",
        "142 MiB",
        true,
    ),
    (
        "small",
        "Small (Multilingual)",
        "ggml-small.bin",
        "466 MiB",
        true,
    ),
    (
        "medium",
        "Medium (Multilingual)",
        "ggml-medium.bin",
        "1.5 GiB",
        true,
    ),
    (
        "large-v3-turbo-q5_0",
        "Large v3 Turbo Q5_0 (Multilingual)",
        "ggml-large-v3-turbo-q5_0.bin",
        "547 MiB",
        true,
    ),
    (
        "large-v3-turbo",
        "Large v3 Turbo (Multilingual)",
        "ggml-large-v3-turbo.bin",
        "1.5 GiB",
        true,
    ),
];

/// The mock's downloaded models, and the size it gives each.
const DOWNLOADED: [&str; 3] = ["small.en-q5_1", "base.en", "large-v3-turbo-q5_0"];
const DOWNLOADED_BYTES: u64 = 189_000_000;
/// What one fixture download is, in bytes.
pub const DOWNLOAD_BYTES: u64 = 100_000_000;

/// Parakeet's catalog entry (`crates/scribe-core/src/models.rs`).
const PARAKEET_CREDIT: ModelCredit = ModelCredit {
    text: "Parakeet TDT 0.6B v3 by NVIDIA, used under",
    license: "CC BY 4.0",
    license_url: "https://creativecommons.org/licenses/by/4.0/",
    source_url: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
};

fn model(id: &str, name: &str, filename: &str, size: &str, multilingual: bool) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: name.into(),
        filename: filename.into(),
        download_url: String::new(),
        disk_size_label: size.into(),
        local_path: None,
        source: None,
        size_bytes: None,
        status: ModelStatus::NotDownloaded,
        checksum: None,
        selected: false,
        downloaded_at: None,
        multilingual,
        engine: EngineKind::Whisper,
        credit: None,
    }
}

fn mark_downloaded(model: &mut ModelInfo, bytes: u64) {
    model.status = ModelStatus::Downloaded;
    model.source = Some(ModelSource::AppData);
    model.size_bytes = Some(bytes);
    model.local_path = Some(format!(
        r"{}\{}",
        not_in_demo!(
            r"C:\Users\you\AppData\Roaming\Scribe\models",
            r"C:\Users\Maya\AppData\Roaming\Scribe\models",
        ),
        model.filename
    ));
}

/// The models of a scene: `models` (the mock's: three downloaded, Small
/// English Q5_1 selected), `none` (nothing downloaded) or `parakeet` (the
/// mock's, Parakeet added, downloaded and selected).
pub fn models_for(scene: &str, selected: Option<&str>) -> Vec<ModelInfo> {
    let mut models: Vec<ModelInfo> = CATALOG
        .iter()
        .map(|(id, name, file, size, multi)| model(id, name, file, size, *multi))
        .collect();
    if scene == "parakeet" {
        let mut parakeet = model(
            PARAKEET_V3_ID,
            "Parakeet v3 (25 languages)",
            "parakeet-tdt-0.6b-v3.gguf",
            "640 MiB",
            true,
        );
        parakeet.engine = EngineKind::Parakeet;
        parakeet.credit = Some(PARAKEET_CREDIT);
        mark_downloaded(&mut parakeet, 671_000_000);
        models.push(parakeet);
    }
    if scene != "none" {
        for model in models.iter_mut() {
            if DOWNLOADED.contains(&model.id.as_str()) {
                mark_downloaded(model, DOWNLOADED_BYTES);
            }
        }
    }
    for model in models.iter_mut() {
        if Some(model.id.as_str()) == selected && model.status == ModelStatus::Downloaded {
            model.status = ModelStatus::Selected;
            model.selected = true;
        }
    }
    models
}

/// The speech engine's status the fixture starts with: Small English Q5_1
/// loaded and kept loaded, with measured numbers.
pub fn engine_status(model_id: &str, keep_loaded: bool) -> EngineStatus {
    let memory = ProcessMemory {
        ram_bytes: Some(412 * 1024 * 1024),
        gpu_bytes: Some(808 * 1024 * 1024),
        commit_bytes: Some(1_288_490_189),
    };
    EngineStatus {
        engine: if model_id == PARAKEET_V3_ID {
            EngineKind::Parakeet
        } else {
            EngineKind::Whisper
        },
        model_id: Some(model_id.into()),
        model_name: Some(model_id.into()),
        state: if keep_loaded {
            LoadState::Loaded
        } else {
            LoadState::NotLoaded
        },
        memory: keep_loaded.then_some(memory),
        keep_loaded,
        measured: Some(Measurement {
            load_ms: Some(1400),
            memory: Some(memory),
        }),
    }
}

/// The mock's GPUs: a discrete card and an integrated one.
pub fn two_gpus() -> GpuProbe {
    GpuProbe {
        available: true,
        devices: vec![
            VulkanDevice {
                index: 0,
                name: "AMD Radeon RX 7800 XT".into(),
                integrated: false,
            },
            VulkanDevice {
                index: 1,
                name: "AMD Radeon(TM) Graphics".into(),
                integrated: true,
            },
        ],
        probed: true,
        recommended_index: Some(0),
    }
}

/// A gate a held call waits at until the test lets it go.
#[derive(Default)]
struct Gates {
    held: Mutex<HashSet<String>>,
    moved: Condvar,
}

impl Gates {
    fn hold(&self, name: &str) {
        lock(&self.held).insert(name.into());
    }

    fn release(&self, name: &str) {
        lock(&self.held).remove(name);
        self.moved.notify_all();
    }

    /// Waits while `name` is held (at most a minute: a test that forgot to
    /// release fails on its own assertions instead of hanging).
    fn pass(&self, name: &str) {
        let mut held = lock(&self.held);
        let mut waited = Duration::ZERO;
        while held.contains(name) && waited < Duration::from_secs(60) {
            let (next, _) = self
                .moved
                .wait_timeout(held, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner);
            held = next;
            waited += Duration::from_millis(50);
        }
    }
}

pub struct FixtureModels {
    settings: Mutex<ModelsSettings>,
    models: Mutex<Vec<ModelInfo>>,
    status: Mutex<Option<EngineStatus>>,
    gpu: Mutex<GpuProbe>,
    /// The running downloads and their cancel flags.
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// How many steps a download takes, and the downloads that fail.
    steps: Mutex<u32>,
    failing: Mutex<HashSet<String>>,
    /// The command that fails next, and its message.
    fail_next: Mutex<Option<(String, String)>>,
    gates: Gates,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
    emit: Option<Emit>,
}

impl FixtureModels {
    /// The mock's scene: three models downloaded, Small English Q5_1
    /// selected and loaded, two GPUs, today's default settings.
    pub fn new(journal: Option<PathBuf>) -> Self {
        let settings = ModelsSettings {
            selected_model_id: Some("small.en-q5_1".into()),
            ..ModelsSettings::default()
        };
        Self {
            models: Mutex::new(models_for("models", settings.selected_model_id.as_deref())),
            settings: Mutex::new(settings),
            status: Mutex::new(Some(engine_status("small.en-q5_1", true))),
            gpu: Mutex::new(two_gpus()),
            active: Mutex::new(HashMap::new()),
            steps: Mutex::new(4),
            failing: Mutex::new(HashSet::new()),
            fail_next: Mutex::new(None),
            gates: Gates::default(),
            calls: Mutex::new(Vec::new()),
            journal,
            emit: None,
        }
    }

    /// Announces events through `emit` (the shell's state, a test's page).
    pub fn with_emit(mut self, emit: impl Fn(&CoreEvent) + Send + Sync + 'static) -> Self {
        self.emit = Some(Box::new(emit));
        self
    }

    /// A scene's models, the selection and the engine's status with it.
    pub fn set_scene(&self, scene: &str, selected: Option<&str>) {
        *lock(&self.models) = models_for(scene, selected);
        lock(&self.settings).selected_model_id = selected.map(str::to_owned);
        *lock(&self.status) = selected.map(|id| engine_status(id, true));
    }

    pub fn set_settings(&self, settings: ModelsSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> ModelsSettings {
        lock(&self.settings).clone()
    }

    pub fn set_engine_status(&self, status: Option<EngineStatus>) {
        *lock(&self.status) = status;
    }

    pub fn set_gpu(&self, probe: GpuProbe) {
        *lock(&self.gpu) = probe;
    }

    pub fn models_now(&self) -> Vec<ModelInfo> {
        lock(&self.models).clone()
    }

    pub fn status_of(&self, id: &str) -> Option<ModelStatus> {
        lock(&self.models)
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.status)
    }

    /// Each download takes `steps` steps (one progress event each).
    pub fn set_steps(&self, steps: u32) {
        *lock(&self.steps) = steps.max(1);
    }

    /// The download of `id` fails at its end, as a bad checksum does.
    pub fn fail_download(&self, id: &str) {
        lock(&self.failing).insert(id.into());
    }

    /// The next call of `command` (a call's first word in [`Self::calls`]:
    /// `settings`, `set`, `models`, `download`, `retry`, `cancel`,
    /// `delete`, `select`, `open-folder`, `engine-status`, `open-link`)
    /// fails with `message`.
    pub fn fail_next(&self, command: &str, message: &str) {
        *lock(&self.fail_next) = Some((command.to_string(), message.to_string()));
    }

    /// Calls named `name` wait until [`Self::release`]: a command (`select`,
    /// `delete`, `open-folder`, `probe`, `models`, `settings`, `set`), or `download <id>` for
    /// each step of that download.
    pub fn hold(&self, name: &str) {
        self.gates.hold(name);
    }

    pub fn release(&self, name: &str) {
        self.gates.release(name);
    }

    pub fn is_downloading(&self, id: &str) -> bool {
        lock(&self.active).contains_key(id)
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn send(&self, event: CoreEvent) {
        if let Some(emit) = &self.emit {
            emit(&event);
        }
    }

    fn announce_settings(&self) {
        let s = self.stored();
        let mut settings = AppSettings {
            selected_model_id: s.selected_model_id,
            language: Language::default(),
            translate_to_english: s.translate,
            gpu_acceleration: if s.gpu {
                GpuAcceleration::Auto
            } else {
                GpuAcceleration::Off
            },
            gpu_device_index: s.gpu_device,
            keep_whisper_loaded: s.keep_whisper_loaded,
            keep_parakeet_loaded: s.keep_parakeet_loaded,
            unload_model_after_minutes: s.unload_after_minutes,
            model_suggestion_dismissed: s.suggestion_dismissed,
            ..AppSettings::default()
        };
        if let Ok(language) = serde_json::from_value(s.language.into()) {
            settings.language = language;
        }
        self.send(CoreEvent::SettingsChanged(settings));
    }

    /// Writes down `call`; fails when it is the command [`Self::fail_next`]
    /// named (the call's first word), so a command running at the same
    /// time (the GPU probe, a list) cannot take another's failure.
    fn record(&self, call: String) -> Result<(), CommandError> {
        let command = call.split(' ').next().unwrap_or_default().to_owned();
        self.note(call);
        self.refused(&command)
    }

    /// The failure [`Self::fail_next`] set for `command`, once.
    fn refused(&self, command: &str) -> Result<(), CommandError> {
        let mut fail = lock(&self.fail_next);
        match fail.take() {
            Some((named, message)) if named == command => {
                Err(CommandError::new("fixture_failure", message))
            }
            other => {
                *fail = other;
                Ok(())
            }
        }
    }

    /// Writes down `call` of a command that cannot fail (the GPU probe).
    /// Calls come from several threads at once (a download, the probe, a
    /// list): each is written whole, as one `write_all`, under the calls'
    /// lock, so two never run together on one line (native/README.md,
    /// lesson 28) and the journal keeps the order of [`Self::calls`].
    fn note(&self, call: String) {
        log::info!("Fixture models engine: {call}");
        let mut calls = lock(&self.calls);
        if let Some(path) = &self.journal {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture models engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        calls.push(call);
    }

    fn info(&self, id: &str) -> Result<ModelInfo, CommandError> {
        lock(&self.models)
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| {
                CommandError::new(
                    "unknown_model",
                    format!("Unknown speech model '{id}'. Choose a model from the catalog."),
                )
            })
    }

    fn set_status(&self, id: &str, status: ModelStatus) {
        if let Some(model) = lock(&self.models).iter_mut().find(|m| m.id == id) {
            model.status = status;
        }
    }

    fn progress(&self, id: &str, bytes: u64, status: ModelStatus) {
        self.send(CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
            model_id: id.into(),
            bytes_downloaded: bytes,
            total_bytes: Some(DOWNLOAD_BYTES),
            percent: Some(bytes as f64 / DOWNLOAD_BYTES as f64 * 100.0),
            status,
        }));
    }

    /// One download, as `model_manager::download_model` runs it: refused
    /// while the same model downloads; progress in steps; a cancel stops it
    /// before the next step and leaves no model; a failure leaves the model
    /// "failed"; a finished one is downloaded (and selected, if it was).
    fn run_download(&self, id: &str) -> Result<ModelInfo, CommandError> {
        let model = self.info(id)?;
        let flag = {
            let mut active = lock(&self.active);
            if active.contains_key(id) {
                return Err(CommandError::new(
                    "model_download_in_progress",
                    format!("{id} is already downloading."),
                ));
            }
            let flag = Arc::new(AtomicBool::new(false));
            active.insert(id.into(), flag.clone());
            flag
        };
        self.set_status(id, ModelStatus::Downloading);
        self.progress(id, 0, ModelStatus::Downloading);
        let steps = *lock(&self.steps);
        let gate = format!("download {id}");
        let mut result = Ok(());
        for step in 1..=steps {
            self.gates.pass(&gate);
            if flag.load(Ordering::SeqCst) {
                result = Err(CommandError::new(
                    "model_download_cancelled",
                    format!("Download for {} was cancelled.", model.name),
                ));
                break;
            }
            self.progress(
                id,
                DOWNLOAD_BYTES * u64::from(step) / u64::from(steps),
                ModelStatus::Downloading,
            );
        }
        if result.is_ok() && lock(&self.failing).contains(id) {
            result = Err(CommandError::new(
                "model_checksum_mismatch",
                format!(
                    "Downloaded {} did not match the expected checksum. Retry the download.",
                    model.name
                ),
            ));
        }
        lock(&self.active).remove(id);
        match result {
            Ok(()) => {
                let selected = self.stored().selected_model_id.as_deref() == Some(id);
                let status = if selected {
                    ModelStatus::Selected
                } else {
                    ModelStatus::Downloaded
                };
                if let Some(m) = lock(&self.models).iter_mut().find(|m| m.id == id) {
                    mark_downloaded(m, DOWNLOAD_BYTES);
                    m.status = status;
                }
                self.progress(id, DOWNLOAD_BYTES, status);
                self.info(id)
            }
            Err(error) => {
                let status = if error.code == "model_download_cancelled" {
                    ModelStatus::NotDownloaded
                } else {
                    ModelStatus::Failed
                };
                self.set_status(id, status);
                self.send(CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
                    model_id: id.into(),
                    bytes_downloaded: 0,
                    total_bytes: None,
                    percent: None,
                    status,
                }));
                Err(error)
            }
        }
    }
}

impl ModelsEngine for FixtureModels {
    fn settings(&self) -> Result<ModelsSettings, CommandError> {
        self.gates.pass("settings");
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn change(&self, change: &Change) -> Result<ModelsSettings, CommandError> {
        self.gates.pass("set");
        self.record(format!("set {}", change.describe()))?;
        let stored = {
            let mut settings = lock(&self.settings);
            *settings = settings.with(change);
            settings.clone()
        };
        self.announce_settings();
        // The warm engine follows its keep-loaded setting and says so
        // (`EngineStatus`), as the real one does after a save.
        if let Change::KeepWhisperLoaded(on) | Change::KeepParakeetLoaded(on) = change {
            let status = {
                let mut status = lock(&self.status);
                if let Some(status) = status.as_mut() {
                    status.keep_loaded = *on;
                }
                status.clone()
            };
            if let (Some(status), Some(emit)) = (status, &self.emit) {
                emit(&CoreEvent::EngineStatus(status));
            }
        }
        Ok(stored)
    }

    fn models(&self) -> Result<Vec<ModelInfo>, CommandError> {
        self.gates.pass("models");
        self.record("models".into())?;
        let active = lock(&self.active).keys().cloned().collect::<HashSet<_>>();
        let mut models = self.models_now();
        for model in models.iter_mut() {
            if active.contains(&model.id) {
                model.status = ModelStatus::Downloading;
            }
        }
        Ok(models)
    }

    fn download(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        self.record(format!("download {model_id}"))?;
        self.run_download(model_id)
    }

    fn retry(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        self.record(format!("retry {model_id}"))?;
        lock(&self.failing).remove(model_id);
        self.run_download(model_id)
    }

    fn cancel(&self, model_id: &str) -> Result<(), CommandError> {
        // Written down only once the download is told to stop: a test that
        // sees the cancel in the calls lets the held download go, which
        // must not finish before it is told.
        let answer = self.refused("cancel");
        if answer.is_ok()
            && let Some(flag) = lock(&self.active).get(model_id)
        {
            flag.store(true, Ordering::SeqCst);
        }
        self.note(format!("cancel {model_id}"));
        answer
    }

    fn delete(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        self.gates.pass("delete");
        self.record(format!("delete {model_id}"))?;
        let was_selected = {
            let mut models = lock(&self.models);
            if let Some(m) = models.iter_mut().find(|m| m.id == model_id) {
                m.status = ModelStatus::NotDownloaded;
                m.source = None;
                m.size_bytes = None;
                m.local_path = None;
                m.selected = false;
            }
            let mut settings = lock(&self.settings);
            let was = settings.selected_model_id.as_deref() == Some(model_id);
            if was {
                settings.selected_model_id = None;
            }
            was
        };
        if was_selected {
            self.announce_settings();
        }
        self.info(model_id)
    }

    fn select(&self, model_id: &str) -> Result<ModelInfo, CommandError> {
        self.gates.pass("select");
        self.record(format!("select {model_id}"))?;
        let model = self.info(model_id)?;
        if model.source.is_none() {
            return Err(CommandError::new(
                "speech_model_needed",
                format!(
                    "{} is not downloaded. Choose a model you have, or download it, on the Models & language page.",
                    model.name
                ),
            ));
        }
        {
            let mut models = lock(&self.models);
            for m in models.iter_mut() {
                let chosen = m.id == model_id;
                m.selected = chosen;
                if chosen {
                    m.status = ModelStatus::Selected;
                } else if m.status == ModelStatus::Selected || m.status == ModelStatus::Loaded {
                    m.status = ModelStatus::Downloaded;
                }
            }
        }
        lock(&self.settings).selected_model_id = Some(model_id.into());
        self.announce_settings();
        self.info(model_id)
    }

    fn open_folder(&self) -> Result<(), CommandError> {
        self.gates.pass("open-folder");
        self.record("open-folder".into())
    }

    fn engine_status(&self) -> Result<EngineStatus, CommandError> {
        self.record("engine-status".into())?;
        lock(&self.status)
            .clone()
            .ok_or_else(|| CommandError::new("fixture_failure", "No engine status"))
    }

    fn probe_gpu(&self) -> GpuProbe {
        self.gates.pass("probe");
        self.note("probe".into());
        lock(&self.gpu).clone()
    }

    fn open_link(&self, url: &str) -> Result<(), CommandError> {
        self.record(format!("open-link {url}"))
    }
}
