use std::{
    collections::HashMap,
    fs,
    future::Future,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use chrono::Utc;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    backend::BackendState,
    core::Core,
    db::Database,
    error::CommandError,
    events::CoreEvent,
    host::Host,
    models::{
        self, CatalogModel, ModelInfo, ModelRecord, ModelSource, ModelStatus, DEFAULT_MODEL_ID,
    },
    paths::Paths,
    settings::AppSettings,
};

#[derive(Default)]
pub struct DownloadRegistry {
    active: Mutex<HashMap<String, Running>>,
    /// Set by [`DownloadRegistry::cancel_all`] (under `active`'s lock): no
    /// download starts once the shell has begun to quit.
    closing: AtomicBool,
}

/// A download from its start until its last progress event is out.
struct Running {
    cancel: Arc<AtomicBool>,
    /// Over, but for that event: it no longer counts as downloading.
    ended: bool,
}

/// How long a new download of a model waits for the cancelled one before it
/// to end, which takes a moment ([`CANCEL_CHECK`]).
const CANCELLED_ENDS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
struct ResolvedModelFile {
    path: PathBuf,
    source: ModelSource,
    size_bytes: u64,
}

impl DownloadRegistry {
    /// Counts the model as downloading. One whose download was just cancelled
    /// is waited for first: both write the same `.part` file and record.
    fn start(&self, model_id: &str) -> Result<Arc<AtomicBool>, CommandError> {
        let deadline = Instant::now() + CANCELLED_ENDS_WITHIN;
        loop {
            let mut active = self.active.lock().map_err(|_| {
                CommandError::new(
                    "model_download_state_unavailable",
                    "Could not access model download state.",
                )
            })?;

            if self.closing.load(Ordering::SeqCst) {
                return Err(CommandError::new(
                    "model_download_closing",
                    "Scribe is quitting, so the download did not start.",
                ));
            }

            let Some(running) = active.get(model_id) else {
                let cancel = Arc::new(AtomicBool::new(false));
                let running = Running {
                    cancel: cancel.clone(),
                    ended: false,
                };
                active.insert(model_id.to_string(), running);
                return Ok(cancel);
            };
            let ending = running.ended || running.cancel.load(Ordering::SeqCst);
            if !ending || Instant::now() >= deadline {
                return Err(CommandError::new(
                    "model_download_in_progress",
                    format!("{} is already downloading.", model_id),
                ));
            }
            drop(active);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The model no longer counts as downloading; a new download of it still
    /// waits for [`DownloadRegistry::finish`].
    fn end(&self, model_id: &str) {
        if let Ok(mut active) = self.active.lock() {
            if let Some(running) = active.get_mut(model_id) {
                running.ended = true;
            }
        }
    }

    fn finish(&self, model_id: &str) {
        if let Ok(mut active) = self.active.lock() {
            active.remove(model_id);
        }
    }

    fn cancel(&self, model_id: &str) -> Result<bool, CommandError> {
        let active = self.active.lock().map_err(|_| {
            CommandError::new(
                "model_download_state_unavailable",
                "Could not access model download state.",
            )
        })?;

        match active.get(model_id) {
            Some(running) if !running.ended => {
                running.cancel.store(true, Ordering::SeqCst);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// At quit (the native shell's; today's app does not call it): from
    /// now on no download starts, every running one is asked to stop, and
    /// this waits up to `wait` for them to end, so each removes its `.part`
    /// file and puts its record back to "not downloaded" instead of leaving
    /// both behind. Each check asks every one still running again. A
    /// download stuck in a read past `wait` is left to the process's end.
    /// Returns how many were still running then.
    pub fn cancel_all(&self, wait: std::time::Duration) -> usize {
        let deadline = std::time::Instant::now() + wait;
        loop {
            let running = match self.active.lock() {
                Ok(active) => {
                    self.closing.store(true, Ordering::SeqCst);
                    for running in active.values() {
                        running.cancel.store(true, Ordering::SeqCst);
                    }
                    active.len()
                }
                Err(_) => 0,
            };
            if running == 0 || std::time::Instant::now() >= deadline {
                return running;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Whether [`DownloadRegistry::cancel_all`] has begun: no download
    /// starts any more.
    pub fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    fn is_downloading(&self, model_id: &str) -> bool {
        self.active
            .lock()
            .map(|active| active.get(model_id).is_some_and(|running| !running.ended))
            .unwrap_or(false)
    }
}

pub fn request_cancel_download(
    downloads: &DownloadRegistry,
    model_id: &str,
) -> Result<bool, CommandError> {
    downloads.cancel(model_id)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub bytes_downloaded: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
    pub status: ModelStatus,
}

/// Every catalog model with its status, from the models folder of `host`.
pub fn list_models(
    host: &dyn Host,
    db: &Database,
    downloads: &DownloadRegistry,
) -> Result<Vec<ModelInfo>, CommandError> {
    list_models_in(&ModelFolders::of(host), db, downloads)
}

fn list_models_in(
    folders: &ModelFolders,
    db: &Database,
    downloads: &DownloadRegistry,
) -> Result<Vec<ModelInfo>, CommandError> {
    let settings = db.get_settings()?;
    let records = db
        .list_model_records()?
        .into_iter()
        .map(|record| (record.id.clone(), record))
        .collect::<HashMap<_, _>>();

    models::catalog()
        .iter()
        .map(|catalog_model| {
            model_info_for_catalog(
                folders,
                *catalog_model,
                records.get(catalog_model.id),
                &settings,
                downloads,
            )
        })
        .collect()
}

/// Downloads a model into the models folder of `host`, sending its progress
/// to `host`. Blocks for the whole download, so it takes the database lock
/// only for each short read or write, never across the network transfer:
/// dictation and every other command keep working meanwhile.
///
/// When the chosen model is not on this PC and no other one is, the first
/// that finishes becomes the chosen one ([`becomes_the_chosen_one`]): the new
/// settings are announced and `after` runs (the speech engine follows them).
pub fn download_model(
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let catalog_model = catalog_model(model_id)?;
    download_model_announced_in(
        &ModelFolders::of(host),
        host,
        state,
        catalog_model,
        &catalog_model.download_url(),
        DOWNLOAD_STALL_LIMIT,
        after,
    )
}

/// [`download_model`] for a catalog entry, the address its file comes from
/// and how long the server may send nothing (a test gives its own). However
/// it ends, one last `model://download-progress` says so, sent once the
/// download no longer counts as running: a page that reads the list again on
/// it never finds the model still downloading. A new download of the model
/// begins only after it, so what it says is never taken for the new one's.
fn download_model_announced_in(
    folders: &ModelFolders,
    host: &dyn Host,
    state: &BackendState,
    catalog_model: CatalogModel,
    url: &str,
    stall: Duration,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let downloads = state.model_downloads();
    let cancel_flag = downloads.start(catalog_model.id)?;
    let result = download_catalog_model(
        folders,
        host,
        state,
        cancel_flag,
        catalog_model,
        url,
        stall,
        after,
    );
    downloads.end(catalog_model.id);
    let (bytes, total, status) = match &result {
        Ok(info) => (
            info.size_bytes.unwrap_or_default(),
            info.size_bytes,
            info.status,
        ),
        Err(error) => (0, None, status_after(error)),
    };
    emit_progress(host, catalog_model.id, bytes, total, status);
    downloads.finish(catalog_model.id);
    result
}

/// What a model is once its download ended with `error`.
fn status_after(error: &CommandError) -> ModelStatus {
    if error.code == "model_download_cancelled" {
        ModelStatus::NotDownloaded
    } else {
        ModelStatus::Failed
    }
}

/// Throws away a partial download, then downloads the model again.
pub fn retry_model_download(
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let catalog_model = catalog_model(model_id)?;
    let _ = fs::remove_file(ModelFolders::of(host).partial_path(catalog_model));
    download_model(host, state, model_id, after)
}

pub fn cancel_model_download(
    db: &Database,
    downloads: &DownloadRegistry,
    model_id: &str,
) -> Result<(), CommandError> {
    if downloads.cancel(model_id)? {
        return Ok(());
    }

    if let Some(mut record) = db.get_model_record(model_id)? {
        if record.status == ModelStatus::Downloading {
            record.status = ModelStatus::NotDownloaded;
            db.upsert_model_record(&record)?;
        }
    }

    Ok(())
}

/// The body of [`cancel_model_download_now`], over the backend alone (its
/// tests have no `Core`).
fn cancel_download(state: &BackendState, model_id: &str) -> Result<(), CommandError> {
    if request_cancel_download(state.model_downloads(), model_id)? {
        return Ok(());
    }
    let db = state.db()?;
    cancel_model_download(&db, state.model_downloads(), model_id)
}

// The model commands over the running engine, for every shell: the Tauri
// commands (`app/src-tauri/src/commands/models.rs`) and the native Models
// and language page call these, so both run the same code. Each blocks
// (a download for its whole transfer); call them off the interface thread.

/// `list_models`: every catalog model with its status.
pub fn list_models_now(core: &Core) -> Result<Vec<ModelInfo>, CommandError> {
    let state = core.backend();
    let db = state.db()?;
    list_models(core.host().as_ref(), &db, state.model_downloads())
}

/// `download_model`: downloads the model, its progress sent as
/// `model://download-progress` events. Returns when the download ended.
pub fn download_model_now(core: &Core, model_id: &str) -> Result<ModelInfo, CommandError> {
    download_model(core.host().as_ref(), core.backend(), model_id, |settings| {
        core.warm_transcriber().sync_with_settings(settings)
    })
}

/// `retry_model_download`: throws the partial file away and downloads again.
pub fn retry_model_download_now(core: &Core, model_id: &str) -> Result<ModelInfo, CommandError> {
    retry_model_download(core.host().as_ref(), core.backend(), model_id, |settings| {
        core.warm_transcriber().sync_with_settings(settings)
    })
}

/// `cancel_model_download`: stops the model's running download without
/// waiting for the database (the download holds it only for short writes,
/// but a cancel must never queue behind one); when none runs, a record left
/// saying "downloading" (an earlier run that ended without finishing) goes
/// back to not downloaded.
pub fn cancel_model_download_now(core: &Core, model_id: &str) -> Result<(), CommandError> {
    cancel_download(core.backend(), model_id)
}

/// `delete_model`: deletes the model's files; when it was the selected one,
/// the cleared selection is announced and the speech engine follows it.
pub fn delete_model_now(core: &Core, model_id: &str) -> Result<ModelInfo, CommandError> {
    delete_model_announced(core.host().as_ref(), core.backend(), model_id, |settings| {
        core.warm_transcriber().sync_with_settings(settings)
    })
}

/// `select_model`: checks the model's file and selects it; the speech
/// engine unloads the old model before the new one loads.
pub fn select_model_now(core: &Core, model_id: &str) -> Result<ModelInfo, CommandError> {
    select_model_announced(core.host().as_ref(), core.backend(), model_id, |settings| {
        core.warm_transcriber().sync_with_settings(settings)
    })
}

fn delete_model_in(
    folders: &ModelFolders,
    db: &Database,
    model_id: &str,
) -> Result<ModelInfo, CommandError> {
    let catalog_model = catalog_model(model_id)?;
    let model_path = folders.model_path(catalog_model);
    let part_path = folders.partial_path(catalog_model);

    match fs::remove_file(&model_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CommandError::new(
                "model_delete_failed",
                format!("Could not delete {}. {}", catalog_model.filename, error),
            ))
        }
    }

    let _ = fs::remove_file(part_path);

    let mut settings = db.get_settings()?;
    let was_selected = settings.selected_model_id.as_deref() == Some(model_id);
    if was_selected && resolve_model_file(folders, catalog_model).is_none() {
        settings.selected_model_id = None;
        db.save_settings(&settings)?;
    }

    let record = ModelRecord {
        id: catalog_model.id.to_string(),
        name: catalog_model.name.to_string(),
        filename: catalog_model.filename.to_string(),
        local_path: None,
        size_bytes: None,
        status: ModelStatus::NotDownloaded,
        checksum: Some(catalog_model.expected_sha256.to_owned()),
        selected: false,
        downloaded_at: None,
    };
    db.upsert_model_record(&record)?;

    let registry = DownloadRegistry::default();
    model_info_for_catalog(folders, catalog_model, Some(&record), &settings, &registry)
}

fn select_model_in(
    folders: &ModelFolders,
    state: &BackendState,
    model_id: &str,
) -> Result<ModelInfo, CommandError> {
    select_catalog_model_in(folders, state, catalog_model(model_id)?)
}

/// [`select_model_in`] for a catalog entry (a test gives a tiny one).
fn select_catalog_model_in(
    folders: &ModelFolders,
    state: &BackendState,
    catalog_model: CatalogModel,
) -> Result<ModelInfo, CommandError> {
    let model_id = catalog_model.id;
    let resolved = match resolve_model_file(folders, catalog_model) {
        Some(resolved) if resolved.path.is_file() => resolved,
        _ => {
            let record = state.db()?.get_model_record(model_id)?;
            return Err(absent_model(
                folders,
                state.model_downloads(),
                catalog_model,
                record.as_ref(),
                true,
            ));
        }
    };
    let path = resolved.path;

    // Verify before saving the selection: a file that fails the hash check must
    // never become the active model.
    verify_model_file_checksum(catalog_model, &path)?;

    let db = state.db()?;
    let mut settings = db.get_settings()?;
    settings.selected_model_id = Some(model_id.to_string());
    db.save_settings(&settings)?;

    let record = ModelRecord {
        id: catalog_model.id.to_string(),
        name: catalog_model.name.to_string(),
        filename: catalog_model.filename.to_string(),
        local_path: Some(path.to_string_lossy().to_string()),
        size_bytes: Some(resolved.size_bytes),
        status: ModelStatus::Selected,
        checksum: Some(catalog_model.expected_sha256.to_owned()),
        selected: true,
        downloaded_at: Some(Utc::now()),
    };
    db.upsert_model_record(&record)?;
    db.mark_model_selected(model_id)?;

    let registry = DownloadRegistry::default();
    model_info_for_catalog(folders, catalog_model, Some(&record), &settings, &registry)
}

/// The selected model (the default one when none is selected) and its file.
pub fn selected_model_path(
    host: &dyn Host,
    db: &Database,
) -> Result<(String, PathBuf), CommandError> {
    selected_model_path_in(&ModelFolders::of(host), db)
}

fn selected_model_path_in(
    folders: &ModelFolders,
    db: &Database,
) -> Result<(String, PathBuf), CommandError> {
    let settings = db.get_settings()?;
    let model_id = settings
        .selected_model_id
        .as_deref()
        .unwrap_or(DEFAULT_MODEL_ID);
    model_path_in(folders, db, model_id, settings.selected_model_id.is_some())
}

fn model_path_in(
    folders: &ModelFolders,
    db: &Database,
    model_id: &str,
    chosen: bool,
) -> Result<(String, PathBuf), CommandError> {
    let catalog_model = catalog_model(model_id)?;
    match resolve_model_file(folders, catalog_model) {
        Some(resolved) => Ok((catalog_model.id.to_string(), resolved.path)),
        None => Err(absent_model(
            folders,
            // The callers hold only the database; the file is absent either
            // way.
            &DownloadRegistry::default(),
            catalog_model,
            db.get_model_record(model_id)?.as_ref(),
            chosen,
        )),
    }
}

/// The error for a model whose file is not there, in words that fit what is
/// known: it is downloading now, or the only model on its way is (it becomes
/// the chosen one, [`becomes_the_chosen_one`]); it was here before (only that
/// is called missing); another model is here to choose; or no model ever was.
/// `chosen` is false for the default model of a user who chose none.
fn absent_model(
    folders: &ModelFolders,
    downloads: &DownloadRegistry,
    catalog_model: CatalogModel,
    record: Option<&ModelRecord>,
    chosen: bool,
) -> CommandError {
    const WHERE: &str = "on the Models & language page";
    let name = catalog_model.name;
    let downloading = |name: &str| {
        CommandError::new(
            "speech_model_downloading",
            format!("{name} is still downloading. You can dictate as soon as it's done."),
        )
    };
    if downloads.is_downloading(catalog_model.id) {
        return downloading(name);
    }
    let another_is_here = models::catalog()
        .iter()
        .any(|model| resolve_model_file(folders, *model).is_some());
    let on_its_way = models::catalog()
        .iter()
        .find(|model| downloads.is_downloading(model.id));
    if let Some(model) = on_its_way.filter(|_| !another_is_here) {
        return downloading(model.name);
    }
    if record.is_some_and(|record| record.downloaded_at.is_some()) {
        return CommandError::new(
            "whisper_model_missing",
            format!("{name} is missing. Download it again, or choose another model, {WHERE}."),
        );
    }
    if another_is_here {
        return CommandError::new(
            "speech_model_needed",
            if chosen {
                format!(
                    "{name} is not downloaded. Choose a model you have, or download it, {WHERE}."
                )
            } else {
                format!("No speech model is chosen. Choose the one to use {WHERE}.")
            },
        );
    }
    CommandError::new(
        "speech_model_needed",
        format!("Scribe needs a speech model first. Download one {WHERE}."),
    )
}

/// Why a dictation started now could not be transcribed for want of its
/// speech model, or `None` when it can or when Scribe cannot tell. Asked
/// before anything is recorded: only a file that is surely not there refuses
/// (a folder that cannot be read does not), and a recording already made is
/// never held to it.
pub fn dictation_blocker(core: &Core) -> Option<CommandError> {
    speech_model_blocker(core.host().as_ref(), core.backend())
}

/// [`dictation_blocker`] for who has no [`Core`].
pub(crate) fn speech_model_blocker(host: &dyn Host, state: &BackendState) -> Option<CommandError> {
    dictation_blocker_in(&ModelFolders::of(host), state)
}

fn dictation_blocker_in(folders: &ModelFolders, state: &BackendState) -> Option<CommandError> {
    let (chosen, record) = {
        let db = state.db().ok()?;
        let chosen = db.get_settings().ok()?.selected_model_id;
        let id = chosen.as_deref().unwrap_or(DEFAULT_MODEL_ID);
        (chosen.clone(), db.get_model_record(id).ok()?)
    };
    let model = models::catalog_model(chosen.as_deref().unwrap_or(DEFAULT_MODEL_ID))?;
    surely_absent(folders, model).then(|| {
        absent_model(
            folders,
            state.model_downloads(),
            model,
            record.as_ref(),
            chosen.is_some(),
        )
    })
}

/// Whether `catalog_model`'s file is certainly nowhere: a folder that cannot
/// be read leaves it open.
fn surely_absent(folders: &ModelFolders, catalog_model: CatalogModel) -> bool {
    model_file_candidates(folders, catalog_model)
        .iter()
        .all(|(path, _)| match fs::metadata(path) {
            Ok(metadata) => !metadata.is_file(),
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        })
}

/// Whether `finished`, whose download is about to be put in place, becomes
/// the chosen model: only when no model at all is on this PC, so there is no
/// choice that works to change, and the chosen one is not on its way itself.
/// Called with the settings write lock held, before the file gets its name,
/// so of two downloads that end together one is chosen.
fn becomes_the_chosen_one(
    folders: &ModelFolders,
    downloads: &DownloadRegistry,
    settings: &AppSettings,
    finished: CatalogModel,
) -> bool {
    let chosen = settings
        .selected_model_id
        .as_deref()
        .unwrap_or(DEFAULT_MODEL_ID);
    chosen != finished.id
        && models::catalog_model(chosen).is_some()
        && !downloads.is_downloading(chosen)
        && models::catalog()
            .iter()
            .all(|model| surely_absent(folders, *model))
}

/// The model a dictation uses: the one it started with, else the selected one.
/// In the models folder of `host`.
pub fn session_model_path(
    host: &dyn Host,
    db: &Database,
    session_id: &str,
) -> Result<(String, PathBuf), CommandError> {
    session_model_path_in(&ModelFolders::of(host), db, session_id)
}

fn session_model_path_in(
    folders: &ModelFolders,
    db: &Database,
    session_id: &str,
) -> Result<(String, PathBuf), CommandError> {
    let selected = db.get_settings()?.selected_model_id;
    match crate::session_model::global().model_for(session_id, selected.as_deref()) {
        Some(model_id) if Some(model_id.as_str()) != selected.as_deref() => {
            model_path_in(folders, db, &model_id, true)
                .or_else(|_| selected_model_path_in(folders, db))
        }
        _ => selected_model_path_in(folders, db),
    }
}

/// How long the server may send nothing before a download fails: a
/// connection that died says so instead of "downloading" for an hour. (The
/// limit is on each wait, so a slow download that keeps moving never meets
/// it.)
const DOWNLOAD_STALL_LIMIT: Duration = Duration::from_secs(60);

/// How often a download that waits for the server looks for a Cancel.
const CANCEL_CHECK: Duration = Duration::from_millis(50);

/// The body of [`download_model_announced_in`]: whatever fails, no `.part`
/// file is left and the model's record says how the download ended.
#[allow(clippy::too_many_arguments)]
fn download_catalog_model(
    folders: &ModelFolders,
    host: &dyn Host,
    state: &BackendState,
    cancel_flag: Arc<AtomicBool>,
    catalog_model: CatalogModel,
    url: &str,
    stall: Duration,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let final_path = folders.model_path(catalog_model);
    let part_path = folders.partial_path(catalog_model);
    let mut record = ModelRecord {
        id: catalog_model.id.to_string(),
        name: catalog_model.name.to_string(),
        filename: catalog_model.filename.to_string(),
        local_path: Some(final_path.to_string_lossy().to_string()),
        size_bytes: None,
        status: ModelStatus::Downloading,
        checksum: Some(catalog_model.expected_sha256.to_owned()),
        selected: state.db()?.get_settings()?.selected_model_id.as_deref()
            == Some(catalog_model.id),
        downloaded_at: None,
    };
    state.db()?.upsert_model_record(&record)?;

    let installed = fs::create_dir_all(&folders.app_data)
        .map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not create model directory. {}", error),
            )
        })
        .and_then(|()| {
            stream_download(host, catalog_model, url, &part_path, &cancel_flag, stall).map_err(
                // Cancelled while the server was silent or gone: the user
                // stopped it, whatever the connection said afterwards.
                |error| match cancel_flag.load(Ordering::SeqCst) {
                    true => download_cancelled(catalog_model),
                    false => error,
                },
            )
        })
        .and_then(|bytes| {
            record.size_bytes = Some(bytes);
            install_download(folders, host, state, catalog_model, &mut record, after)
        });
    match installed {
        Ok(settings) => {
            let registry = DownloadRegistry::default();
            model_info_for_catalog(folders, catalog_model, Some(&record), &settings, &registry)
        }
        Err(error) => {
            let _ = fs::remove_file(&part_path);
            record.status = status_after(&error);
            record.local_path = None;
            record.size_bytes = None;
            record.downloaded_at = None;
            state.db()?.upsert_model_record(&record)?;
            Err(error)
        }
    }
}

/// Gives a finished download its name, and makes it the chosen model when
/// [`becomes_the_chosen_one`] says so. Holds the settings write lock
/// throughout, as a selection does. Returns the settings after it.
fn install_download(
    folders: &ModelFolders,
    host: &dyn Host,
    state: &BackendState,
    catalog_model: CatalogModel,
    record: &mut ModelRecord,
    after: impl FnOnce(&AppSettings),
) -> Result<AppSettings, CommandError> {
    let _writes = crate::settings_store::lock(state.settings_writes());
    let mut settings = state.db()?.get_settings()?;
    let choose = becomes_the_chosen_one(folders, state.model_downloads(), &settings, catalog_model);
    fs::rename(
        folders.partial_path(catalog_model),
        folders.model_path(catalog_model),
    )
    .map_err(|error| {
        CommandError::new(
            "model_download_failed",
            format!("Could not finalize {}. {}", catalog_model.name, error),
        )
    })?;
    if choose {
        settings.selected_model_id = Some(catalog_model.id.to_string());
    }
    record.selected = settings.selected_model_id.as_deref() == Some(catalog_model.id);
    record.status = if record.selected {
        ModelStatus::Selected
    } else {
        ModelStatus::Downloaded
    };
    record.downloaded_at = Some(Utc::now());
    {
        let db = state.db()?;
        db.upsert_model_record(record)?;
        if choose {
            db.save_settings(&settings)?;
            db.mark_model_selected(catalog_model.id)?;
        }
    }
    if choose {
        crate::settings_store::emit_changed(host, &settings);
        after(&settings);
    }
    Ok(settings)
}

fn download_cancelled(catalog_model: CatalogModel) -> CommandError {
    CommandError::new(
        "model_download_cancelled",
        format!("Download for {} was cancelled.", catalog_model.name),
    )
}

/// What `work`, a wait for the server, answers. It is dropped, and its
/// connection closed, as soon as `cancel_flag` is set or once it took `stall`.
async fn unless_cancelled<T>(
    work: impl Future<Output = reqwest::Result<T>>,
    cancel_flag: &AtomicBool,
    stall: Duration,
) -> Result<T, String> {
    let mut work = std::pin::pin!(work);
    let began = Instant::now();
    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("It was cancelled.".to_string());
        }
        if let Ok(answer) = tokio::time::timeout(CANCEL_CHECK, work.as_mut()).await {
            return answer.map_err(|error| error.to_string());
        }
        if began.elapsed() >= stall {
            let seconds = stall.as_secs();
            return Err(format!("The server sent nothing for {seconds} seconds."));
        }
    }
}

/// [`stream`], run to its end on this thread.
fn stream_download(
    host: &dyn Host,
    catalog_model: CatalogModel,
    url: &str,
    part_path: &Path,
    cancel_flag: &AtomicBool,
    stall: Duration,
) -> Result<u64, CommandError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not initialize model downloader. {}", error),
            )
        })?;
    let result = runtime.block_on(stream(
        host,
        catalog_model,
        url,
        part_path,
        cancel_flag,
        stall,
    ));
    // Dropping it would wait for a look-up of the server's name, which
    // nothing can interrupt; it ends by itself and does nothing more.
    runtime.shutdown_background();
    result
}

/// Downloads `url` into `part_path` and checks it is the reviewed file, byte
/// for byte. Returns its size.
async fn stream(
    host: &dyn Host,
    catalog_model: CatalogModel,
    url: &str,
    part_path: &Path,
    cancel_flag: &AtomicBool,
    stall: Duration,
) -> Result<u64, CommandError> {
    let client = reqwest::Client::builder()
        .user_agent("Scribe/0.1")
        .build()
        .map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not initialize model downloader. {}", error),
            )
        })?;
    let mut response = unless_cancelled(client.get(url).send(), cancel_flag, stall)
        .await
        .map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not download {}. {}", catalog_model.name, error),
            )
        })?
        .error_for_status()
        .map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not download {}. {}", catalog_model.name, error),
            )
        })?;

    let total_bytes = response.content_length();
    if let Some(total_bytes) = total_bytes {
        if total_bytes != catalog_model.expected_size_bytes {
            return Err(CommandError::new(
                "model_download_failed",
                format!(
                    "Download size for {} did not match the reviewed model. Expected {} bytes, got {} bytes.",
                    catalog_model.name, catalog_model.expected_size_bytes, total_bytes
                ),
            ));
        }
    }
    let mut file = fs::File::create(part_path).map_err(|error| {
        CommandError::new(
            "model_download_failed",
            format!("Could not create partial model file. {}", error),
        )
    })?;
    let mut hasher = Sha256::new();
    let mut bytes_downloaded = 0_u64;

    emit_progress(
        host,
        catalog_model.id,
        bytes_downloaded,
        total_bytes,
        ModelStatus::Downloading,
    );

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(download_cancelled(catalog_model));
        }

        let next = unless_cancelled(response.chunk(), cancel_flag, stall).await;
        let next = next.map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!(
                    "Could not read download stream for {}. {}",
                    catalog_model.name, error
                ),
            )
        })?;
        let Some(bytes) = next else {
            break;
        };

        file.write_all(&bytes).map_err(|error| {
            CommandError::new(
                "model_download_failed",
                format!("Could not write partial model file. {}", error),
            )
        })?;
        hasher.update(&bytes);
        bytes_downloaded += bytes.len() as u64;
        if bytes_downloaded > catalog_model.expected_size_bytes {
            return Err(CommandError::new(
                "model_download_failed",
                format!(
                    "Download for {} exceeded the reviewed size of {} bytes.",
                    catalog_model.name, catalog_model.expected_size_bytes
                ),
            ));
        }
        emit_progress(
            host,
            catalog_model.id,
            bytes_downloaded,
            total_bytes,
            ModelStatus::Downloading,
        );
    }

    file.flush().map_err(|error| {
        CommandError::new(
            "model_download_failed",
            format!("Could not flush partial model file. {}", error),
        )
    })?;

    if let Some(total_bytes) = total_bytes {
        if bytes_downloaded != total_bytes {
            return Err(CommandError::new(
                "model_download_failed",
                format!(
                    "Downloaded size for {} did not match the server response. Expected {} bytes, got {} bytes.",
                    catalog_model.name, total_bytes, bytes_downloaded
                ),
            ));
        }
    }

    if bytes_downloaded != catalog_model.expected_size_bytes {
        return Err(CommandError::new(
            "model_download_failed",
            format!(
                "Downloaded size for {} did not match the reviewed model. Expected {} bytes, got {} bytes.",
                catalog_model.name, catalog_model.expected_size_bytes, bytes_downloaded
            ),
        ));
    }

    let actual_sha256 = format!("{:x}", hasher.finalize());
    if actual_sha256 != catalog_model.expected_sha256 {
        return Err(CommandError::new(
            "model_checksum_mismatch",
            format!(
                "Downloaded {} did not match the expected checksum. Retry the download.",
                catalog_model.name
            ),
        ));
    }

    Ok(bytes_downloaded)
}

fn verify_model_file_checksum(
    catalog_model: CatalogModel,
    path: &Path,
) -> Result<(), CommandError> {
    let mut file = fs::File::open(path).map_err(|error| {
        CommandError::new(
            "whisper_model_missing",
            format!("Could not read {}. {}", path.display(), error),
        )
    })?;
    let metadata = file.metadata().map_err(|error| {
        CommandError::new(
            "model_checksum_mismatch",
            format!("Could not inspect {}. {}", catalog_model.name, error),
        )
    })?;
    if metadata.len() != catalog_model.expected_size_bytes {
        return Err(CommandError::new(
            "model_checksum_mismatch",
            format!(
                "{} did not match the expected size. Re-download the model.",
                catalog_model.name
            ),
        ));
    }

    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 1024 * 128];

    loop {
        let bytes_read = file.read(&mut buffer).map_err(|error| {
            CommandError::new(
                "model_checksum_mismatch",
                format!("Could not verify {}. {}", catalog_model.name, error),
            )
        })?;

        if bytes_read == 0 {
            break;
        }

        hasher.update(&buffer[..bytes_read]);
    }

    let actual_sha256 = format!("{:x}", hasher.finalize());
    if actual_sha256 != catalog_model.expected_sha256 {
        return Err(CommandError::new(
            "model_checksum_mismatch",
            format!(
                "{} did not match the expected checksum. Re-download the model.",
                catalog_model.name
            ),
        ));
    }

    Ok(())
}

/// Sends `model://download-progress`.
fn emit_progress(
    host: &dyn Host,
    model_id: &str,
    bytes_downloaded: u64,
    total_bytes: Option<u64>,
    status: ModelStatus,
) {
    host.emit(CoreEvent::ModelDownloadProgress(download_progress(
        model_id,
        bytes_downloaded,
        total_bytes,
        status,
    )));
}

fn download_progress(
    model_id: &str,
    bytes_downloaded: u64,
    total_bytes: Option<u64>,
    status: ModelStatus,
) -> ModelDownloadProgress {
    let percent = total_bytes
        .filter(|total| *total > 0)
        .map(|total| (bytes_downloaded as f64 / total as f64 * 100.0).min(100.0));
    ModelDownloadProgress {
        model_id: model_id.to_string(),
        bytes_downloaded,
        total_bytes,
        percent,
        status,
    }
}

fn model_info_for_catalog(
    folders: &ModelFolders,
    catalog_model: CatalogModel,
    record: Option<&ModelRecord>,
    settings: &AppSettings,
    downloads: &DownloadRegistry,
) -> Result<ModelInfo, CommandError> {
    let resolved = resolve_model_file(folders, catalog_model);
    let selected = settings.selected_model_id.as_deref() == Some(catalog_model.id);
    let status = if downloads.is_downloading(catalog_model.id) {
        ModelStatus::Downloading
    } else if resolved.is_some() && selected {
        ModelStatus::Selected
    } else if resolved.is_some() {
        ModelStatus::Downloaded
    } else {
        record
            .map(|record| record.status)
            .filter(|status| *status == ModelStatus::Failed)
            .unwrap_or(ModelStatus::NotDownloaded)
    };

    let local_path = resolved
        .as_ref()
        .map(|resolved| resolved.path.to_string_lossy().to_string());
    let source = resolved.as_ref().map(|resolved| resolved.source);
    let size_bytes = resolved
        .as_ref()
        .map(|resolved| resolved.size_bytes)
        .or_else(|| record.and_then(|record| record.size_bytes));

    Ok(ModelInfo {
        id: catalog_model.id.to_string(),
        name: catalog_model.name.to_string(),
        filename: catalog_model.filename.to_string(),
        download_url: catalog_model.download_url(),
        disk_size_label: catalog_model.disk_size_label.to_string(),
        local_path,
        source,
        size_bytes,
        status,
        checksum: catalog_model.checksum(),
        selected,
        downloaded_at: record.and_then(|record| record.downloaded_at),
        multilingual: catalog_model.multilingual,
        engine: catalog_model.engine,
        credit: catalog_model.credit,
    })
}

/// Opens the models folder of `host` in the system's file manager, creating it
/// first when it is missing.
pub fn open_models_folder(host: &dyn Host) -> Result<(), CommandError> {
    crate::data_hygiene::open_folder(host, models_dir(host))
}

/// The `delete_model` command: deletes the model, and when that cleared the
/// selection announces the new settings (`scribe:settings-changed`, then the
/// tray menu) and then runs `after` (the speech engine follows the settings).
/// Holds the settings write lock from the read to the announcement, so
/// announcements go out in the order the writes happened. Nothing is sent
/// when the settings did not change.
pub fn delete_model_announced(
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    delete_model_announced_in(&ModelFolders::of(host), host, state, model_id, after)
}

fn delete_model_announced_in(
    folders: &ModelFolders,
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let _writes = crate::settings_store::lock(state.settings_writes());
    let (info, settings) = {
        let db = state.db()?;
        let before = db.get_settings()?;
        let info = delete_model_in(folders, &db, model_id)?;
        let now = db.get_settings()?;
        (info, (now != before).then_some(now))
    };
    // Deleting the selected model clears the selection.
    if let Some(settings) = settings {
        crate::settings_store::emit_changed(host, &settings);
        after(&settings);
    }
    Ok(info)
}

/// The `select_model` command: selects the model, announces the new settings
/// (`scribe:settings-changed`, then the tray menu) and runs `after` (the
/// speech engine unloads the old model before the new one loads). Holds the
/// settings write lock from the write to the announcement. Sends nothing when
/// the selection fails.
pub fn select_model_announced(
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    select_model_announced_in(&ModelFolders::of(host), host, state, model_id, after)
}

fn select_model_announced_in(
    folders: &ModelFolders,
    host: &dyn Host,
    state: &BackendState,
    model_id: &str,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    announce_selection_in(
        host,
        state,
        || select_model_in(folders, state, model_id),
        after,
    )
}

/// Runs `select` under the settings write lock, then announces the stored
/// settings and runs `after`. Nothing is announced when `select` fails.
fn announce_selection_in(
    host: &dyn Host,
    state: &BackendState,
    select: impl FnOnce() -> Result<ModelInfo, CommandError>,
    after: impl FnOnce(&AppSettings),
) -> Result<ModelInfo, CommandError> {
    let _writes = crate::settings_store::lock(state.settings_writes());
    let info = select()?;
    let settings = state.db()?.get_settings()?;
    crate::settings_store::emit_changed(host, &settings);
    after(&settings);
    Ok(info)
}

/// The folder Scribe downloads models into: `models` in the app data folder
/// of `host` (Tauri's `app_data_dir()`, not the user-chosen data folder).
pub fn models_dir(host: &dyn Host) -> PathBuf {
    models_dir_in(host.paths())
}

fn models_dir_in(paths: &Paths) -> PathBuf {
    paths.data_dir().join("models")
}

/// Where model files are looked for: Scribe's own models folder first, then
/// the folders named by `SCRIBE_MODEL_DIR` and `LOCALDICTATE_MODEL_DIR`. The
/// engine reads those variables each time it takes the folders; tests name
/// their own folders so a developer's variables never leak in.
struct ModelFolders {
    /// `<app data>/models`, where downloads go.
    app_data: PathBuf,
    /// Read-only folders searched after it.
    external: Vec<PathBuf>,
}

impl ModelFolders {
    fn of(host: &dyn Host) -> Self {
        Self {
            app_data: models_dir_in(host.paths()),
            external: external_model_dirs(),
        }
    }

    fn model_path(&self, catalog_model: CatalogModel) -> PathBuf {
        self.app_data.join(catalog_model.filename)
    }

    fn partial_path(&self, catalog_model: CatalogModel) -> PathBuf {
        self.app_data
            .join(format!("{}.part", catalog_model.filename))
    }
}

fn resolve_model_file(
    folders: &ModelFolders,
    catalog_model: CatalogModel,
) -> Option<ResolvedModelFile> {
    for (path, source) in model_file_candidates(folders, catalog_model) {
        let metadata = fs::metadata(&path)
            .ok()
            .filter(|metadata| metadata.is_file());

        if let Some(metadata) = metadata {
            return Some(ResolvedModelFile {
                path,
                source,
                size_bytes: metadata.len(),
            });
        }
    }

    None
}

/// Path of the smallest downloaded model, for cheap operations that only need
/// *a* model loaded rather than the user's selected one — e.g. the GPU device
/// probe, where device enumeration is model-independent so loading a multi-GB
/// model would be pure waste. Returns `None` when nothing is downloaded.
pub fn smallest_downloaded_model_path(host: &dyn Host) -> Option<PathBuf> {
    smallest_downloaded_model_path_in(&ModelFolders::of(host))
}

fn smallest_downloaded_model_path_in(folders: &ModelFolders) -> Option<PathBuf> {
    crate::models::catalog()
        .iter()
        // The probe runs whisper-cli, which only loads Whisper models.
        .filter(|model| model.engine == models::EngineKind::Whisper)
        .filter_map(|model| {
            resolve_model_file(folders, *model).map(|resolved| (resolved.size_bytes, resolved.path))
        })
        .min_by_key(|(size, _)| *size)
        .map(|(_, path)| path)
}

fn model_file_candidates(
    folders: &ModelFolders,
    catalog_model: CatalogModel,
) -> Vec<(PathBuf, ModelSource)> {
    let mut candidates = vec![(folders.model_path(catalog_model), ModelSource::AppData)];

    candidates.extend(
        folders
            .external
            .iter()
            .map(|dir| (dir.join(catalog_model.filename), ModelSource::ExternalCache)),
    );

    candidates
}

fn external_model_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    // Prefer the new SCRIBE_MODEL_DIR override; fall back to the legacy
    // LOCALDICTATE_MODEL_DIR for back-compat. Both are honored if set.
    if let Some(path) = std::env::var_os("SCRIBE_MODEL_DIR") {
        dirs.push(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("LOCALDICTATE_MODEL_DIR") {
        dirs.push(PathBuf::from(path));
    }

    dirs
}

fn catalog_model(model_id: &str) -> Result<CatalogModel, CommandError> {
    models::catalog_model(model_id).ok_or_else(|| {
        CommandError::new(
            "unknown_model",
            format!(
                "Unknown speech model '{}'. Choose a model from the catalog.",
                model_id
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Flavor, HostCall, RecordingHost};

    /// A host whose folders live in a fresh temporary folder.
    fn temp_host(name: &str) -> (RecordingHost, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "scribe-model-manager-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let host = RecordingHost::new(
            Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );
        (host, root)
    }

    fn place(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"not really a model").unwrap();
    }

    /// The folders the engine takes for `host`, without the folders a
    /// developer's `SCRIBE_MODEL_DIR` or `LOCALDICTATE_MODEL_DIR` would add.
    fn hosts_folders_only(host: &RecordingHost) -> ModelFolders {
        ModelFolders {
            external: Vec::new(),
            ..ModelFolders::of(host)
        }
    }

    #[test]
    fn models_live_in_the_hosts_data_folder() {
        let (host, root) = temp_host("folder");
        let models = root.join("data").join("models");
        assert_eq!(models_dir(&host), models);
        assert_eq!(ModelFolders::of(&host).app_data, models);
    }

    #[test]
    fn a_model_in_the_hosts_folder_is_listed_selected_and_found() {
        let (host, root) = temp_host("list");
        let folders = hosts_folders_only(&host);
        let db = Database::in_memory().unwrap();
        let tiny = models::catalog_model("tiny.en").unwrap();
        let file = root.join("data").join("models").join(tiny.filename);
        place(&file);

        let listed = list_models_in(&folders, &db, &DownloadRegistry::default()).unwrap();
        assert_eq!(listed.len(), models::catalog().len());
        let info = listed.iter().find(|info| info.id == "tiny.en").unwrap();
        assert_eq!(info.status, ModelStatus::Downloaded);
        assert_eq!(info.source, Some(ModelSource::AppData));
        assert_eq!(
            info.local_path.as_deref(),
            Some(file.to_string_lossy().as_ref())
        );

        let mut settings = db.get_settings().unwrap();
        settings.selected_model_id = Some("tiny.en".into());
        db.save_settings(&settings).unwrap();
        let listed = list_models_in(&folders, &db, &DownloadRegistry::default()).unwrap();
        let info = listed.iter().find(|info| info.id == "tiny.en").unwrap();
        assert_eq!(info.status, ModelStatus::Selected);
        assert_eq!(
            selected_model_path_in(&folders, &db).unwrap(),
            ("tiny.en".to_string(), file.clone())
        );
        assert_eq!(
            model_path_in(&folders, &db, "tiny.en", true).unwrap().1,
            file.clone()
        );
        // With no dictation pinning a model, a session uses the selected one.
        assert_eq!(
            session_model_path_in(&folders, &db, "no-such-session")
                .unwrap()
                .1,
            file
        );
        assert_eq!(
            model_path_in(&folders, &db, "base.en", true)
                .unwrap_err()
                .code,
            "speech_model_needed"
        );

        fs::remove_dir_all(&root).unwrap();
    }

    /// What a press of the hotkey is told, before anything is recorded, for
    /// each way the speech model can be absent. A model that was never here
    /// is not called missing.
    #[test]
    fn a_dictation_without_its_model_is_refused_with_what_to_do() {
        let (host, root) = temp_host("blocker");
        let state = backend_in(&root);
        let folders = hosts_folders_only(&host);
        let file = |id: &str| folders.model_path(models::catalog_model(id).unwrap());
        let blocked =
            || dictation_blocker_in(&folders, &state).map(|error| (error.code, error.message));
        let answer = |code: &str, message: &str| Some((code.to_string(), message.to_string()));
        let choose = |id: Option<&str>| {
            let db = state.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.selected_model_id = id.map(str::to_string);
            db.save_settings(&settings).unwrap();
        };

        // A new install: no model, the default one chosen by the settings.
        let first = answer(
            "speech_model_needed",
            "Scribe needs a speech model first. Download one on the Models & language page.",
        );
        assert_eq!(blocked(), first);
        choose(None);
        assert_eq!(blocked(), first);
        let at_stop = selected_model_path_in(&folders, &state.db().unwrap()).unwrap_err();
        assert_eq!(Some((at_stop.code, at_stop.message)), first);

        // Its first model is downloading.
        let _flag = state.model_downloads().start("tiny.en").unwrap();
        assert_eq!(
            blocked(),
            answer(
                "speech_model_downloading",
                "Tiny English is still downloading. You can dictate as soon as it's done."
            )
        );
        state.model_downloads().finish("tiny.en");

        // Another model is here than the one chosen.
        place(&file("tiny.en"));
        assert_eq!(
            blocked(),
            answer(
                "speech_model_needed",
                "No speech model is chosen. Choose the one to use on the Models & language page."
            )
        );
        choose(Some("base.en"));
        assert_eq!(
            blocked(),
            answer(
                "speech_model_needed",
                "Base English is not downloaded. Choose a model you have, or download it, on the Models & language page."
            )
        );
        let _flag = state.model_downloads().start("base.en").unwrap();
        assert_eq!(blocked().unwrap().0, "speech_model_downloading");
        state.model_downloads().finish("base.en");

        // The chosen one is here: nothing is refused.
        choose(Some("tiny.en"));
        assert_eq!(blocked(), None);

        // It was here and its file went: only now is it missing.
        state
            .db()
            .unwrap()
            .upsert_model_record(&ModelRecord {
                id: "tiny.en".into(),
                name: "Tiny English".into(),
                filename: "ggml-tiny.en.bin".into(),
                local_path: None,
                size_bytes: None,
                status: ModelStatus::Selected,
                checksum: None,
                selected: true,
                downloaded_at: Some(Utc::now()),
            })
            .unwrap();
        fs::remove_file(file("tiny.en")).unwrap();
        assert_eq!(
            blocked(),
            answer(
                "whisper_model_missing",
                "Tiny English is missing. Download it again, or choose another model, on the Models & language page."
            )
        );
        // The only model on its way becomes the chosen one.
        let _flag = state.model_downloads().start("base.en").unwrap();
        assert_eq!(
            blocked(),
            answer(
                "speech_model_downloading",
                "Base English is still downloading. You can dictate as soon as it's done."
            )
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// Scribe records when it cannot tell whether the model is there: a
    /// models folder it may not read (here, a file in its place).
    #[cfg(unix)]
    #[test]
    fn a_models_folder_that_cannot_be_read_refuses_nothing() {
        let (host, root) = temp_host("blocker-unreadable");
        let state = backend_in(&root);
        let folders = hosts_folders_only(&host);
        let models = &folders.app_data;
        fs::create_dir_all(models.parent().unwrap()).unwrap();
        fs::write(models, b"not a folder").unwrap();
        assert!(dictation_blocker_in(&folders, &state).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_external_model_folder_is_searched_after_the_hosts() {
        let (host, root) = temp_host("external");
        let db = Database::in_memory().unwrap();
        let external = root.join("external");
        let folders = ModelFolders {
            external: vec![external.clone()],
            ..ModelFolders::of(&host)
        };
        let tiny = models::catalog_model("tiny.en").unwrap();
        let outside = external.join(tiny.filename);
        place(&outside);
        assert_eq!(
            model_path_in(&folders, &db, "tiny.en", true).unwrap().1,
            outside
        );
        let info = model_info_for_catalog(
            &folders,
            tiny,
            None,
            &AppSettings::default(),
            &DownloadRegistry::default(),
        )
        .unwrap();
        assert_eq!(info.source, Some(ModelSource::ExternalCache));

        // A copy in the app's own folder wins.
        let inside = root.join("data").join("models").join(tiny.filename);
        place(&inside);
        assert_eq!(
            model_path_in(&folders, &db, "tiny.en", true).unwrap().1,
            inside
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_the_selected_model_removes_its_files_and_the_selection() {
        let (host, root) = temp_host("delete");
        let folders = hosts_folders_only(&host);
        let db = Database::in_memory().unwrap();
        let tiny = models::catalog_model("tiny.en").unwrap();
        let models = root.join("data").join("models");
        let file = models.join(tiny.filename);
        let part = models.join(format!("{}.part", tiny.filename));
        place(&file);
        place(&part);
        let mut settings = db.get_settings().unwrap();
        settings.selected_model_id = Some("tiny.en".into());
        db.save_settings(&settings).unwrap();

        let info = delete_model_in(&folders, &db, "tiny.en").unwrap();
        assert_eq!(info.status, ModelStatus::NotDownloaded);
        assert!(!file.exists());
        assert!(!part.exists());
        assert_eq!(db.get_settings().unwrap().selected_model_id, None);
        assert_eq!(
            delete_model_in(&folders, &db, "no-such-model")
                .unwrap_err()
                .code,
            "unknown_model"
        );
        assert!(host.events().is_empty());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn download_progress_goes_to_the_host_as_today() {
        let (host, _root) = temp_host("progress");
        emit_progress(&host, "tiny.en", 50, Some(200), ModelStatus::Downloading);
        emit_progress(&host, "tiny.en", 10, None, ModelStatus::Downloaded);

        let events = host.events();
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .all(|event| event.name() == "model://download-progress"));
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap(),
            serde_json::json!({
                "modelId": "tiny.en",
                "bytesDownloaded": 50,
                "totalBytes": 200,
                "percent": 25.0,
                "status": "downloading",
            })
        );
        assert_eq!(
            serde_json::to_value(&events[1]).unwrap()["percent"],
            serde_json::Value::Null
        );
    }

    fn backend_in(root: &Path) -> BackendState {
        BackendState::new(
            Database::in_memory().unwrap(),
            root.join("cache").join("recordings"),
            crate::data_hygiene::DataDirs {
                data_dir: root.join("data"),
                cache_dir: root.join("cache"),
            },
        )
    }

    fn downloading_record(model_id: &str) -> ModelRecord {
        let model = models::catalog_model(model_id).unwrap();
        ModelRecord {
            id: model.id.to_string(),
            name: model.name.to_string(),
            filename: model.filename.to_string(),
            local_path: None,
            size_bytes: None,
            status: ModelStatus::Downloading,
            checksum: None,
            selected: false,
            downloaded_at: None,
        }
    }

    #[test]
    fn quitting_stops_every_running_download_and_waits_for_it() {
        let registry = Arc::new(DownloadRegistry::default());
        let flag = registry.start("tiny.en").unwrap();
        // The download: stops at its next check of the flag, then ends.
        let running = registry.clone();
        let download = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            running.finish("tiny.en");
        });
        assert_eq!(registry.cancel_all(std::time::Duration::from_secs(10)), 0);
        download.join().unwrap();
        assert!(!registry.is_downloading("tiny.en"));
    }

    #[test]
    fn quitting_does_not_wait_forever_for_a_stuck_download() {
        let registry = DownloadRegistry::default();
        let flag = registry.start("tiny.en").unwrap();
        assert_eq!(registry.cancel_all(std::time::Duration::from_millis(50)), 1);
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn no_download_starts_once_quitting_has_begun() {
        let registry = DownloadRegistry::default();
        assert!(!registry.is_closing());
        assert_eq!(registry.cancel_all(std::time::Duration::ZERO), 0);
        assert!(registry.is_closing());
        let refused = registry.start("tiny.en").unwrap_err();
        assert_eq!(refused.code, "model_download_closing");
        assert!(!registry.is_downloading("tiny.en"));
    }

    #[test]
    fn quitting_asks_a_running_download_again_at_each_check() {
        let registry = Arc::new(DownloadRegistry::default());
        let flag = registry.start("tiny.en").unwrap();
        // A download that misses the first request (its flag put back),
        // and stops only when it is asked again.
        let running = registry.clone();
        let download = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            flag.store(false, Ordering::SeqCst);
            while !flag.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            running.finish("tiny.en");
        });
        assert_eq!(registry.cancel_all(std::time::Duration::from_secs(10)), 0);
        download.join().unwrap();
    }

    #[test]
    fn a_cancel_stops_the_running_download_without_the_database() {
        let (_host, root) = temp_host("cancel-running");
        let state = backend_in(&root);
        let flag = state.model_downloads().start("tiny.en").unwrap();
        state
            .db()
            .unwrap()
            .upsert_model_record(&downloading_record("tiny.en"))
            .unwrap();

        // The database is held (a download's write): the cancel still lands.
        let held = state.db().unwrap();
        cancel_download(&state, "tiny.en").unwrap();
        drop(held);

        assert!(flag.load(Ordering::SeqCst));
        // The download itself writes the record when it stops.
        assert_eq!(
            state
                .db()
                .unwrap()
                .get_model_record("tiny.en")
                .unwrap()
                .unwrap()
                .status,
            ModelStatus::Downloading
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cancel_with_no_download_running_clears_a_stale_record() {
        let (_host, root) = temp_host("cancel-stale");
        let state = backend_in(&root);
        state
            .db()
            .unwrap()
            .upsert_model_record(&downloading_record("tiny.en"))
            .unwrap();

        cancel_download(&state, "tiny.en").unwrap();

        assert_eq!(
            state
                .db()
                .unwrap()
                .get_model_record("tiny.en")
                .unwrap()
                .unwrap()
                .status,
            ModelStatus::NotDownloaded
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn opening_the_models_folder_creates_it_and_opens_it_through_the_host() {
        use crate::host::HostCall;
        let (host, root) = temp_host("open");
        let models = root.join("data").join("models");
        assert!(!models.exists());

        open_models_folder(&host).unwrap();

        assert!(models.is_dir());
        assert_eq!(host.calls(), vec![HostCall::OpenPath(models)]);
        assert!(host.events().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_open_of_the_models_folder_keeps_its_error_code() {
        use crate::host::Failing;
        let (host, root) = temp_host("open-fails");
        host.fail(Failing::OpenPath);

        let error = open_models_folder(&host).unwrap_err();

        assert_eq!(error.code, "open_folder_failed");
        assert!(error.message.contains(&Failing::OpenPath.message()));
        assert!(host.events().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_the_selected_model_announces_the_cleared_selection_once() {
        let (host, root) = temp_host("delete-selected");
        let folders = hosts_folders_only(&host);
        let state = backend_in(&root);
        let tiny = models::catalog_model("tiny.en").unwrap();
        place(&root.join("data").join("models").join(tiny.filename));
        {
            let db = state.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.selected_model_id = Some("tiny.en".to_string());
            db.save_settings(&settings).unwrap();
        }

        let mut followed = Vec::new();
        let info = delete_model_announced_in(&folders, &host, &state, "tiny.en", |settings| {
            // The announcement is already out when the engine follows.
            followed.push((host.events().len(), settings.selected_model_id.clone()));
        })
        .unwrap();

        assert_eq!(info.id, "tiny.en");
        assert_eq!(followed, vec![(1, None)]);
        let events = host.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name(), "scribe:settings-changed");
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap()["selectedModelId"],
            serde_json::Value::Null
        );
        // The tray menu is synced with the stored (cleared) settings, and
        // nothing else is asked of the host.
        assert_eq!(
            host.calls(),
            [HostCall::SyncSettings(
                state.db().unwrap().get_settings().unwrap()
            )]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_a_model_that_was_not_selected_sends_nothing() {
        let (host, root) = temp_host("delete-other");
        let folders = hosts_folders_only(&host);
        let state = backend_in(&root);
        let tiny = models::catalog_model("tiny.en").unwrap();
        place(&root.join("data").join("models").join(tiny.filename));

        let mut followed = 0;
        delete_model_announced_in(&folders, &host, &state, "tiny.en", |_| followed += 1).unwrap();

        assert_eq!(followed, 0);
        assert!(host.events().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_an_unknown_model_fails_and_sends_nothing() {
        let (host, root) = temp_host("delete-unknown");
        let folders = hosts_folders_only(&host);
        let state = backend_in(&root);

        let mut followed = 0;
        let error =
            delete_model_announced_in(&folders, &host, &state, "no-such-model", |_| followed += 1)
                .unwrap_err();

        assert_eq!(error.code, "unknown_model");
        assert_eq!(followed, 0);
        assert!(host.events().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn selecting_a_model_that_is_not_downloaded_fails_and_sends_nothing() {
        let (host, root) = temp_host("select-missing");
        let state = backend_in(&root);

        let folders = hosts_folders_only(&host);

        let mut followed = 0;
        let error =
            select_model_announced_in(&folders, &host, &state, "tiny.en", |_| followed += 1)
                .unwrap_err();

        assert_eq!(error.code, "speech_model_needed");
        assert_eq!(followed, 0);
        assert!(host.events().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    const TINY_CONTENT: &[u8] = b"a tiny speech model";

    /// A catalog entry for a file of [`TINY_CONTENT`].
    fn tiny_model() -> CatalogModel {
        CatalogModel {
            id: "tiny-test",
            name: "Tiny Test",
            filename: "tiny-test.bin",
            expected_sha256: "275ce07f88e3211b43af2873cf765f7a838cf90f476d130b9cecbc2b8c63015f",
            expected_size_bytes: TINY_CONTENT.len() as u64,
            ..models::catalog_model("tiny.en").unwrap()
        }
    }

    /// Answers one request on this PC with `body`, saying it is `length`
    /// bytes long, or not saying (the body then ends with the connection).
    fn serve_once(
        body: &[u8],
        length: Option<usize>,
    ) -> (String, std::thread::JoinHandle<std::io::Result<()>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/tiny-test.bin", listener.local_addr().unwrap());
        let length = length.map(|length| format!("Content-Length: {length}\r\n"));
        let mut answer = format!(
            "HTTP/1.1 200 OK\r\n{}Connection: close\r\n\r\n",
            length.unwrap_or_default()
        )
        .into_bytes();
        answer.extend_from_slice(body);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept()?;
            let mut request = Vec::new();
            let mut byte = [0_u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte)?;
                request.push(byte[0]);
            }
            // The download may hang up before it read everything.
            let _ = stream.write_all(&answer);
            Ok(())
        });
        (url, server)
    }

    /// Downloads [`tiny_model`] from a server that answers with `body`, and
    /// returns the outcome with the host and the folder the model goes to.
    fn download_tiny(
        name: &str,
        body: &[u8],
        length: Option<usize>,
    ) -> (Result<ModelInfo, CommandError>, BackendState, PathBuf) {
        let (host, root) = temp_host(name);
        let state = backend_in(&root);
        let (url, server) = serve_once(body, length);
        let result = download_from(&host, &state, &url, |_| ());
        server.join().unwrap().unwrap();
        // However it ended, the last event says so, with the model no longer
        // counted as downloading.
        let ended = match &result {
            Ok(info) => info.status,
            Err(_) => ModelStatus::Failed,
        };
        assert_eq!(last_progress(&host), Some(ended), "{name}");
        assert!(!state.model_downloads().is_downloading("tiny-test"));
        (result, state, root)
    }

    /// Downloads [`tiny_model`] from `url` in the folders of `host` only.
    fn download_from(
        host: &RecordingHost,
        state: &BackendState,
        url: &str,
        after: impl FnOnce(&AppSettings),
    ) -> Result<ModelInfo, CommandError> {
        let folders = hosts_folders_only(host);
        let stall = Duration::from_secs(30);
        download_model_announced_in(&folders, host, state, tiny_model(), url, stall, after)
    }

    /// The status the last `model://download-progress` told.
    fn last_progress(host: &RecordingHost) -> Option<ModelStatus> {
        host.events().iter().rev().find_map(|event| match event {
            CoreEvent::ModelDownloadProgress(progress) => Some(progress.status),
            _ => None,
        })
    }

    fn chosen(state: &BackendState) -> Option<String> {
        let settings = state.db().unwrap().get_settings().unwrap();
        settings.selected_model_id
    }

    /// A new user may download any model, not only the default one: the
    /// first to finish is the one a dictation uses, as the hotkey's "You can
    /// dictate as soon as it's done" says.
    #[test]
    fn the_first_model_downloaded_becomes_the_chosen_one() {
        for before in [Some(DEFAULT_MODEL_ID), None, Some("base.en")] {
            let (host, root) = temp_host("download-first");
            let state = backend_in(&root);
            {
                let db = state.db().unwrap();
                let mut settings = db.get_settings().unwrap();
                settings.selected_model_id = before.map(str::to_string);
                db.save_settings(&settings).unwrap();
            }
            let (url, server) = serve_once(TINY_CONTENT, None);
            let mut followed = Vec::new();
            let info = download_from(&host, &state, &url, |settings| {
                followed.push(settings.selected_model_id.clone())
            })
            .unwrap();
            server.join().unwrap().unwrap();

            assert_eq!(chosen(&state).as_deref(), Some("tiny-test"), "{before:?}");
            assert_eq!(info.status, ModelStatus::Selected);
            assert_eq!(last_progress(&host), Some(ModelStatus::Selected));
            // The settings are announced once and the speech engine follows.
            assert_eq!(followed, [Some("tiny-test".to_string())]);
            let events = host.events();
            let announced = events
                .iter()
                .filter(|event| event.name() == "scribe:settings-changed");
            assert_eq!(announced.count(), 1);
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A download never changes a choice that works, or one that may: the
    /// chosen model is here or in another folder, another model is here (the
    /// user picks), or the chosen one is on its way itself.
    #[test]
    fn a_download_leaves_a_choice_that_works_alone() {
        for case in ["chosen-here", "another-here", "external", "on-its-way"] {
            // A folder no other test uses ("external" is another's).
            let (host, root) = temp_host(&format!("choice-{case}"));
            let state = backend_in(&root);
            let mut folders = hosts_folders_only(&host);
            let file = |id: &str| models::catalog_model(id).unwrap().filename;
            match case {
                "chosen-here" => place(&folders.app_data.join(file(DEFAULT_MODEL_ID))),
                "another-here" => place(&folders.app_data.join(file("base.en"))),
                "external" => {
                    folders.external.push(root.join("other"));
                    place(&root.join("other").join(file(DEFAULT_MODEL_ID)));
                }
                _ => drop(state.model_downloads().start(DEFAULT_MODEL_ID).unwrap()),
            }
            let (url, server) = serve_once(TINY_CONTENT, None);
            let info = download_model_announced_in(
                &folders,
                &host,
                &state,
                tiny_model(),
                &url,
                Duration::from_secs(30),
                |_| panic!("{case}: the speech engine was told of a new choice"),
            )
            .unwrap();
            server.join().unwrap().unwrap();
            assert_eq!(info.status, ModelStatus::Downloaded, "{case}");
            assert_eq!(chosen(&state).as_deref(), Some(DEFAULT_MODEL_ID), "{case}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A folder that cannot be read may hold the chosen model.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_changes_no_choice() {
        let (host, root) = temp_host("choose-unreadable");
        let mut folders = hosts_folders_only(&host);
        fs::create_dir_all(&root).unwrap();
        let blocked = root.join("not-a-folder");
        fs::write(&blocked, b"").unwrap();
        let settings = AppSettings::default();
        let downloads = DownloadRegistry::default();
        let becomes = |folders: &ModelFolders| {
            becomes_the_chosen_one(folders, &downloads, &settings, tiny_model())
        };
        assert!(becomes(&folders));
        folders.external.push(blocked);
        assert!(!becomes(&folders));
        let _ = fs::remove_dir_all(&root);
    }

    /// A server that goes quiet in the middle: the download fails and says
    /// so, instead of "downloading" for as long as the connection stays open.
    #[test]
    fn a_download_that_stalls_fails_and_says_so() {
        let (host, root) = temp_host("download-stalled");
        let state = backend_in(&root);
        let folders = hosts_folders_only(&host);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/tiny-test.bin", listener.local_addr().unwrap());
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                TINY_CONTENT.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&TINY_CONTENT[..4]).unwrap();
            // Holds the connection open, silent, until the test is done.
            let _ = ended.recv_timeout(Duration::from_secs(60));
        });
        let stall = Duration::from_secs(1);
        let error =
            download_model_announced_in(&folders, &host, &state, tiny_model(), &url, stall, |_| ())
                .unwrap_err();
        drop(done);
        server.join().unwrap();
        assert_eq!(error.code, "model_download_failed");
        assert_eq!(last_progress(&host), Some(ModelStatus::Failed));
        assert!(!state.model_downloads().is_downloading("tiny-test"));
        assert!(file_names(&folders.app_data).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// The user's own Cancel is told too: not downloaded, not failed, also
    /// when the server hangs up before the download sees the Cancel.
    #[test]
    fn a_cancelled_download_says_so() {
        for (name, answers) in [("cancelled-answered", true), ("cancelled-hung-up", false)] {
            let (host, root) = temp_host(name);
            let state = backend_in(&root);
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/tiny-test.bin", listener.local_addr().unwrap());
            let error = std::thread::scope(|scope| {
                scope.spawn(|| {
                    let (mut stream, _) = listener.accept().unwrap();
                    // The whole request first: an answer before it is refused.
                    let mut request = Vec::new();
                    let mut byte = [0_u8; 1];
                    while !request.ends_with(b"\r\n\r\n") {
                        stream.read_exact(&mut byte).unwrap();
                        request.push(byte[0]);
                    }
                    state.model_downloads().cancel("tiny-test").unwrap();
                    if answers {
                        let head = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(head);
                        let _ = stream.write_all(TINY_CONTENT);
                    }
                });
                download_from(&host, &state, &url, |_| ()).unwrap_err()
            });
            assert_eq!(error.code, "model_download_cancelled", "{name}");
            let last = last_progress(&host);
            assert_eq!(last, Some(ModelStatus::NotDownloaded), "{name}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A server that takes the request, answers with `answer` and then says
    /// nothing. The second channel hears once it is silent, and the thread
    /// answers whether Scribe hung up within 5 seconds of that.
    fn fall_silent(
        answer: Vec<u8>,
    ) -> (
        String,
        std::sync::mpsc::Receiver<()>,
        std::thread::JoinHandle<bool>,
    ) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/tiny-test.bin", listener.local_addr().unwrap());
        let (silent, is_silent) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0_u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stream.write_all(&answer).unwrap();
            let _ = silent.send(());
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            match stream.read(&mut byte) {
                Ok(read) => read == 0,
                Err(error) => error.kind() == std::io::ErrorKind::ConnectionReset,
            }
        });
        (url, is_silent, server)
    }

    /// The start of an answer with the first bytes of [`tiny_model`].
    fn first_bytes() -> Vec<u8> {
        let length = TINY_CONTENT.len();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
        [head.as_bytes(), &TINY_CONTENT[..4]].concat()
    }

    /// Cancel does not wait for a silent server, before its answer or in the
    /// middle of the file: the download ends at once, hangs up and leaves no
    /// file.
    #[test]
    fn a_cancel_ends_a_silent_download_at_once() {
        for (name, answer) in [
            ("cancel-no-answer", Vec::new()),
            ("cancel-in-the-middle", first_bytes()),
        ] {
            let (host, root) = temp_host(name);
            let state = backend_in(&root);
            let (url, silent, server) = fall_silent(answer);
            let (error, took) = std::thread::scope(|scope| {
                let download = scope.spawn(|| download_from(&host, &state, &url, |_| ()));
                silent.recv().unwrap();
                // Into the wait for more.
                std::thread::sleep(Duration::from_millis(100));
                let cancelled = std::time::Instant::now();
                cancel_download(&state, "tiny-test").unwrap();
                let error = download.join().unwrap().unwrap_err();
                (error, cancelled.elapsed())
            });
            assert!(took < Duration::from_secs(2), "{name}: {took:?}");
            assert_eq!(error.code, "model_download_cancelled", "{name}");
            assert_eq!(last_progress(&host), Some(ModelStatus::NotDownloaded));
            assert!(!state.model_downloads().is_downloading("tiny-test"));
            assert!(server.join().unwrap(), "{name}: the download runs on");
            assert!(file_names(&root.join("data").join("models")).is_empty());
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// Cancel, then Download again before the first one has ended: the new
    /// one waits for it and is whole, and nothing the first one says comes
    /// after the new one began.
    #[test]
    fn a_new_download_right_after_a_cancel_is_whole() {
        let (host, root) = temp_host("cancel-then-again");
        let state = backend_in(&root);
        let (silent_url, silent, silent_server) = fall_silent(first_bytes());
        let (url, server) = serve_once(TINY_CONTENT, None);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| download_from(&host, &state, &silent_url, |_| ()));
            silent.recv().unwrap();
            cancel_download(&state, "tiny-test").unwrap();
            let info = download_from(&host, &state, &url, |_| ()).unwrap();
            assert_eq!(info.status, ModelStatus::Selected);
            let error = first.join().unwrap().unwrap_err();
            assert_eq!(error.code, "model_download_cancelled");
        });
        server.join().unwrap().unwrap();
        assert!(silent_server.join().unwrap(), "the first one runs on");
        let models = root.join("data").join("models");
        assert_eq!(file_names(&models), ["tiny-test.bin"]);
        let installed = fs::read(models.join("tiny-test.bin")).unwrap();
        assert_eq!(installed, TINY_CONTENT);
        let told: Vec<ModelStatus> = host
            .events()
            .iter()
            .filter_map(|event| match event {
                CoreEvent::ModelDownloadProgress(progress) => Some(progress.status),
                _ => None,
            })
            .collect();
        let ended = told
            .iter()
            .position(|status| *status == ModelStatus::NotDownloaded)
            .unwrap();
        assert_eq!(told[ended + 1], ModelStatus::Downloading, "{told:?}");
        assert_eq!(told.last(), Some(&ModelStatus::Selected), "{told:?}");
        let _ = fs::remove_dir_all(&root);
    }

    fn file_names(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_download_that_matches_the_catalog_is_installed() {
        for (name, length) in [
            ("download-good", Some(TINY_CONTENT.len())),
            ("download-good-unsized", None),
        ] {
            let (result, state, root) = download_tiny(name, TINY_CONTENT, length);

            // The first model on this PC: it becomes the chosen one.
            assert_eq!(result.unwrap().status, ModelStatus::Selected);
            let models = root.join("data").join("models");
            assert_eq!(file_names(&models), ["tiny-test.bin"]);
            let installed = fs::read(models.join("tiny-test.bin")).unwrap();
            assert_eq!(installed, TINY_CONTENT);
            let record = state.db().unwrap().get_model_record("tiny-test").unwrap();
            assert_eq!(record.unwrap().status, ModelStatus::Selected);
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A file that is not the reviewed one, byte for byte, is never
    /// installed: whatever is wrong with it, nothing is left in the models
    /// folder (no `.part` file either) and the model is marked as failed.
    #[test]
    fn a_download_that_differs_from_the_catalog_is_never_installed() {
        let size = TINY_CONTENT.len();
        let long = [TINY_CONTENT, b"!"].concat();
        let short = &TINY_CONTENT[..size - 1];
        let mut altered = TINY_CONTENT.to_vec();
        altered[0] ^= 1;
        for (name, body, length, code, said) in [
            (
                "said-long",
                &long[..],
                Some(size + 1),
                "model_download_failed",
                "Download size",
            ),
            (
                "said-short",
                short,
                Some(size - 1),
                "model_download_failed",
                "Download size",
            ),
            ("long", &long, None, "model_download_failed", "exceeded"),
            (
                "short",
                short,
                None,
                "model_download_failed",
                "did not match the reviewed model",
            ),
            (
                "cut-off",
                short,
                Some(size),
                "model_download_failed",
                "Could not read",
            ),
            (
                "altered",
                &altered,
                Some(size),
                "model_checksum_mismatch",
                "checksum",
            ),
        ] {
            let (result, state, root) = download_tiny(name, body, length);

            let error = result.unwrap_err();
            assert_eq!(error.code, code, "{name}: {}", error.message);
            assert!(error.message.contains(said), "{name}: {}", error.message);
            let left = file_names(&root.join("data").join("models"));
            assert!(left.is_empty(), "{name} left {left:?}");
            let record = state.db().unwrap().get_model_record("tiny-test").unwrap();
            let record = record.unwrap();
            assert_eq!(record.status, ModelStatus::Failed, "{name}");
            assert_eq!(record.local_path, None, "{name}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A model file that is damaged, or not the reviewed one, can't be
    /// selected: the selection before it stays.
    #[test]
    fn a_corrupt_model_file_is_refused_on_selection() {
        let (host, root) = temp_host("select-corrupt");
        let state = backend_in(&root);
        let folders = hosts_folders_only(&host);
        let file = folders.model_path(tiny_model());
        place(&file);
        let selected = || {
            let settings = state.db().unwrap().get_settings().unwrap();
            settings.selected_model_id
        };
        let before = selected();
        let mut altered = TINY_CONTENT.to_vec();
        altered[0] ^= 1;

        for (what, content, said) in [
            ("cut off", &TINY_CONTENT[1..], "size"),
            ("altered", &altered, "checksum"),
        ] {
            fs::write(&file, content).unwrap();
            let error = select_catalog_model_in(&folders, &state, tiny_model()).unwrap_err();
            assert_eq!(error.code, "model_checksum_mismatch", "{what}");
            assert!(error.message.contains(said), "{what}: {}", error.message);
            assert_eq!(selected(), before, "{what}");
        }

        fs::write(&file, TINY_CONTENT).unwrap();
        select_catalog_model_in(&folders, &state, tiny_model()).unwrap();
        assert_eq!(selected().as_deref(), Some("tiny-test"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_selection_is_announced_once_before_the_engine_follows() {
        let (host, root) = temp_host("select-announced");
        let folders = hosts_folders_only(&host);
        let state = backend_in(&root);
        let tiny = models::catalog_model("tiny.en").unwrap();

        let mut followed = Vec::new();
        let info = announce_selection_in(
            &host,
            &state,
            || {
                let db = state.db()?;
                let mut settings = db.get_settings()?;
                settings.selected_model_id = Some("tiny.en".to_string());
                db.save_settings(&settings)?;
                model_info_for_catalog(
                    &folders,
                    tiny,
                    None,
                    &settings,
                    &DownloadRegistry::default(),
                )
            },
            |settings| followed.push((host.events().len(), settings.selected_model_id.clone())),
        )
        .unwrap();

        assert_eq!(info.id, "tiny.en");
        assert_eq!(followed, vec![(1, Some("tiny.en".to_string()))]);
        let events = host.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name(), "scribe:settings-changed");
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap()["selectedModelId"],
            "tiny.en"
        );
        // The tray menu is synced with the stored settings, and nothing else
        // is asked of the host.
        assert_eq!(
            host.calls(),
            [HostCall::SyncSettings(
                state.db().unwrap().get_settings().unwrap()
            )]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_gpu_probe_picks_the_smallest_whisper_model_in_the_hosts_folder() {
        let (host, root) = temp_host("smallest");
        let folders = hosts_folders_only(&host);
        assert_eq!(smallest_downloaded_model_path_in(&folders), None);
        let models = root.join("data").join("models");
        let base = models.join(models::catalog_model("base.en").unwrap().filename);
        let tiny = models.join(models::catalog_model("tiny.en").unwrap().filename);
        place(&base);
        fs::write(&tiny, b"tiny").unwrap();
        assert_eq!(smallest_downloaded_model_path_in(&folders), Some(tiny));

        fs::remove_dir_all(&root).unwrap();
    }
}
