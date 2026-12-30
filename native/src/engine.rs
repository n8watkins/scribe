//! Starts the real engine under the native host, in the order the Tauri
//! shell's setup starts it (`app/src-tauri/src/lib.rs`, pinned there by a
//! test; `docs/CORE-SPLIT.md`, "Startup and shutdown"). No window and no
//! toolkit here, so a test starts the same engine headless.
//!
//! In the installed copy (`this_copy`) it does what the Tauri setup does. A
//! test copy leaves out what would act on the installed Scribe or the
//! user's system rather than on its own folder:
//!
//! - the sign-in entry (`autostart::reconcile_at_launch`), which only the
//!   installed copy keeps (`host::sign_in_for_this_copy`);
//! - the updater (`updates::spawn`, the start counter and safe mode);
//!   `main.rs` runs those around this, the updater's network and setups in a
//!   test copy only with `--updates`;
//! - the global hotkeys, in a test copy unless it was started with
//!   `--hotkeys`.
//!
//! The pre-rebrand data migration (`scribe_core::rebrand`) and the clean-up
//! that then deletes the old folder (`data_hygiene::repair_rebrand_paths`)
//! run when [`StartOptions::pre_rebrand_migration`] says so: always in the
//! installed copy, in a test copy only with `--updates`. They look for the
//! old folder next to this copy's data folder (for a test copy, inside the
//! folder the shell was given: `data_folder` refuses one that holds a real
//! pre-rebrand folder), and their log lines name the folders by kind, never
//! by path.
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use scribe_core::{
    autostart,
    backend::BackendState,
    child_guard,
    core::{Core, CoreParts},
    data_hygiene,
    db::Database,
    dictation_worker::DictationWorker,
    events::CoreEvent,
    host::Host,
    hotkeys,
    note_sync::NoteSyncWorker,
    rebrand::{self, LogPaths},
    replacements_file::{self, ReplacementStore},
    settings::HotkeySettings,
    speech_engine, state_server, status_file,
    whisper_server::WarmTranscriber,
};

use crate::host::NativeHost;
use crate::this_copy::ThisCopy;

/// Why the engine did not start.
#[derive(Debug)]
pub struct StartError(String);

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StartError {}

fn failed(what: &str, error: impl std::fmt::Display) -> StartError {
    StartError(format!("{what}: {error}"))
}

/// Keeps COM loaded in this process for as long as it runs (Windows).
///
/// The microphone list (cpal) makes its device enumerator once, on the
/// first thread that asks, in that thread's apartment, and keeps it for the
/// process. The engine asks from short-lived threads (a page's reads), and
/// when the last apartment in the process closes COM unloads the audio
/// library under that enumerator, so the next list crashes the process
/// (an access violation; seen on a CI runner, where nothing else held
/// COM). One lasting use of the multithreaded apartment keeps COM, and the
/// enumerator, alive; it is never given back (`win::hold_mta`).
#[cfg(windows)]
fn keep_com_loaded() {
    static KEPT: std::sync::Once = std::sync::Once::new();
    KEPT.call_once(|| {
        if let Err(result) = crate::win::hold_mta() {
            log::warn!("COM could not be kept loaded (HRESULT {result:#x})");
        }
    });
}

#[cfg(not(windows))]
fn keep_com_loaded() {}

/// What a start may do beyond building the engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartOptions {
    /// Carry a pre-rebrand folder's data forward and let the clean-up
    /// thread delete that folder once nothing points into it: on in the
    /// installed copy, and in a test copy with `--updates`
    /// (`ThisCopy::start_options`; off by default).
    pub pre_rebrand_migration: bool,
    /// Record, before the engine touches the data (the migration and
    /// `Database::open`), that the native engine has opened this data
    /// (`before_native::record_native_opened`), so no backup from before
    /// the native switch is ever taken of data it wrote: on in the
    /// installed copy.
    pub record_native_opened: bool,
}

/// [`start_with`] with every option off.
pub fn start(host: Arc<NativeHost>) -> Result<Core, StartError> {
    start_with(host, StartOptions::default())
}

/// How long [`stop`] waits for running model downloads to end.
pub const DOWNLOADS_STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The native shell's exit: a model download still running is cancelled
/// and waited for (up to [`DOWNLOADS_STOP_WAIT`]) so it removes its `.part`
/// file and its "downloading" record, and none starts after; then
/// `Core::shutdown`. Today's app leaves both behind (docs/PARITY.md,
/// "Model downloads at quit"). Safe to call more than once.
pub fn stop(core: &Core) {
    let left = core
        .backend()
        .model_downloads()
        .cancel_all(DOWNLOADS_STOP_WAIT);
    if left > 0 {
        log::warn!("{left} model download(s) did not stop before quitting");
    }
    core.shutdown();
}

/// The name assistants find this copy by: the one `main.rs` gives the
/// single-copy guard, so a test copy's assistants never reach the installed
/// Scribe.
fn name_of_this_copy(host: &NativeHost) -> String {
    let copy = if host.notification_sender().installed() {
        ThisCopy::Installed
    } else {
        ThisCopy::Test
    };
    // A test copy's data is in `data`, in the folder it was given.
    let data = host.paths().data_dir();
    copy.single_copy_name(host.flavor(), data.parent().unwrap_or(data))
}

/// Builds the engine on `host` and returns it running: the database open,
/// the workers started, the dictation-state server up when it can be, the
/// status file saying Idle. The caller owns the exit: it must call
/// [`stop`] once on its way out.
pub fn start_with(host: Arc<NativeHost>, options: StartOptions) -> Result<Core, StartError> {
    let dyn_host: Arc<dyn Host> = host.clone();
    keep_com_loaded();
    // The test-only audio input in place of the microphone, for the hands-off
    // dictation run on a CI runner (`scripts/dictation.ps1`): compiled in
    // only with the `e2e-audio` feature, and on only in the Dev flavor with
    // `SCRIBE_E2E_AUDIO_WAV` set (`scribe_core::test_audio`), as in the
    // Tauri shell's setup.
    #[cfg(feature = "e2e-audio")]
    scribe_core::test_audio::activate(dyn_host.as_ref());
    let paths = host.paths().clone();
    let data_dir = paths.data_dir().to_path_buf();
    let cache_dir = paths.cache_dir().to_path_buf();
    let audio_temp_dir = cache_dir.join("recordings");
    std::fs::create_dir_all(&data_dir).map_err(|e| failed("The data folder", e))?;
    std::fs::create_dir_all(&audio_temp_dir).map_err(|e| failed("The recordings folder", e))?;
    // Before the engine touches the data (the migration below, and
    // `Database::open`, which migrates the schema): from here on no backup
    // from before the native switch is ever taken of it.
    if options.record_native_opened {
        scribe_core::before_native::record_native_opened(&data_dir);
    }
    // Carry forward a pre-rebrand install's data, as the Tauri setup does,
    // before the database opens. Best-effort; never blocks the start. Only
    // when the options say so: its clean-up deletes the old folder.
    let identifier = host.flavor().identifier();
    let pre_rebrand_dir = rebrand::pre_rebrand_data_dir(identifier, &data_dir);
    if options.pre_rebrand_migration {
        rebrand::migrate_pre_rebrand_data_logged(identifier, &data_dir, LogPaths::ByKind);
    } else if pre_rebrand_dir.as_deref().is_some_and(Path::is_dir) {
        log::info!(
            "A pre-rebrand data folder is here; carrying it forward is off in this copy (start it with --updates)"
        );
    }

    let db = Database::open(data_dir.join("scribe.sqlite3"))
        .map_err(|e| failed("The database", e.message))?;
    // Before this start saves any settings (below), which would make a new
    // install look used.
    scribe_core::release_notes::note_new_install(&db, &host.app_version());
    let mut settings = db
        .get_settings()
        .map_err(|e| failed("The settings", e.message))?;
    let mut settings_migrated = false;
    if settings.hotkeys.migrate_legacy_defaults() {
        log::info!("Migrated legacy default hotkeys to the current defaults");
        settings_migrated = true;
    }
    if settings.migrate_defaults() {
        log::info!(
            "Migrated settings defaults to version {} (output mode now {:?})",
            settings.defaults_version,
            settings.output_mode
        );
        settings_migrated = true;
    }
    // As the Tauri shell seeds Scribe Dev: hotkeys that do not collide with
    // stable Scribe's, and never started at sign-in by default.
    if host.flavor().is_dev() && !settings.dev_hotkeys_seeded {
        if settings.hotkeys == HotkeySettings::default() {
            settings.hotkeys = HotkeySettings::dev_defaults();
            log::info!("Seeded Scribe Dev hotkey defaults");
        }
        settings.launch_at_startup = false;
        settings.dev_hotkeys_seeded = true;
        settings_migrated = true;
    }
    if settings_migrated {
        db.save_settings(&settings)
            .map_err(|e| failed("Saving the settings", e.message))?;
    }
    // A disk that takes no more never stops the start: the next one decides
    // again.
    let dev = host.flavor().is_dev();
    if scribe_core::hotkeys::give_new_keys(&mut settings.hotkeys, dyn_host.as_ref(), dev)
        && let Err(error) = db.save_given_keys(&settings)
    {
        log::warn!("The new hotkeys could not be saved. {}", error.message);
    }
    log::info!(
        "Settings loaded (defaults version {}, output mode {:?}, model {:?})",
        settings.defaults_version,
        settings.output_mode,
        settings.selected_model_id
    );
    // Optional work, which a full disk or another program holding the
    // database can stop: it never stops the start, and the next one (or the
    // next dictation) does it.
    if let Err(error) = db.enforce_retention(&settings.retention_windows()) {
        log::warn!(
            "Old entries or their audio could not be deleted at this start. {}",
            error.message
        );
    }
    // The installed copy only (`host::sign_in_for_this_copy`), as the Tauri
    // setup: repair an entry left pointing at a missing program, write a
    // missing one, and follow Windows' Startup apps switch. Any other copy
    // never reads or writes the entry.
    if host.sign_in_allowed()
        && let Some(value) =
            autostart::reconcile_at_launch(dyn_host.as_ref(), settings.launch_at_startup)
    {
        settings.launch_at_startup = value;
        db.save_settings(&settings)
            .map_err(|e| failed("Saving the settings", e.message))?;
    }

    // The folders user data is written into and deleted from. In this shell
    // they are the host's own `Paths`, so the two can never disagree.
    let dirs = data_hygiene::DataDirs {
        data_dir: data_dir.clone(),
        cache_dir: cache_dir.clone(),
    };
    let backend = BackendState::new(db, audio_temp_dir, dirs);
    // The kept "Nothing heard" recording is swept now, before any page or
    // dictation can read or keep one: on the clean-up thread it could remove
    // a recording this run just kept.
    data_hygiene::sweep_nothing_heard(&backend);
    {
        let cleanup_backend = backend.clone();
        // Without the migration the repair is never given the old folder,
        // so it neither rewrites the database's paths nor deletes it.
        let pre_rebrand_dir = pre_rebrand_dir.filter(|_| options.pre_rebrand_migration);
        let migration_complete = rebrand::migration_complete(&data_dir);
        std::thread::Builder::new()
            .name("data-cleanup".into())
            .spawn(move || {
                data_hygiene::run_startup_maintenance_logged(
                    &cleanup_backend,
                    pre_rebrand_dir,
                    migration_complete,
                    LogPaths::ByKind,
                )
            })
            .map_err(|e| failed("The clean-up thread", e))?;
    }
    let stale = child_guard::init(cache_dir.join("speech-processes.json"));
    if stale > 0 {
        log::warn!("Stopped {stale} speech engine process(es) left by an earlier run");
    }
    let warm_transcriber = WarmTranscriber::new(
        dyn_host.clone(),
        backend.clone(),
        speech_engine::measurements_path(&data_dir),
    );
    // Best-effort, as in the Tauri shell: a bind failure never blocks the app.
    let dictation_server = match state_server::start(dyn_host.clone()) {
        Ok(server) => {
            log::info!("Dictation-state interface on {}", server.base_url());
            Some(server)
        }
        Err(error) => {
            log::warn!("Could not start dictation-state server: {error}");
            None
        }
    };
    // The workers start before the Core exists and find it through the
    // host's cell, filled right after `Core::new`.
    let cell = host.cell().clone();
    let note_sync = NoteSyncWorker::spawn(cell.clone());
    let dictation_worker = match DictationWorker::spawn_on(cell.clone()) {
        Ok(worker) => worker,
        Err(error) => {
            // No Core will exist to shut these down: stop what already
            // runs, so no discovery file and no speech process outlive the
            // failed start.
            if let Some(server) = &dictation_server {
                server.shutdown();
            }
            warm_transcriber.shutdown();
            return Err(failed("The dictation worker", error));
        }
    };
    let replacements = Arc::new(ReplacementStore::open(
        data_dir.join(replacements_file::FILE_NAME),
        &settings.text_replacements,
    ));
    let hotkey_runtime = hotkeys::HotkeyRuntimeState::default();
    let core = Core::new(
        dyn_host.clone(),
        CoreParts {
            backend,
            warm_transcriber,
            dictation_server,
            note_sync,
            dictation_worker,
            hotkey_runtime,
            replacements,
        },
    );
    cell.fill(&core);
    {
        // The watcher thread never ends, so it holds the host and the cell,
        // never a Core or a worker handle.
        let watch_host = dyn_host.clone();
        let watch_cell = cell.clone();
        core.replacements().watch(move |info| {
            log::info!(
                "Reloaded replacements.txt: {} replacements, {} lines skipped",
                info.rows.len(),
                info.skipped_lines.len()
            );
            watch_host.emit(CoreEvent::ReplacementsChanged(info.clone()));
            if let Some(core) = watch_cell.get() {
                replacements_file::notify_backup(&core);
            }
        });
    }

    // From here the engine runs: every failure below stops it before it is
    // reported (`Core::shutdown`: the status file, the dictation-state
    // server and its discovery file, the speech engine), because the caller
    // gets no Core to stop.
    if host.hotkeys_enabled() {
        if let Err(error) =
            hotkeys::setup(&core, &settings.hotkeys, settings.notes_analysis_enabled)
        {
            core.shutdown();
            return Err(failed("The hotkeys", error.message));
        }
    } else {
        log::info!("Global hotkeys are off in this copy (start it with --hotkeys)");
    }

    // What the window and the tray show before the first event: the last
    // dictation, and the stored "Launch at startup".
    host.state()
        .set_launch_at_startup(settings.launch_at_startup);
    match core.backend().last_transcript() {
        Ok(Some(transcript)) => host.state().set_last_transcript(transcript.text),
        Ok(None) => {}
        Err(error) => log::warn!("Could not read the last transcript. {}", error.message),
    }
    status_file::publish_idle(dyn_host.as_ref());
    // Loads the speech model now when "Keep the speech model loaded" is on,
    // and publishes the engine's status either way.
    core.warm_transcriber().sync_with_settings(&settings);
    // The pipe opens only when the user has added an assistant.
    let copy = name_of_this_copy(&host);
    core.assistants().start(&core, &copy);
    host.state().set_assistant_copy(copy);
    // All-day listening. Does nothing until its setup was completed, which no
    // page offers yet.
    core.listening().start(&core);

    log::info!("Scribe setup complete (native shell)");
    Ok(core)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data_folder::Folders, host::NoWindow, state::ShellState};
    use scribe_core::host::Flavor;

    /// `main.rs` gives the guard `single_copy_name(flavor, folders.root())`.
    #[test]
    fn assistants_find_a_copy_by_the_name_of_its_guard() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let folders = Folders::under("/tmp/scribe-native-engine-test");
            let state = Arc::new(ShellState::new());
            let host =
                NativeHost::new(folders.paths(), flavor, state, Box::new(NoWindow), false).unwrap();
            assert_eq!(
                name_of_this_copy(&host),
                ThisCopy::Test.single_copy_name(flavor, folders.root())
            );
            assert_eq!(
                name_of_this_copy(&host.for_copy(ThisCopy::Installed)),
                flavor.identifier()
            );
        }
    }
}
